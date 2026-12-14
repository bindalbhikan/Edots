//! Myntra order and return history (Python `src/ultron/workings/myntra_history/pipeline.py`): the months asked for
//! (--from .. --to), the months each account x report still has to get (those not in the Drive folder yet), the merged
//! file of every month (ACCOUNT and MONTH first, the reports' columns in the order first seen, zipped over 30 MB) and
//! both Telegram texts. Asking the portal for the reports, downloading them, reading the CSVs and Drive stay in Python.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::{Datelike, Months, NaiveDate};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle};
use crate::compare::Report;
use crate::pyfmt;

const ZIP_OVER: u64 = 30_000_000;

/// `months`: (first day, last day) of every calendar month from `first`'s to `last`'s.
pub fn months(first: NaiveDate, last: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    let Some(mut m) = first.with_day(1) else { return out };
    while m <= last {
        let Some(next) = m.checked_add_months(Months::new(1)) else {
            break;
        };
        out.push((m, next.pred_opt().unwrap_or(next)));
        m = next;
    }
    out
}

/// `tag`: "APR-25".
pub fn tag(d: NaiveDate) -> String {
    d.format("%b-%y").to_string().to_uppercase()
}

/// A monthly file's name on Drive.
fn file(account: &str, label: &str, start: NaiveDate) -> String {
    format!("{account} {label} {}.csv", tag(start))
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|x| bundle::text(x).unwrap_or_default()).collect())
        .unwrap_or_default()
}

fn month(text: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{text}-01"), "%Y-%m-%d").with_context(|| format!("month {text:?}"))
}

/// The merged file of one report: (name, rows, columns), None without a monthly file.
pub fn merged(label: &str, first: NaiveDate, last: NaiveDate, merge: &Value) -> Option<(String, i64, Vec<String>)> {
    let frames = merge.get("frames")?.as_array()?;
    if frames.is_empty() {
        return None;
    }
    let mut columns: Vec<String> = vec!["ACCOUNT".into(), "MONTH".into()];
    let mut seen: HashSet<String> = columns.iter().cloned().collect();
    let mut rows = 0;
    for f in frames {
        for c in strings(f.get(2)) {
            if seen.insert(c.clone()) {
                columns.push(c);
            }
        }
        rows += f.get(3).and_then(Value::as_i64).unwrap_or(0);
    }
    let mut name = format!("MYNTRA {label} ALL ACCOUNTS {} TO {}.csv", tag(first), tag(last));
    if merge.get("size").and_then(Value::as_u64).unwrap_or(0) > ZIP_OVER {
        name = name.replace(".csv", ".zip");
    }
    Some((name, rows, columns))
}

/// The fetch step's Telegram text when some months were not got.
pub fn fetch_text(accounts: &[String], labels: &[String], results: &Value) -> Value {
    let failed = results
        .get("failed")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if failed.is_empty() {
        return Value::Null;
    }
    let saved = results.get("saved").and_then(Value::as_array).map_or(0, Vec::len);
    let lines: Vec<String> = failed
        .iter()
        .take(30)
        .map(|f| {
            let x = strings(Some(f));
            let at = |i: usize| x.get(i).cloned().unwrap_or_default();
            format!("  {} {} {}: {}", at(0), at(1), at(2), esc(&at(3)))
        })
        .collect();
    json!(format!(
        "⚠️ <b>Myntra history · {} {}</b>: {saved} months saved, not got:\n{}",
        accounts.join("/"),
        labels.join("/"),
        lines.join("\n")
    ))
}

