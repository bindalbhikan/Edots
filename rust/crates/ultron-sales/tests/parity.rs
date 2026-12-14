//! The Rust shadows give what whole Python runs gave on made-up data (rust/fixtures/golden/morning.json and
//! flipkart_tat.json, written by rust/tools/golden_sales.py).

use std::path::Path;

use serde_json::Value;
use ultron_sales::compare::Report;
use ultron_workings::ajio_tat::bundle::Bundle;

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/golden")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).expect("golden file")).expect("JSON")
}

fn bundle(v: &Value) -> Bundle {
    let Value::Object(raw) = v.clone() else {
        panic!("not a bundle")
    };
    Bundle { raw }
}

fn differing(r: &Report) -> Vec<String> {
    r.checks
        .iter()
        .filter(|c| !c.same)
        .map(|c| format!("{}: {}\n{:#}", c.name, c.summary, c.detail))
        .collect()
}

#[test]
fn morning_matches_python() {
    let cases = fixture("morning.json");
    let cases = cases.as_object().expect("cases");
    assert_eq!(cases.len(), 3);
    for (name, case) in cases {
        let b = bundle(case);
        let r = ultron_sales::shadow("morning", &b).expect("a shadow").expect("compare");
        let bad = differing(&r);
        assert!(bad.is_empty(), "{name}: {}", bad.join("\n\n"));
        assert_eq!(r.checks.len(), 2, "{name}");
    }
}

#[test]
fn morning_change_shows_as_a_difference() {
    let cases = fixture("morning.json");
    let mut b = bundle(&cases["busy"]);
    if let Some(Value::Array(gross)) = b.raw.get_mut("gross")
        && let Some(Value::Array(pair)) = gross.first_mut()
        && let Some(Value::Object(days)) = pair.get_mut(1)
    {
        days.insert("2026-12-13".into(), Value::from(121));
    }
    let r = ultron_sales::shadow("morning", &b).expect("a shadow").expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["table and alerts", "Telegram report"]);
}

#[test]
fn flipkart_tat_matches_python() {
    let b = bundle(&fixture("flipkart_tat.json"));
    let r = ultron_sales::shadow("flipkart-tat", &b)
        .expect("a shadow")
        .expect("compare");
    let bad = differing(&r);
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
    assert!(r.checks.len() >= 5, "{} checks", r.checks.len());
}

#[test]
fn flipkart_tat_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("flipkart_tat.json"));
    if let Some(Value::Object(f)) = b.raw.get_mut("final")
        && let Some(Value::Array(rows)) = f.get_mut("rows")
        && let Some(Value::Array(row)) = rows.first_mut()
    {
        row[3] = Value::String("SOMEONE ELSE".into());
    }
    let r = ultron_sales::shadow("flipkart-tat", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["master"], "{:?}", differing(&r));
    assert!(
        r.public_lines()
            .iter()
            .all(|l| !l.contains("FK-") && !l.contains("SOMEONE"))
    );
}

#[test]
fn unknown_bot_has_no_shadow() {
    assert!(ultron_sales::shadow("nothing", &bundle(&serde_json::json!({"version": 1}))).is_none());
}
