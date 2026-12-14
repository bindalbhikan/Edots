//! Myntra daily reports (Python `src/ultron/workings/myntra_reports/pipeline.py` and `workbook.py`): the return
//! delivery rows of the 30 days per account (PPMP warehouses, customer return / RTO / cancelled), the days left blank
//! while Myntra's data has not come, the DATA sheet of the workbook and the Telegram message. Asking for and waiting
//! on the portal's report jobs stays in Python.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle, Table};
use crate::compare::Report;

const WORKBOOK: &str = "MYNTRA DAILY RETURN DELIVERY REPORT.xlsx";

/// CUSTOMER RETURN, RTO, CANCELLED, TOTAL.
pub type Split = [i64; 4];

fn split_value(s: &Split) -> Value {
    json!({"CUSTOMER RETURN": s[0], "RTO": s[1], "CANCELLED": s[2], "TOTAL": s[3]})
}

/// `pclean_id`: an id without a trailing ".0".
fn clean_id(s: &str) -> String {
    s.strip_suffix(".0").unwrap_or(s).to_string()
}

/// One return delivery line.
#[derive(Debug, Clone)]
pub struct Delivery {
    pub warehouse: Option<String>,
    pub kind: Option<String>,
    pub order: Option<String>,
    pub day: Option<NaiveDate>,
}

fn day_of(v: Option<String>) -> Option<NaiveDate> {
    let s: String = v?.chars().take(10).collect();
    NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()
}

/// The delivery table's lines, each with its day (deliver_to_seller_date, else gatepass_lastmodified).
pub fn deliveries(t: &Table) -> Vec<Delivery> {
    let c = |r: &[Value], k: &str| bundle::text(t.cell(r, k));
    t.rows
        .iter()
        .map(|r| Delivery {
            warehouse: c(r, "warehouse_id"),
            kind: c(r, "type"),
            order: c(r, "order_id"),
            day: day_of(c(r, "deliver_to_seller_date")).or_else(|| day_of(c(r, "gatepass_lastmodified"))),
        })
        .collect()
}

/// Python `order_status`: the first status of each order release id (None for no orders).
pub fn order_status(t: &Table) -> Option<HashMap<String, Option<String>>> {
    if t.rows.is_empty() {
        return None;
    }
    let mut out = HashMap::new();
    for r in &t.rows {
        if let Some(id) = bundle::text(t.cell(r, "order release id")) {
            out.entry(clean_id(&id))
                .or_insert_with(|| bundle::text(t.cell(r, "order status")));
        }
    }
    Some(out)
}

fn ours<'a>(lines: &'a [Delivery], ppmp: &HashSet<String>) -> Vec<&'a Delivery> {
    lines
        .iter()
        .filter(|l| l.warehouse.as_ref().is_some_and(|w| ppmp.contains(&clean_id(w))))
        .collect()
}

/// Python `delivery_split` of one day's lines.
pub fn delivery_split(lines: &[&Delivery], status: Option<&HashMap<String, Option<String>>>) -> Split {
    let kind = |l: &&&Delivery, k: &str| l.kind.as_deref() == Some(k);
    let returns = lines.iter().filter(|l| kind(l, "Return")).count() as i64;
    let rto: Vec<&&Delivery> = lines.iter().filter(|l| kind(l, "RTO_or_Cancel")).collect();
    let cancelled = match status {
        Some(st) if !rto.is_empty() => rto
            .iter()
            .filter(|l| {
                l.order
                    .as_ref()
                    .is_some_and(|o| st.get(&clean_id(o)).is_some_and(|s| s.as_deref() == Some("F")))
            })
            .count() as i64,
        _ => 0,
    };
    [returns, rto.len() as i64 - cancelled, cancelled, lines.len() as i64]
}

