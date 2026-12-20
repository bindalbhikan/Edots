//! The couriers' tracking calls against Python's (rust/tools/golden_wire.py `awb_couriers`): the same requests in a
//! dry run, the same tracks.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use ultron_core::wire::{Replay, Wire};
use ultron_workings::couriers::{Clock, Registry, solve_altcha, to_iso, track_json};

fn golden(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/golden/wire/{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).expect("golden")).expect("json")
}

fn step<T, E: std::fmt::Display>(name: &str, got: Result<T, E>, as_json: impl Fn(T) -> Value) -> Value {
    match got {
        Ok(v) => json!({"step": name, "result": as_json(v)}),
        Err(e) => json!({"step": name, "error": e.to_string()}),
    }
}

fn altcha(number: i64) -> Value {
    use sha2::Digest;
    let salt = "made-up-salt?expires=1";
    let digest = sha2::Sha256::digest(format!("{salt}{number}").as_bytes());
    json!({"algorithm": "SHA-256", "salt": salt, "maxnumber": 5000, "signature": "made-up-signature",
           "challenge": digest.iter().map(|b| format!("{b:02x}")).collect::<String>()})
}

#[test]
fn couriers_dry_run() {
    let g = golden("awb_couriers");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let wire: Arc<dyn Wire> = replay.clone();
    let clock = std::rc::Rc::new(Clock::new(g["settings"]["time"].as_f64().expect("time"), false));
    let reg = Registry::new(&wire, &clock, json!({"couriers": {}}));
    let one = |t: anyhow::Result<ultron_workings::awb::Track>| t.map(|t| track_json(&t));
    let many = |t: anyhow::Result<Vec<ultron_workings::awb::Track>>| {
        t.map(|l| json!(l.iter().map(track_json).collect::<Vec<_>>()))
    };
    let mut out = vec![];
    let names: Vec<Value> = [
        ("Xpress Bees", ""),
        ("delivery", ""),
        ("VOLMO", ""),
        ("DELHIVERY SURFACE", ""),
        ("", "VL1234567890"),
        ("", "SF12345678"),
        ("", "MYSP1465289997"),
        ("", "12345678901"),
        ("", "195012345678901"),
        ("", "12345678901234"),
        ("unknown co", "abc"),
        ("BD", ""),
    ]
    .iter()
    .map(|(p, a)| reg.resolve_name(p, a).map_or(Value::Null, |k| json!(k.name())))
    .collect();
    out.push(json!({"step": "resolve", "result": names}));
    out.push(
        json!({"step": "alternatives", "result": [reg.alternatives("R12345678", "SHADOWFAX"),
        reg.alternatives("12345678901", ""), reg.alternatives("x", "")]}),
    );
    let isos: Vec<Value> = [
        Value::Null,
        json!(""),
        json!(0),
        json!(1_797_309_000),
        json!(1_797_309_000_123_i64),
        json!("1797309000"),
        json!("2026-12-15T10:00:00.123"),
        json!("2026-12-15 10:00"),
        json!("2026-12-15"),
        json!("Jun 18, 2026 16:12"),
        json!("jun 18, 2026"),
        json!("15 Jul 2026 22:41"),
        json!("15 Jul 2026"),
        json!("05-12-2026 09:30"),
        json!("05/12/2026"),
        json!("5 December 2026"),
        json!("5 December 2026, Saturday"),
        json!("18-04-2026, 22-04-2026"),
        json!("2026-12-15T10:00:00Z"),
        json!("2026-12-15T10:00:00+05:30"),
        json!("not a date"),
    ]
    .iter()
    .map(|v| json!(to_iso(v)))
    .collect();
    out.push(json!({"step": "to_iso", "result": isos}));
    out.push(step("altcha", solve_altcha(&altcha(77), &clock), |v| json!(v)));
    let mut unsolved = altcha(77);
    unsolved["maxnumber"] = json!(10);
    out.push(step("altcha unsolved", solve_altcha(&unsolved, &clock), |v| json!(v)));
    let bd = reg.get("BLUEDART", "").expect("bd");
    out.push(step(
        "bluedart many",
        many(bd.fetch_many(&["12345678901", "11111111111", "22222222222"])),
        |v| v,
    ));
    out.push(step("bluedart refused", one(bd.fetch("99999999999")), |v| v));
    out.push(step(
        "bluedart many fallback",
        many(bd.fetch_many(&["12345678901", "99999999999"])),
        |v| v,
    ));
    let dl = reg.get("DELHIVERY", "").expect("dl");
    out.push(step("delhivery", one(dl.fetch("195000000000001")), |v| v));
    out.push(step("delhivery missing", one(dl.fetch("195000000000002")), |v| v));
    out.push(step(
        "delhivery retried, pickup time kept",
        one(dl.fetch("195000000000003")),
        |v| v,
    ));
    let ek = reg.get("EKART", "").expect("ek");
    out.push(step("ekart one", one(ek.fetch("SDLC1234561")), |v| v));
    out.push(step(
        "ekart many",
        many(ek.fetch_many(&["SDLC1234562", "SDLC1234560"])),
        |v| v,
    ));
    let reg2 = Registry::new(&wire, &clock, json!({}));
    let ek2 = reg2.get("EKART", "").expect("ek2");
    out.push(step("ekart stale token", one(ek2.fetch("SDLC1234563")), |v| v));
    out.push(step("ekart down", many(ek2.fetch_many(&["SDLC1234564"])), |v| v));
    let reg3 = Registry::new(&wire, &clock, json!({}));
    let ek3 = reg3.get("EKART", "").expect("ek3");
    out.push(step("ekart no token", one(ek3.fetch("SDLC1234565")), |v| v));
    let vm = reg.get("VALMO", "").expect("vm");
    out.push(step("valmo", one(vm.fetch("VL0000000001")), |v| v));
    out.push(step("valmo invalid", one(vm.fetch("VL0000000002")), |v| v));
    let sf = reg.get("SHADOWFAX", "").expect("sf");
    out.push(step("shadowfax", one(sf.fetch("SF000000001")), |v| v));
    out.push(step("shadowfax missing", one(sf.fetch("SF000000002")), |v| v));
    out.push(step("shadowfax no scans", one(sf.fetch("SF000000003")), |v| v));
    let reg4 = Registry::new(
        &wire,
        &clock,
        json!({"couriers": {"SHADOWFAX": {"token": "old-token"}}}),
    );
    let sf2 = reg4.get("SHADOWFAX", "").expect("sf2");
    out.push(step("shadowfax token rotated", one(sf2.fetch("SF000000001")), |v| v));
    let xb = reg.get("XPRESSBEES", "").expect("xb");
    out.push(step("xpressbees", one(xb.fetch("14000000000001")), |v| v));
    out.push(step("xpressbees invalid", one(xb.fetch("14000000000002")), |v| v));
    out.push(json!({"step": "clock", "result": clock.slept()}));

    let want = g["results"].as_array().expect("results");
    for (i, (w, r)) in want.iter().zip(out.iter()).enumerate() {
        assert_eq!(w, r, "awb_couriers step {i} ({}) differs from Python", w["step"]);
    }
    assert_eq!(want.len(), out.len(), "number of steps");
    let diffs = replay.differences();
    assert!(
        diffs.is_empty(),
        "requests differ from Python's:\n{}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
}
