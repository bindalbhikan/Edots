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

#[test]
fn business_report_matches_python() {
    let b = bundle(&fixture("business_report.json"));
    let r = ultron_sales::shadow("business-report", &b)
        .expect("a shadow")
        .expect("compare");
    let bad = differing(&r);
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
    // 4 portal runs: 4 recon checks and 5 P&L checks each
    assert_eq!(r.checks.len(), 36);
}

#[test]
fn business_report_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("business_report.json"));
    // a Myntra line paid 100 more, and a cost changed
    if let Some(Value::Array(recons)) = b.raw.get_mut("recon")
        && let Some(Value::Object(myntra)) = recons.first_mut()
        && let Some(Value::Object(raw)) = myntra.get_mut("raw")
    {
        let cols: Vec<String> = raw["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .map(|c| c.as_str().unwrap_or_default().to_string())
            .collect();
        let at = cols.iter().position(|c| c == "NET SETTLEMENT").expect("net settlement");
        if let Some(Value::Array(rows)) = raw.get_mut("rows")
            && let Some(Value::Array(row)) = rows.get_mut(1)
        {
            row[at] = Value::from(800.123);
        }
    }
    if let Some(Value::Array(pnls)) = b.raw.get_mut("pnl")
        && let Some(Value::Object(myntra)) = pnls.first_mut()
        && let Some(Value::Object(costs)) = myntra.get_mut("costs")
    {
        costs.insert("AB-1".into(), Value::from(310.0));
    }
    let r = ultron_sales::shadow("business-report", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(
        bad,
        [
            "MYNTRA #1 recon summary",
            "MYNTRA #1 recon problem list",
            "MYNTRA #1 recon Telegram line",
            "MYNTRA #1 P&L months",
            "MYNTRA #1 P&L year totals",
            "MYNTRA #1 P&L SKU wise",
        ]
    );
}

#[test]
fn portal_sale_matches_python() {
    let b = bundle(&fixture("portal_sale.json"));
    let r = ultron_sales::shadow("portal-sale", &b)
        .expect("a shadow")
        .expect("compare");
    let bad = differing(&r);
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
    assert_eq!(r.checks.len(), 4);
}

#[test]
fn portal_sale_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("portal_sale.json"));
    // the first Myntra report's first order cancelled (status F) after Python counted it
    if let Some(Value::Array(counts)) = b.raw.get_mut("counts")
        && let Some(Value::Object(first)) = counts.first_mut()
        && let Some(Value::Object(rows)) = first.get_mut("rows")
        && let Some(Value::Array(list)) = rows.get_mut("rows")
        && let Some(Value::Array(row)) = list.first_mut()
    {
        row[2] = Value::from("F");
    }
    let r = ultron_sales::shadow("portal-sale", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["report counts"]);
}

#[test]
fn sale_matches_python() {
    let b = bundle(&fixture("sale.json"));
    let r = ultron_sales::shadow("sale", &b).expect("a shadow").expect("compare");
    let bad = differing(&r);
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
    assert_eq!(r.checks.len(), 12);
}

#[test]
fn sale_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("sale.json"));
    // a Flipkart return of 6 Dec logged with 5 pieces, not 2, after Python read the Daily OTP sheet
    if let Some(Value::Array(rows)) = b.raw.get_mut("returns").and_then(|e| e.get_mut("rows")) {
        for row in rows.iter_mut() {
            if let Value::Array(cells) = row
                && cells.first().and_then(Value::as_str) == Some("06-12-2026")
                && cells.get(2).and_then(Value::as_str) == Some("2")
            {
                cells[2] = Value::from("5");
            }
        }
    }
    let r = ultron_sales::shadow("sale", &b).expect("a shadow").expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["RETURN cells"]);
}

#[test]
fn work_schedule_matches_python() {
    let b = bundle(&fixture("work_schedule.json"));
    let r = ultron_sales::shadow("work-schedule", &b)
        .expect("a shadow")
        .expect("compare");
    assert_eq!(r.checks.len(), 5);
    assert!(differing(&r).is_empty(), "{:?}", differing(&r));
}