/// Python `data_gaps`.
pub fn data_gaps(rows: &[(NaiveDate, Split)], closed: &HashSet<NaiveDate>) -> Vec<NaiveDate> {
    if rows.is_empty() {
        return vec![];
    }
    let mut totals: Vec<(NaiveDate, i64)> = rows.iter().map(|(d, s)| (*d, s[3])).collect();
    totals.sort_by_key(|t| t.0);
    let sum: i64 = totals.iter().map(|t| t.1).sum();
    if (sum as f64) / (totals.len() as f64) < 10.0 {
        return vec![];
    }
    let empty = |t: &(NaiveDate, i64)| t.1 == 0 && !closed.contains(&t.0);
    let (mut gaps, mut run): (Vec<NaiveDate>, Vec<NaiveDate>) = (vec![], vec![]);
    let mut items: Vec<Option<(NaiveDate, i64)>> = totals.into_iter().map(Some).collect();
    items.push(None);
    for item in items {
        if let Some(t) = item
            && empty(&t)
            && run.last().is_none_or(|l| t.0 - *l == Duration::days(1))
        {
            run.push(t.0);
            continue;
        }
        if run.len() >= 2 {
            gaps.extend(run.iter().copied());
        }
        run = match item {
            Some(t) if empty(&t) => vec![t.0],
            _ => vec![],
        };
    }
    gaps
}

/// Python `window_rows`: ([(day, split)] the data holds, [days left blank], the last PPMP delivery day).
pub fn window_rows(
    lines: &[Delivery],
    orders: &Table,
    first: NaiveDate,
    last: NaiveDate,
    ppmp: &HashSet<String>,
    closed: &HashSet<NaiveDate>,
) -> (Vec<(NaiveDate, Split)>, Vec<NaiveDate>, Option<NaiveDate>) {
    let mine = ours(lines, ppmp);
    let through = mine.iter().filter_map(|l| l.day).max();
    let status = order_status(orders);
    let (mut rows, mut blank) = (vec![], vec![]);
    let mut d = first;
    while d <= last {
        match through {
            Some(t) if d <= t => {
                let day: Vec<&Delivery> = mine.iter().copied().filter(|l| l.day == Some(d)).collect();
                rows.push((d, delivery_split(&day, status.as_ref())));
            }
            _ => blank.push(d),
        }
        d += Duration::days(1);
    }
    for g in data_gaps(&rows, closed) {
        rows.retain(|r| r.0 != g);
        blank.push(g);
    }
    blank.sort();
    (rows, blank, through)
}

/// Python `day_ranges`: "11 Nov to 15 Nov, 17 Nov".
pub fn day_ranges(days: &[NaiveDate]) -> String {
    let mut days = days.to_vec();
    days.sort();
    let mut out: Vec<String> = vec![];
    let mut run: Vec<NaiveDate> = vec![];
    let flush = |run: &[NaiveDate], out: &mut Vec<String>| {
        if let (Some(a), Some(b)) = (run.first(), run.last()) {
            out.push(if run.len() > 1 {
                format!("{} to {}", a.format("%d %b"), b.format("%d %b"))
            } else {
                a.format("%d %b").to_string()
            });
        }
    };
    for d in days {
        if run.last().is_some_and(|l| d - *l == Duration::days(1)) {
            run.push(d);
            continue;
        }
        flush(&run, &mut out);
        run = vec![d];
    }
    flush(&run, &mut out);
    out.join(", ")
}

