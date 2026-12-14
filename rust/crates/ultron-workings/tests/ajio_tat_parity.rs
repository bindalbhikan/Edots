//! The Rust AJIO TAT rules give what a whole Python run gave on made-up orders (rust/fixtures/golden/ajio_tat.json,
//! written by rust/tools/golden_ajio_tat.py): the master cell by cell, the ticket decisions, the Telegram texts.

use std::path::Path;

use ultron_workings::ajio_tat::{bundle::Bundle, shadow};

fn golden() -> Bundle {
    Bundle::read(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/golden/ajio_tat.json"
    )))
    .expect("golden bundle")
}

#[test]
fn shadow_run_matches_python() {
    let report = shadow::compare(&golden()).expect("compare");
    let differing: Vec<String> = report
        .checks
        .iter()
        .filter(|c| !c.same)
        .map(|c| format!("{}: {}\n{:#}", c.name, c.summary, c.detail))
        .collect();
    assert!(differing.is_empty(), "{}", differing.join("\n\n"));
    assert!(report.checks.len() >= 10, "{} checks", report.checks.len());
}

#[test]
fn a_changed_answer_shows_as_a_difference() {
    let mut b = golden();
    let report = b.raw.get_mut("telegram_report").expect("report");
    *report = serde_json::Value::String(format!("{}\nmore", report.as_str().expect("text")));
    if let Some(serde_json::Value::Object(f)) = b.raw.get_mut("final")
        && let Some(serde_json::Value::Array(rows)) = f.get_mut("rows")
        && let Some(serde_json::Value::Array(row)) = rows.first_mut()
    {
        row[4] = serde_json::Value::String("SOMEONE ELSE".into());
    }
    let report = shadow::compare(&b).expect("compare");
    let bad: Vec<&str> = report
        .checks
        .iter()
        .filter(|c| !c.same)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(bad, ["master", "Telegram report"]);
    let master = report.checks.iter().find(|c| c.name == "master").expect("master");
    assert!(
        master.summary.contains("1 cells differ (Courier 1)"),
        "{}",
        master.summary
    );
    // the public lines hold counts only, never an order
    assert!(
        report
            .public_lines()
            .iter()
            .all(|l| !l.contains("INV-") && !l.contains("SOMEONE"))
    );
}