#[test]
fn work_schedule_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("work_schedule.json"));
    // the weekly review's run of Monday 30 Nov missing from GitHub's history: its box turns from done to due (red)
    if let Some(Value::Array(runs)) = b.raw.get_mut("schedule").and_then(|s| s.get_mut("runs")) {
        for pair in runs.iter_mut() {
            if pair.get(0).and_then(Value::as_str) == Some("weekly.yml")
                && let Some(Value::Array(list)) = pair.get_mut(1)
            {
                list.retain(|v| !v.as_str().unwrap_or_default().starts_with("2026-11-30"));
            }
        }
    }
    let r = ultron_sales::shadow("work-schedule", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["month sheet cells", "day colours"]);
}

#[test]
fn flipkart_listing_file_matches_python() {
    let b = bundle(&fixture("flipkart_listing_file.json"));
    let r = ultron_sales::shadow("flipkart-listing-file", &b)
        .expect("a shadow")
        .expect("compare");
    assert_eq!(r.checks.len(), 4);
    assert!(differing(&r).is_empty(), "{:?}", differing(&r));
}

#[test]
fn flipkart_listing_file_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("flipkart_listing_file.json"));
    // an active listing's own stock read as 9, not 1, after Python wrote the file
    if let Some(Value::Array(own)) = b
        .raw
        .get_mut("listing_file")
        .and_then(|l| l.pointer_mut("/stock/LST0001/NON_FBF"))
    {
        own[0]["quantity"] = Value::from("9");
    }
    let r = ultron_sales::shadow("flipkart-listing-file", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["listing rows", "Telegram report"]);
}

#[test]
fn flipkart_calc_matches_python() {
    let b = bundle(&fixture("flipkart_calc.json"));
    let r = ultron_sales::shadow("flipkart-calc", &b)
        .expect("a shadow")
        .expect("compare");
    assert_eq!(r.checks.len(), 7);
    assert!(differing(&r).is_empty(), "{:?}", differing(&r));
}

#[test]
fn flipkart_calc_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("flipkart_calc.json"));
    // the calculator's commission at SP 500 for the first group answered Rs 99.99 after Python read it
    if let Some(answer) = b
        .raw
        .get_mut("calc")
        .and_then(|c| c.pointer_mut("/raw/0/1"))
        .and_then(Value::as_array_mut)
        .and_then(|a| a.iter_mut().find(|x| x[0] == 500))
    {
        answer[1]["zone_level_splits"][0]["settlement_calculator"]["feeGroups"][0]["nationalValue"] =
            Value::from("99.99");
    }
    let r = ultron_sales::shadow("flipkart-calc", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert_eq!(bad, ["calculator answers read"]);
}

#[test]
fn flipkart_price_matches_python() {
    for (name, checks) in [("flipkart_price.json", 8), ("flipkart_price_part.json", 7)] {
        let b = bundle(&fixture(name));
        let r = ultron_sales::shadow("flipkart-price", &b)
            .expect("a shadow")
            .expect("compare");
        assert_eq!(r.checks.len(), checks, "{name}");
        assert!(differing(&r).is_empty(), "{name}: {:?}", differing(&r));
    }
}

#[test]
fn flipkart_price_change_shows_as_a_difference() {
    let mut b = bundle(&fixture("flipkart_price.json"));
    // Flipkart's first update answered "refused" instead of "updated" after Python read it
    if let Some(answer) = b.raw.get_mut("updates").and_then(|u| u.pointer_mut("/0/1/answer")) {
        *answer = serde_json::json!({"status": "FAILURE", "errors": [{"description": "busy"}]});
    }
    let r = ultron_sales::shadow("flipkart-price", &b)
        .expect("a shadow")
        .expect("compare");
    let bad: Vec<&str> = r.checks.iter().filter(|c| !c.same).map(|c| c.name.as_str()).collect();
    assert!(
        bad.contains(&"Steps sheet") && bad.contains(&"Telegram report"),
        "{bad:?}"
    );
}
