//! Dry run of the Rust portal clients against the Python clients' own requests (rust/tools/golden_wire.py ->
//! rust/fixtures/golden/wire/<client>.json): each step runs on a replay of Python's made-up answers; every request
//! the Rust client builds must equal Python's (method, URL, headers, cookies, body), no call may be missed or added,
//! and each step must return what Python returned. Nothing goes on the network.

use std::path::PathBuf;
use std::sync::Arc;

use chrono::NaiveDate;
use serde_json::{Value, json};
use ultron_core::wire::{Replay, base64};

fn golden(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/golden/wire/{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).expect("golden")).expect("golden json")
}

fn b(data: &[u8]) -> Value {
    json!({"b64": base64(data)})
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("date")
}

/// What a step returned, as the golden writes it.
fn step<T, E: std::fmt::Display>(name: &str, got: Result<T, E>, as_json: impl Fn(T) -> Value) -> Value {
    match got {
        Ok(v) => json!({"step": name, "result": as_json(v)}),
        Err(e) => json!({"step": name, "error": e.to_string()}),
    }
}

fn check(name: &str, g: &Value, replay: &Replay, results: Vec<Value>) {
    let want = g["results"].as_array().expect("results");
    for (i, (w, r)) in want.iter().zip(results.iter()).enumerate() {
        assert_eq!(w, r, "{name} step {i} ({}) differs from Python", w["step"]);
    }
    assert_eq!(want.len(), results.len(), "{name}: number of steps");
    let diffs = replay.differences();
    assert!(
        diffs.is_empty(),
        "{name}: requests differ from Python's:\n{}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
}

#[test]
fn ajio_dry_run() {
    use ultron_portals::ajio::{AjioClient, AjioIds, pickup_payload, spf_payload};
    let g = golden("ajio");
    let st = &g["settings"];
    let text = |k: &str| st[k].as_str().unwrap_or_default().to_string();
    let ids = AjioIds {
        pob_ids: text("AJIO_POB_IDS").split(',').map(String::from).collect(),
        store_names: text("AJIO_STORE_NAMES")
            .split(',')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        sap_id: text("AJIO_SAP_ID"),
        contact_no: text("AJIO_CONTACT_NO"),
    };
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let mut c = AjioClient::new(replay.clone(), "seller@example.com", "made-up password", ids.clone());
    let windows = |v: Vec<(NaiveDate, NaiveDate, Vec<u8>)>| {
        Value::Array(
            v.iter()
                .map(|(a, z, x)| json!([a.to_string(), z.to_string(), b(x)]))
                .collect(),
        )
    };
    let mut out = vec![step("login", c.login(), |()| Value::Null)];
    out.push(step(
        "rtv_reports",
        c.rtv_reports(d(2026, 11, 1), d(2026, 12, 10), 30),
        windows,
    ));
    out.push(step(
        "credit_note_reports",
        c.credit_note_reports(d(2026, 12, 1), d(2026, 12, 9), 7),
        windows,
    ));
    out.push(step(
        "order_report",
        c.order_report(d(2026, 12, 1), d(2026, 12, 5)),
        |x| b(&x),
    ));
    out.push(step(
        "order_report_empty",
        c.order_report(d(2026, 12, 6), d(2026, 12, 7)),
        |x| b(&x),
    ));
    out.push(step("listings", c.listings("ACTIVE", 2), Value::Array));
    let brands = vec![
        ("B1".to_string(), "Brand One".to_string()),
        ("B2".to_string(), "Brand Two".to_string()),
    ];
    out.push(step("inventory_exports", c.inventory_exports(&brands, 20.0), |m| {
        Value::Object(m.iter().map(|(k, v)| (k.clone(), b(v))).collect())
    }));
    out.push(step(
        "ticket_list",
        c.ticket_list(d(2026, 12, 1), d(2026, 12, 14), 2),
        Value::Array,
    ));
    out.push(step(
        "ticket_details",
        c.ticket_details(&["T1".into(), "T2".into()]),
        Value::Array,
    ));
    out.push(step("comment_lost", c.comment("T1", "please check again"), |v| v));
    out.push(step("comment", c.comment("T3", "Hello"), |v| v));
    out.push(step(
        "attach",
        c.attach("T3", "proof.jpg", b"\xff\xd8made-up", "image/jpeg"),
        Value::Array,
    ));
    out.push(step("tickets_for_return", c.tickets_for_return("RO1"), Value::Array));
    out.push(step("return_order", c.return_order("RO2", "POB2"), |v| {
        v.unwrap_or(Value::Null)
    }));
    let ro = g["results"]
        .as_array()
        .and_then(|r| r.iter().find(|s| s["step"] == "return_order"))
        .expect("ro")["result"]
        .clone();
    let spf = spf_payload(
        &ids,
        &ro,
        &ro["returnOrderItems"][0],
        "SHORT_QUANTITY",
        "Made up",
        "POB2",
        "seller@example.com",
    );
    out.push(json!({"step": "spf_payload", "result": spf}));
    out.push(step("create_spf", c.create_spf(&spf), Value::String));
    out.push(step("create_spf_lost", c.create_spf(&spf), Value::String));
    let pick = pickup_payload(&ids, "O8", "Pickup not done", "Made up", "POB1", "seller@example.com");
    out.push(json!({"step": "pickup_payload", "result": pick}));
    out.push(step("create_ticket", c.create_ticket(&pick), Value::String));
    check("ajio", &g, &replay, out);
}

#[test]
fn live_wire_is_off_by_default() {
    // with ULTRON_RUST_LIVE unset (as in CI and every run until the owner turns it on) nothing leaves the machine
    if ultron_core::wire::live_on() {
        return;
    }
    let mut c = ultron_portals::ajio::AjioClient::new(
        Arc::new(ultron_core::wire::Live::new().expect("live")),
        "x",
        "y",
        Default::default(),
    );
    let err = c.login().expect_err("must refuse");
    assert!(err.to_string().contains("ULTRON_RUST_LIVE"), "{err}");
}

#[test]
fn erp_dry_run() {
    use ultron_portals::erp::{Erp, ErpIds, GRN_HEADERS, web_encrypt};
    let g = golden("erp");
    let st = &g["settings"];
    let num = |k: &str| st[k].as_str().unwrap_or_default().parse::<i64>().expect("id");
    let ids = ErpIds {
        api: st["ERP_API_URL"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string(),
        company_id: num("ERP_COMPANY_ID"),
        company_year_id: num("ERP_COMPANY_YEAR_ID"),
        branch_id: num("ERP_BRANCH_ID"),
    };
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let mut c = Erp::new(replay.clone(), "erp-user", "made-up pw", "UT-1", ids);
    let rows = |v: Vec<serde_json::Map<String, Value>>| Value::Array(v.into_iter().map(Value::Object).collect());
    let out = vec![
        json!({"step": "web_encrypt", "result": web_encrypt("made-up pw 12345")}),
        step("login", c.login(), |()| Value::Null),
        step("grn", c.grn(), rows),
        step("dispatch", c.dispatch(), rows),
        step("packed", c.packed("myntra", d(2026, 12, 1)), rows),
        step("missing_fields", c.report(99, &GRN_HEADERS, &[]), rows),
    ];
    check("erp", &g, &replay, out);
}

#[test]
fn srm_dry_run() {
    use ultron_portals::srm::{Srm, payment_rows};
    let g = golden("srm");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let mut c = Srm::new(replay.clone(), "vendor-user", "made up pw");
    let out = vec![
        step("login", c.login(), |()| Value::Null),
        step("statement", c.statement(d(2026, 11, 1), d(2026, 12, 14)), Value::Array),
        step("payment_rows", c.statement(d(2026, 12, 1), d(2026, 12, 2)), |v| {
            Value::Array(payment_rows(&v))
        }),
    ];
    check("srm", &g, &replay, out);
}
