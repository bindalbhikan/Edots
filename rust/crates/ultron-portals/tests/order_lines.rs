//! The OMSGuru order list lines read as Python reads them (rust/fixtures/golden/order_lines.json, written by
//! rust/tools/golden.py from rust/fixtures/omsguru/order_lines*.html).

use std::path::PathBuf;

use serde_json::{Value, json};
use ultron_portals::omsguru::lines::{Line, page};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(fixtures().join(name)).expect("fixture")
}

/// A line as Python's json.dumps(default=str) writes it.
fn as_json(l: &Line) -> Value {
    let t = |x: &Option<chrono::NaiveDateTime>| x.map(|v| v.format("%Y-%m-%d %H:%M:%S").to_string());
    json!({
        "day": l.day.format("%Y-%m-%d").to_string(),
        "ordered": l.ordered.format("%Y-%m-%d %H:%M:%S").to_string(),
        "channel": l.channel, "order": l.order, "qty": l.qty, "status": l.status, "awb": l.awb,
        "skus": l.skus.iter().map(|(s, q)| json!([s, q])).collect::<Vec<_>>(),
        "value": l.value, "sla": t(&l.sla), "packed": t(&l.packed),
    })
}

#[test]
fn order_list_lines_as_python() {
    let golden: Value = serde_json::from_str(&read("golden/order_lines.json")).expect("golden");
    let (lines, rows, next) = page(&read("omsguru/order_lines.html"), 1).expect("page");
    let got = json!({"lines": lines.iter().map(as_json).collect::<Vec<_>>(), "rows": rows});
    assert_eq!(got, golden["page"]);
    assert!(next);
    for (name, key) in [
        ("order_lines_bad_channel.html", "bad_channel"),
        ("order_lines_no_sla.html", "no_sla"),
    ] {
        assert!(golden[key]["error"].is_string(), "{key} fails in Python");
        assert!(
            page(&read(&format!("omsguru/{name}")), 1).is_err(),
            "{key} must fail in Rust too"
        );
    }
}