fn date_text(d: &NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// Python `workbook.merged`: the DATA sheet's rows after the new rows replace those of the same day and portal.
pub fn merged(
    existing: &[Value],
    rows: &[(NaiveDate, String, Split)],
    drop: &BTreeSet<(NaiveDate, String)>,
) -> Vec<Value> {
    let mut keys: HashSet<(String, String)> = rows.iter().map(|(d, p, _)| (date_text(d), p.clone())).collect();
    keys.extend(drop.iter().map(|(d, p)| (date_text(d), p.clone())));
    let mut kept: Vec<(Option<NaiveDate>, Value)> = vec![];
    for v in existing {
        let cells = v.as_array().cloned().unwrap_or_default();
        let first = cells.first().cloned().unwrap_or(Value::Null);
        if first.is_null() || first.as_str() == Some("") {
            continue;
        }
        // a date or a time (openpyxl gives a time for a date cell): its day
        let day = bundle::date(&first).filter(|_| bundle::time(&first).is_some());
        let d = day.map_or(first.clone(), |x| json!(date_text(&x)));
        let portal = crate::bundle::or_empty(cells.get(1).unwrap_or(&Value::Null))
            .trim()
            .to_string();
        if !keys.contains(&(bundle::text(&d).unwrap_or_default(), portal)) {
            let mut row = vec![d];
            row.extend(cells.iter().skip(1).take(5).cloned());
            kept.push((day, Value::Array(row)));
        }
    }
    for (d, p, s) in rows {
        let mut row = vec![json!(date_text(d)), json!(p)];
        row.extend(s.iter().map(|x| json!(x)));
        kept.push((Some(*d), Value::Array(row)));
    }
    let py_str = |v: &Value| {
        v.get(1)
            .map_or("None".into(), |p| bundle::text(p).unwrap_or_else(|| "None".into()))
    };
    kept.sort_by(|a, b| {
        (a.0.unwrap_or(NaiveDate::MIN), py_str(&a.1)).cmp(&(b.0.unwrap_or(NaiveDate::MIN), py_str(&b.1)))
    });
    kept.into_iter().map(|k| k.1).collect()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(bundle::text).collect())
        .unwrap_or_default()
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-reports");
    let day = b.date("day")?;
    let accounts = strings(b.get("accounts"));
    let ppmp: HashSet<String> = strings(b.get("ppmp")).into_iter().collect();
    let closed: HashSet<NaiveDate> = b
        .get("closed")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(bundle::date).collect())
        .unwrap_or_default();
    let portals: HashMap<String, String> = b
        .get("portals")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((bundle::text(p.get(0)?)?, bundle::text(p.get(1)?)?)))
                .collect()
        })
        .unwrap_or_default();
    let portal = |a: &str| portals.get(a).cloned().unwrap_or_else(|| a.to_string());
    let jobs: HashMap<String, Vec<String>> = b
        .get("jobs")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((bundle::text(p.get(0)?)?, strings(p.get(1)))))
                .collect()
        })
        .unwrap_or_default();
    let unread: HashMap<String, String> = b
        .get("unread")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((bundle::text(p.get(0)?)?, bundle::text(p.get(1)?)?)))
                .collect()
        })
        .unwrap_or_default();
    let mut read: HashMap<String, &Value> = HashMap::new();
    for r in b
        .get("reports")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        read.insert(r.get("account").and_then(bundle::text).unwrap_or_default(), r);
    }
    let mut notes = strings(b.get("notes_made"));
    let mut rows: Vec<(NaiveDate, String, Split)> = vec![];
    let mut drop: BTreeSet<(NaiveDate, String)> = BTreeSet::new();
    let mut waiting: Vec<String> = vec![];
    for a in &accounts {
        if !jobs.get(a).is_some_and(|j| j.iter().any(|x| x == "Return Delivery")) {
            notes.push(format!("{a}: no return delivery report, its workbook rows not written"));
            continue;
        }
        if let Some(n) = unread.get(a) {
            notes.push(n.clone());
            continue;
        }
        let r = read
            .get(a)
            .with_context(|| format!("{a}: no return delivery recorded"))?;
        let first = bundle::date(r.get("first").unwrap_or(&Value::Null)).context("first")?;
        let last = bundle::date(r.get("last").unwrap_or(&Value::Null)).context("last")?;
        let lines = deliveries(&Table::from_value(r.get("delivery").unwrap_or(&Value::Null)));
        let orders = Table::from_value(r.get("orders").unwrap_or(&Value::Null));
        let (got, blank, through) = window_rows(&lines, &orders, first, last, &ppmp, &closed);
        let mine = json!([
            got.iter()
                .map(|(d, s)| json!([date_text(d), split_value(s)]))
                .collect::<Vec<_>>(),
            blank.iter().map(date_text).collect::<Vec<_>>(),
            through.map(|t| date_text(&t)),
        ]);
        let py = json!([r.get("rows"), r.get("blank"), r.get("through")]);
        rep.value(&format!("{a} return delivery days"), &mine, &py);
        rows.extend(got.iter().map(|(d, s)| (*d, a.clone(), *s)));
        drop.extend(blank.iter().map(|d| (*d, portal(a))));
        if !blank.is_empty() {
            let upto = through.map_or("none in 30 days".to_string(), |t| t.format("%d %b").to_string());
            waiting.push(format!(
                "{a}: Myntra's data has no PPMP return deliveries for {} (data up to {upto}); left blank, filled by a later run",
                day_ranges(&blank)
            ));
        }
    }
    if let Some(n) = b.get("book_note").and_then(bundle::text) {
        notes.push(n);
    }
    let mine_rows: Vec<Value> = rows
        .iter()
        .map(|(d, a, s)| json!([date_text(d), a, split_value(s)]))
        .collect();
    rep.value(
        "workbook rows",
        &json!(mine_rows),
        b.get("rows").unwrap_or(&Value::Null),
    );
    let mine_drop: Vec<Value> = drop.iter().map(|(d, p)| json!([date_text(d), p])).collect();
    rep.value(
        "days left blank",
        &json!(mine_drop),
        b.get("drop").unwrap_or(&Value::Null),
    );
    if let Some(m) = b.get("merged").and_then(Value::as_array).and_then(|a| a.first()) {
        let existing = m.get(0).and_then(Value::as_array).cloned().unwrap_or_default();
        let named: Vec<(NaiveDate, String, Split)> = rows.iter().map(|(d, a, s)| (*d, portal(a), *s)).collect();
        rep.value(
            "DATA sheet",
            &json!(merged(&existing, &named, &drop)),
            m.get(3).unwrap_or(&Value::Null),
        );
    }
    // the message
    let results: Vec<(String, Vec<(String, String)>)> = b
        .get("results")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| {
                    let made = r
                        .get(1)
                        .and_then(Value::as_array)
                        .map(|m| {
                            m.iter()
                                .filter_map(|p| Some((bundle::text(p.get(0)?)?, bundle::text(p.get(1)?)?)))
                                .collect()
                        })
                        .unwrap_or_default();
                    (r.get(0).and_then(bundle::text).unwrap_or_default(), made)
                })
                .collect()
        })
        .unwrap_or_default();
    let book = b.get("book").and_then(bundle::text).unwrap_or_default();
    let mut out = vec![
        format!("📊 <b>Myntra daily reports · {}</b>", day.format("%d %b %Y")),
        "<i>made on the partner portal; no report file saved</i>".to_string(),
    ];
    let yday: Vec<&Split> = rows.iter().filter(|r| r.0 == day).map(|r| &r.2).collect();
    if !yday.is_empty() {
        let total = |i: usize| yday.iter().map(|s| s[i]).sum::<i64>();
        out.push(String::new());
        out.push(
            format!("📦 <b>Return delivery {}: {}</b>", day.format("%d %b"), total(3))
                + &if yday.len() < accounts.len() {
                    format!(" ({} of {} accounts)", yday.len(), accounts.len())
                } else {
                    String::new()
                },
        );
        out.push(format!(
            "Customer return {} · RTO {} · Cancelled {}",
            total(0),
            total(1),
            total(2)
        ));
    }
    for a in &accounts {
        out.push(String::new());
        out.push(format!("<b>{}</b>", esc(a)));
        let made = results
            .iter()
            .find(|r| &r.0 == a)
            .map(|r| r.1.clone())
            .unwrap_or_default();
        out.extend(made.iter().map(|(l, s)| format!("✅ {}: {}", esc(l), esc(s))));
        if made.is_empty() {
            out.push("• no report".into());
        }
    }
    if !book.is_empty() {
        out.push(String::new());
        out.push(format!(
            "📗 <a href=\"{book}\">{WORKBOOK}</a> ({} rows written for the 30 days)",
            rows.len()
        ));
    }
    if !waiting.is_empty() || !notes.is_empty() {
        out.push(String::new());
        out.extend(waiting.iter().map(|w| format!("⏳ {}", esc(w))));
        out.extend(notes.iter().map(|n| format!("⚠️ {}", esc(n))));
    }
    rep.text(
        "telegram",
        &out.join("\n"),
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
    );
    Ok(rep)
}
