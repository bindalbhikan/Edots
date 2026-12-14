//! The 9 AM morning reports batch (`reports/pipeline.py`), its plan only: which report windows it works out, whether
//! each is already saved in DAILY REPORTS (so a second try asks for nothing again) and the Telegram alert of the parts
//! that failed. The asking, waiting and saving stay Python's (one portal login each, no second session); the Myntra
//! part is the Myntra daily reports run, shadowed by the Myntra crate.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{Duration, NaiveDate};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, parse_date};

/// `core/config.num`: `int(env(name) or default)`, the default when the text is not a whole number.
pub fn num(env: &Value, name: &str, default: i64) -> i64 {
    let text = env.get(name).and_then(Value::as_str).unwrap_or("").trim().to_string();
    if text.is_empty() {
        return default;
    }
    text.replace('_', "").parse::<i64>().unwrap_or(default)
}

/// `myntra_spf._windows`' split: date ranges of at most 30 days covering `days` days to `end`, oldest first.
pub fn split(days: i64, end: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    let mut stop = end;
    while (out.len() as i64) * 30 < days {
        let start = (stop - Duration::days(29)).max(end - Duration::days(days - 1));
        out.push((start, stop));
        stop = start - Duration::days(1);
    }
    out.reverse();
    out
}

/// `portal_sale.live_chunks`: the Myntra order windows (60 days to yesterday, 30 days each).
pub fn live_chunks(env: &Value, today: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    split(num(env, "MYNTRA_SPF_ORDER_DAYS", 60), today - Duration::days(1))
}

/// `ajio_spf.rtv_start`: where the INPUT LOG coverage first breaks, at most RTV_REFRESH_DAYS back.
pub fn rtv_start(env: &Value, today: NaiveDate, spans: &[(NaiveDate, NaiveDate)]) -> NaiveDate {
    let refresh = today - Duration::days(num(env, "RTV_REFRESH_DAYS", 90));
    let Some(&(_, mut reach)) = spans.first() else {
        return refresh;
    };
    for &(start, end) in &spans[1..] {
        if start > reach + Duration::days(1) {
            break;
        }
        reach = reach.max(end);
    }
    (reach + Duration::days(1)).min(refresh)
}

/// `ajio_spf.cn_start`: a month before the oldest open return, at least CN_DAYS, at most CN_MAX_DAYS back.
pub fn cn_start(env: &Value, today: NaiveDate, oldest: Option<NaiveDate>) -> NaiveDate {
    let floor = today - Duration::days(num(env, "CN_DAYS", 120));
    let month_before = oldest.unwrap_or(today) - Duration::days(30);
    floor
        .min(month_before)
        .max(today - Duration::days(num(env, "CN_MAX_DAYS", 400)))
}

const KINDS: [(&str, &str); 3] = [
    ("orders", "ORDER REPORT"),
    ("returns", "RETURN REPORT"),
    ("credit notes", "CREDIT NOTE REPORT"),
];

/// `daily_reports.days_of`: (first, last) of a saved file's name, None when it is not one of this kind's files.
pub fn days_of(portal: &str, kind: &str, name: &str) -> Option<(NaiveDate, NaiveDate)> {
    let words = KINDS.iter().find(|(k, _)| *k == kind)?.1;
    let rest = name.strip_prefix(&format!("{} {words} ", portal.to_uppercase()))?;
    let (first, rest) = rest.split_once(" TO ")?;
    let (last, ext) = rest.split_once('.')?;
    let ext_ok = !ext.is_empty() && ext.chars().all(|c| c.is_alphanumeric() || c == '_');
    let date_ok = |t: &str| t.len() == 10 && t.as_bytes()[4] == b'-' && t.as_bytes()[7] == b'-';
    if !ext_ok || !date_ok(first) || !date_ok(last) {
        return None;
    }
    Some((parse_date(first)?, parse_date(last)?))
}

/// `daily_reports._pick`: the files touching first..last, newest first, leaving out one that shares a day with a
/// newer one.
fn pick(found: &[(String, NaiveDate, NaiveDate)], first: NaiveDate, last: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    let mut sorted: Vec<_> = found.to_vec();
    // Python sorts by (last, first) reversed, stably over the folder's name order
    sorted.sort_by_key(|x| std::cmp::Reverse((x.2, x.1)));
    let mut out: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for (_, a, b) in sorted {
        if b < first || a > last || out.iter().any(|&(x, y)| a <= y && x <= b) {
            continue;
        }
        out.push((a, b));
    }
    out
}

/// `daily_reports.have` (Flipkart: the file of exactly these days) or `covers` (AJIO: every day held).
pub fn saved(portal: &str, kind: &str, first: NaiveDate, last: NaiveDate, names: Option<&[String]>) -> bool {
    let Some(names) = names else {
        return false;
    };
    let ours: Vec<(String, NaiveDate, NaiveDate)> = names
        .iter()
        .filter_map(|n| days_of(portal, kind, n).map(|(a, b)| (n.clone(), a, b)))
        .collect();
    if portal == "FLIPKART" {
        return ours.iter().any(|(_, a, b)| (*a, *b) == (first, last));
    }
    let held: BTreeSet<NaiveDate> = pick(&ours, first, last)
        .into_iter()
        .flat_map(|(a, b)| (0..=(b - a).num_days()).map(move |i| a + Duration::days(i)))
        .collect();
    (0..=(last - first).num_days()).all(|i| held.contains(&(first + Duration::days(i))))
}