/// The merge step's Telegram summary.
pub fn summary(
    (first, last): (NaiveDate, NaiveDate),
    accounts: &[String],
    labels: &[String],
    wanted: &[(NaiveDate, NaiveDate)],
    have: &HashMap<(String, String), HashSet<String>>,
    merged: &[(String, Option<(String, i64)>)],
) -> String {
    let empty = HashSet::new();
    let mut missing = Vec::new();
    for label in labels {
        for account in accounts {
            let files = have.get(&(label.clone(), account.clone())).unwrap_or(&empty);
            missing.extend(
                wanted
                    .iter()
                    .filter(|(s, _)| !files.contains(&file(account, label, *s)))
                    .map(|(s, _)| format!("{account} {label} {}", tag(*s))),
            );
        }
    }
    let total = wanted.len() * accounts.len() * labels.len();
    let (from, to) = (tag(first), tag(last));
    let mut msg = vec![
        format!("📥 <b>Myntra order + return reports · {from} to {to}</b>"),
        format!("{} of {total} monthly files on Drive", total - missing.len()),
    ];
    for (label, m) in merged {
        if let Some((name, rows)) = m {
            msg.push(format!("• {label}: {} rows in {}", pyfmt::thousands(*rows), esc(name)));
        }
    }
    if !missing.is_empty() {
        let shown: Vec<&str> = missing.iter().take(40).map(String::as_str).collect();
        msg.push(format!("⚠️ Missing ({}): {}", missing.len(), shown.join(", ")));
    }
    msg.push(format!(
        "📁 Drive: AGENT WORK/MYNTRA/MYNTRA ORDER RETURN REPORTS {from} TO {to}"
    ));
    msg.join("\n")
}

/// The history run's steps, ported and compared with Python's.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-history");
    let args = b.need("args")?;
    let first = month(args.get("from").and_then(Value::as_str).unwrap_or_default())?;
    let last = month(args.get("to").and_then(Value::as_str).unwrap_or_default())?;
    let accounts = strings(args.get("accounts"));
    let labels = strings(args.get("labels"));
    let wanted = months(first, last);
    let mine: Vec<Value> = wanted
        .iter()
        .map(|(s, e)| json!([s.to_string(), e.to_string()]))
        .collect();
    rep.value(
        "months asked for",
        &json!(mine),
        b.get("wanted").unwrap_or(&Value::Null),
    );

    for f in b.get("fetch").and_then(Value::as_array).cloned().unwrap_or_default() {
        let at = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let (account, label) = (at("account"), at("label"));
        let have: HashSet<String> = strings(f.get("have")).into_iter().collect();
        let todo: Vec<Value> = wanted
            .iter()
            .filter(|(s, _)| !have.contains(&file(&account, &label, *s)))
            .map(|(s, e)| json!([s.to_string(), e.to_string()]))
            .collect();
        rep.value(
            &format!("{account} {label} months to get"),
            &json!(todo),
            f.get("todo").unwrap_or(&Value::Null),
        );
    }
    if let Some(results) = b.get("results") {
        let text = fetch_text(&accounts, &labels, results);
        rep.value(
            "fetch Telegram text",
            &text,
            b.get("fetch_text").unwrap_or(&Value::Null),
        );
    }

    let merges: HashMap<String, Value> = b
        .get("merge")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|m| {
                    (
                        m.get("label").and_then(Value::as_str).unwrap_or_default().to_string(),
                        m.clone(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut done = Vec::new();
    for label in &labels {
        let Some(m) = merges.get(label) else {
            done.push((label.clone(), None));
            continue;
        };
        let got = merged(label, first, last, m);
        let mine = got.as_ref().map_or(Value::Null, |(n, r, _)| json!([n, r]));
        rep.value(
            &format!("{label} merged file"),
            &mine,
            m.get("result").unwrap_or(&Value::Null),
        );
        if let Some((_, _, cols)) = &got {
            rep.value(
                &format!("{label} merged columns"),
                &json!(cols),
                m.get("columns").unwrap_or(&Value::Null),
            );
        }
        done.push((label.clone(), got.map(|(n, r, _)| (n, r))));
    }

    if let Some(text) = b.get("text") {
        let have: HashMap<(String, String), HashSet<String>> = b
            .get("have")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|h| {
                        let at = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                        (
                            (at("label"), at("account")),
                            strings(h.get("files")).into_iter().collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mine = summary((first, last), &accounts, &labels, &wanted, &have, &done);
        rep.text("Telegram text", &mine, text.as_str().unwrap_or_default());
    }
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_list() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).expect("a date");
        let w = months(d(2025, 12, 15), d(2026, 2, 1));
        assert_eq!(
            w,
            vec![
                (d(2025, 12, 1), d(2025, 12, 31)),
                (d(2026, 1, 1), d(2026, 1, 31)),
                (d(2026, 2, 1), d(2026, 2, 28))
            ]
        );
        assert_eq!(tag(d(2025, 4, 1)), "APR-25");
    }
}