/// The batch's Telegram alert: the failed parts other than the Myntra run's own (it sends its own message).
pub fn message(failed: &[String]) -> Option<String> {
    let alerts: Vec<String> = failed
        .iter()
        .filter(|f| !f.starts_with("Myntra: some"))
        .map(|f| format!("• {}", esc(f)))
        .collect();
    if alerts.is_empty() {
        return None;
    }
    Some(format!(
        "❌ <b>Morning reports batch: not every report was saved</b>\n<i>the workings that need one run without it and \
         name it</i>\n\n{}",
        alerts.join("\n")
    ))
}

fn dates(v: &Value) -> Option<(NaiveDate, NaiveDate)> {
    let a = parse_date(v.get(0)?.as_str()?)?;
    let b = parse_date(v.get(1)?.as_str()?)?;
    Some((a, b))
}

/// "AJIO credit notes 2026-08-17 to 2026-12-15" -> "AJIO credit notes".
fn kind_of(window: &str) -> String {
    let words: Vec<&str> = window.split(' ').collect();
    words[..words.len().saturating_sub(3)].join(" ")
}

fn day(d: NaiveDate) -> Value {
    json!(d.format("%Y-%m-%d").to_string())
}

/// The batch's bundle against these rules.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("reports");
    let today = b.date("today")?;
    let env = b.value("env").clone();
    let chunks = live_chunks(&env, today);
    let parts: Vec<String> = b
        .value("parts")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect();
    let looked = b.value("looked").as_array().cloned().unwrap_or_default();

    // the windows the batch works out
    let mut rust_windows = BTreeSet::new();
    if parts.iter().any(|p| p == "flipkart") {
        rust_windows.insert(format!(
            "FLIPKART orders {} to {}",
            chunks[0].0,
            chunks[chunks.len() - 1].1
        ));
    }
    if b.has("ajio_from") {
        let spans: Vec<(NaiveDate, NaiveDate)> = b
            .value("input_log")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(dates)
            .collect();
        let oldest = b
            .value("open_days")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().and_then(parse_date))
            .min();
        let rtv_from = rtv_start(&env, today, &spans).min(chunks[0].0);
        let cn_from = cn_start(&env, today, oldest);
        r.same_value(
            "AJIO report windows start",
            b.value("ajio_from"),
            &json!({"returns": day(rtv_from), "credit notes": day(cn_from)}),
        );
        rust_windows.insert(format!("AJIO returns {rtv_from} to {today}"));
        rust_windows.insert(format!("AJIO credit notes {cn_from} to {today}"));
        rust_windows.insert(format!("AJIO orders {} to {}", chunks[0].0, chunks[chunks.len() - 1].1));
    }
    let python_windows: BTreeSet<String> = looked
        .iter()
        .map(|l| {
            format!(
                "{} {} {} to {}",
                l["portal"].as_str().unwrap_or(""),
                l["kind"].as_str().unwrap_or(""),
                l["first"].as_str().unwrap_or(""),
                l["last"].as_str().unwrap_or("")
            )
        })
        .collect();
    // a part that failed mid-way looked at fewer kinds: then only the kinds it looked at are compared
    let failed_any = b.value("failed").as_array().is_some_and(|f| !f.is_empty());
    if failed_any {
        let kinds: BTreeSet<String> = python_windows.iter().map(|w| kind_of(w)).collect();
        rust_windows.retain(|w| kinds.contains(&kind_of(w)));
    }
    if !looked.is_empty() || !rust_windows.is_empty() {
        r.same_set("report windows", &python_windows, &rust_windows);
    }

    // already saved? (a second try asks for nothing again)
    let python_saved: Vec<Value> = looked.iter().map(|l| l["saved"].clone()).collect();
    let rust_saved: Vec<Value> = looked
        .iter()
        .map(|l| {
            let names: Option<Vec<String>> = l["names"]
                .as_array()
                .map(|a| a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect());
            let (Some(first), Some(last)) = (
                l["first"].as_str().and_then(parse_date),
                l["last"].as_str().and_then(parse_date),
            ) else {
                return Value::Null;
            };
            json!(saved(
                l["portal"].as_str().unwrap_or(""),
                l["kind"].as_str().unwrap_or(""),
                first,
                last,
                names.as_deref()
            ))
        })
        .collect();
    r.same_value("already saved", &Value::Array(python_saved), &Value::Array(rust_saved));

    // the alert
    let failed: Vec<String> = b
        .value("failed")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(str::to_string))
        .collect();
    let python_text = b.value("text").as_str().unwrap_or("").to_string();
    r.same_text("telegram text", &python_text, &message(&failed).unwrap_or_default());
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("date")
    }

    #[test]
    fn sixty_days_in_two_windows() {
        let got = split(60, d(2026, 12, 14));
        assert_eq!(
            got,
            vec![(d(2026, 10, 16), d(2026, 11, 14)), (d(2026, 11, 15), d(2026, 12, 14))]
        );
    }

    #[test]
    fn names_say_their_days() {
        let n = "FLIPKART ORDER REPORT 2026-10-16 TO 2026-12-14.xlsx";
        assert_eq!(
            days_of("FLIPKART", "orders", n),
            Some((d(2026, 10, 16), d(2026, 12, 14)))
        );
        assert_eq!(days_of("AJIO", "orders", n), None);
        assert_eq!(days_of("FLIPKART", "orders", "FLIPKART SALE NOV-26.xlsx"), None);
    }
}
