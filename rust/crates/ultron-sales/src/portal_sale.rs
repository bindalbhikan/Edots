//! Portal sale report (Python `src/ultron/workings/portal_sale/`): units per order day and block from the saved
//! portal reports (`numbers.py`: Myntra, Flipkart, AJIO), what each source writes into the month sheets
//! (`pipeline.write_source`: covered days, cells a source cannot know, days left out) and the Telegram report of the
//! month (`pipeline.report_text`). OMSGuru's and Seller Hub's numbers are taken as Python read them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use ultron_core::telegram::esc;
use ultron_workings::ajio_tat::bundle::{Bundle, text};

use crate::compare::{Grid, Report};
use crate::py::{date, num};

pub const BLOCKS: [&str; 9] = [
    "AZ/FX/FBA",
    "COCOBLU",
    "MEESHO",
    "AJIO B2C",
    "FLIPKART",
    "FBF",
    "MYNTRA",
    "SJIT",
    "NYKAA",
];
pub const METRICS: [&str; 3] = ["GROSS", "RETURN", "CANCEL"];

/// (order day, block) -> units, per metric.
type Counted = BTreeMap<String, BTreeMap<(NaiveDate, String), i64>>;
type Row = HashMap<String, Value>;

fn rows(v: Option<&Value>) -> Vec<Row> {
    let Some(v) = v else { return Vec::new() };
    let cols: Vec<String> = v
        .get("columns")
        .and_then(Value::as_array)
        .map(|c| c.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
        .unwrap_or_default();
    v.get("rows")
        .and_then(Value::as_array)
        .map(|rs| {
            rs.iter()
                .map(|r| {
                    let r = r.as_array().cloned().unwrap_or_default();
                    cols.iter()
                        .cloned()
                        .zip(r.into_iter().chain(std::iter::repeat(Value::Null)))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn cell<'a>(r: &'a Row, name: &str) -> &'a Value {
    r.get(name).unwrap_or(&Value::Null)
}

/// Stripped upper text, none as "" (`numbers._text`).
fn up(r: &Row, name: &str) -> String {
    text(cell(r, name)).map(|s| s.trim().to_uppercase()).unwrap_or_default()
}

/// A day from a text that starts with YYYY-MM-DD (`numbers._iso`).
fn iso(r: &Row, name: &str) -> Option<NaiveDate> {
    let s = text(cell(r, name))?;
    let head: String = s.chars().take(10).collect();
    NaiveDate::parse_from_str(&head, "%Y-%m-%d").ok()
}

/// AJIO's 'Wed Sep 30 23:21:44 IST 2026' (`numbers._ajio_date`).
fn ajio_day(r: &Row, name: &str) -> Option<NaiveDate> {
    let s = text(cell(r, name))?.replacen(" IST ", " ", usize::MAX);
    NaiveDateTime::parse_from_str(&s, "%a %b %d %H:%M:%S %Y")
        .ok()
        .map(|t| t.date())
}

/// A quantity: a number, else `default` (`numbers._qty`).
fn qty(r: &Row, name: &str, default: f64) -> f64 {
    num(cell(r, name)).unwrap_or(default)
}

#[derive(Default)]
struct Count {
    sums: BTreeMap<String, BTreeMap<(NaiveDate, String), f64>>,
}

impl Count {
    /// `numbers._count`: a day missing or units 0 left out; the sum cut to a whole number.
    fn add(&mut self, metric: &str, day: Option<NaiveDate>, block: &str, q: f64) {
        let Some(day) = day else { return };
        if q == 0.0 {
            return;
        }
        *self
            .sums
            .entry(metric.into())
            .or_default()
            .entry((day, block.into()))
            .or_default() += q;
    }

    fn done(self) -> Counted {
        let mut out = Counted::new();
        for m in METRICS {
            out.insert(m.into(), BTreeMap::new());
        }
        for (m, by) in self.sums {
            #[allow(clippy::cast_possible_truncation)]
            out.insert(m, by.into_iter().map(|(k, v)| (k, v as i64)).collect());
        }
        out
    }
}

fn myntra(rs: &[Row]) -> Counted {
    let mut c = Count::default();
    for r in rs {
        let day = iso(r, "created on");
        let block = if matches!(up(r, "po_type").as_str(), "FBM" | "SJIT") {
            "SJIT"
        } else {
            "MYNTRA"
        };
        let status = up(r, "order status");
        let rto = !cell(r, "rto creation date").is_null() || status == "RTO";
        let cancel = status == "F" && !rto;
        let returned = !cancel && (rto || !cell(r, "return creation date").is_null());
        c.add("GROSS", day, block, 1.0);
        c.add("RETURN", day, block, if returned { 1.0 } else { 0.0 });
        c.add("CANCEL", day, block, if cancel { 1.0 } else { 0.0 });
    }
    c.done()
}

fn flipkart(rs: &[Row]) -> Counted {
    let mut c = Count::default();
    for r in rs {
        let day = iso(r, "order_date");
        let q = qty(r, "quantity", 1.0);
        let kind: String = text(cell(r, "fulfilment_type"))
            .unwrap_or_else(|| "nan".into())
            .chars()
            .filter(|ch| !ch.is_whitespace() && *ch != '_')
            .collect::<String>()
            .to_uppercase();
        let block = if kind == "FBF" { "FBF" } else { "FLIPKART" };
        let status = up(r, "order_item_status");
        c.add("GROSS", day, block, q);
        let ret = status == "RETURNED" || status == "RETURN_REQUESTED";
        c.add("RETURN", day, block, if ret { q } else { 0.0 });
        c.add("CANCEL", day, block, if status == "CANCELLED" { q } else { 0.0 });
    }
    c.done()
}

fn ajio(orders: &[Row], returns: &[Row]) -> Counted {
    let mut c = Count::default();
    let mut first: HashMap<String, NaiveDate> = HashMap::new();
    for r in orders {
        let day = ajio_day(r, "cust order date");
        if let (Some(no), Some(d)) = (text(cell(r, "cust order no")), day) {
            first.entry(no).and_modify(|x| *x = (*x).min(d)).or_insert(d);
        }
        c.add("GROSS", day, "AJIO B2C", qty(r, "order qty", 1.0));
        c.add("CANCEL", day, "AJIO B2C", qty(r, "cancelled qty", 0.0));
    }
    // returns without cancelled pickups, one line per return order and SKU (the first), matched to their orders
    let mut seen: HashSet<(Option<String>, Option<String>)> = HashSet::new();
    for r in returns {
        let pickup = text(cell(r, "3pl delivery status"))
            .unwrap_or_else(|| "nan".into())
            .to_lowercase();
        if pickup.contains("cancel") {
            continue;
        }
        if !seen.insert((text(cell(r, "return order number")), text(cell(r, "seller sku")))) {
            continue;
        }
        let Some(day) = text(cell(r, "cust order no")).and_then(|no| first.get(&no).copied()) else {
            continue;
        };
        c.add("RETURN", Some(day), "AJIO B2C", qty(r, "return qty", 1.0));
    }
    c.done()
}

/// A recorded count ({metric: [[day, block, units], ...]}) as a grid "metric | day | block".
fn counted_grid(v: Option<&Value>) -> Grid {
    let mut out = Grid::new();
    let Some(Value::Object(m)) = v else { return out };
    for (metric, list) in m {
        for item in list.as_array().into_iter().flatten() {
            let a = item.as_array().cloned().unwrap_or_default();
            let key = format!(
                "{metric} | {} | {}",
                a.first().map(crate::compare::show).unwrap_or_default(),
                a.get(1).map(crate::compare::show).unwrap_or_default()
            );
            out.insert(
                key,
                BTreeMap::from([("units".to_string(), a.get(2).cloned().unwrap_or(Value::Null))]),
            );
        }
    }
    out
}

fn rust_grid(c: &Counted) -> Grid {
    let mut out = Grid::new();
    for (metric, by) in c {
        for ((d, b), n) in by {
            out.insert(
                format!("{metric} | {} | {b}", d.format("%Y-%m-%d")),
                BTreeMap::from([("units".to_string(), Value::from(*n))]),
            );
        }
    }
    out
}

/// One source as `write_source` saw it.
struct Source {
    values: HashMap<(String, NaiveDate, String), i64>,
    covered: BTreeMap<String, BTreeSet<NaiveDate>>,
    blank: HashSet<(NaiveDate, String, String)>,
}

fn source(v: &Value) -> Source {
    let mut values = HashMap::new();
    if let Some(Value::Object(m)) = v.get("values") {
        for (metric, list) in m {
            for item in list.as_array().into_iter().flatten() {
                let a = item.as_array().cloned().unwrap_or_default();
                if let (Some(d), Some(b), Some(n)) = (
                    a.first().and_then(date),
                    a.get(1).and_then(Value::as_str),
                    a.get(2).and_then(crate::py::int),
                ) {
                    values.insert((metric.clone(), d, b.to_string()), n);
                }
            }
        }
    }
    let covered = v
        .get("covered")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(b, days)| {
                    (
                        b.clone(),
                        days.as_array().into_iter().flatten().filter_map(date).collect(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let blank = v
        .get("blank")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let a = x.as_array()?;
            Some((
                date(a.first()?)?,
                a.get(1)?.as_str()?.to_string(),
                a.get(2)?.as_str()?.to_string(),
            ))
        })
        .collect();
    Source { values, covered, blank }
}

/// `write_source`: the cells written and the notes of days left out.
fn write_source(
    src: &Source,
    days: &[NaiveDate],
    notes: &mut Vec<String>,
    cells: &mut HashMap<(NaiveDate, String, String), i64>,
) {
    for (block, covered) in &src.covered {
        let mut left = Vec::new();
        for d in days {
            if covered.contains(d) {
                for m in METRICS {
                    if !src.blank.contains(&(*d, block.clone(), m.into())) {
                        let n = src.values.get(&(m.into(), *d, block.clone())).copied().unwrap_or(0);
                        cells.insert((*d, block.clone(), m.into()), n);
                    }
                }
            } else {
                left.push(*d);
            }
        }
        if let (Some(a), Some(b)) = (left.first(), left.last()) {
            notes.push(format!(
                "{block} left out: {} to {} ({} days)",
                a.format("%d %b"),
                b.format("%d %b"),
                left.len()
            ));
        }
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// `report_text` from the month's cells as the Python run read them.
fn report_text(day: NaiveDate, cells: &serde_json::Map<String, Value>, notes: &[String]) -> String {
    let mut lines = vec![format!(
        "{:<10}{:>6}{:>6}{:>6}{:>6}",
        "Channel", "Gross", "Ret", "Cncl", "Net"
    )];
    let mut total: HashMap<&str, i64> = HashMap::new();
    let mut partial: Vec<(String, Vec<NaiveDate>)> = Vec::new();
    for block in BLOCKS {
        let mut t: HashMap<&str, i64> = HashMap::new();
        let mut missing: BTreeSet<NaiveDate> = BTreeSet::new();
        for m in METRICS {
            let mut sum = 0i64;
            if let Some(Value::Array(list)) = cells.get(&format!("{block} | {m}")) {
                for item in list {
                    let a = item.as_array().cloned().unwrap_or_default();
                    let Some(d) = a.first().and_then(date) else { continue };
                    if d > day {
                        continue;
                    }
                    match a.get(1) {
                        Some(Value::Number(n)) => {
                            #[allow(clippy::cast_possible_truncation)]
                            let v = n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64);
                            sum += v;
                        }
                        _ => {
                            missing.insert(d);
                        }
                    }
                }
            }
            t.insert(m, sum);
        }
        let net = t["GROSS"] - t["RETURN"] - t["CANCEL"];
        for m in METRICS {
            *total.entry(m).or_default() += t[m];
        }
        *total.entry("NET").or_default() += net;
        let star = if missing.is_empty() { "" } else { "*" };
        if !missing.is_empty() {
            partial.push((block.to_string(), missing.into_iter().collect()));
        }
        let name: String = block.chars().take(10).collect();
        lines.push(format!(
            "{name:<10}{:>6}{:>6}{:>6}{net:>6}",
            format!("{}{star}", t["GROSS"]),
            t["RETURN"],
            t["CANCEL"]
        ));
    }
    let label = if partial.is_empty() { "Total" } else { "Total*" };
    let get = |k: &str| total.get(k).copied().unwrap_or(0);
    lines.push(format!(
        "{label:<10}{:>6}{:>6}{:>6}{:>6}",
        get("GROSS"),
        get("RETURN"),
        get("CANCEL"),
        get("NET")
    ));
    let mut out = vec![
        format!("🧾 <b>Real sale · {}</b>", day.format("%B %Y")),
        "<i>this month's orders and their returns + cancels so far (not final)</i>".to_string(),
        String::new(),
        format!("<pre>{}</pre>", esc(&lines.join("\n"))),
    ];
    if !partial.is_empty() {
        let parts: Vec<String> = partial
            .iter()
            .map(|(b, days)| {
                let ds: Vec<String> = days.iter().map(|d| d.format("%d %b").to_string()).collect();
                format!("{b} {}", ds.join(", "))
            })
            .collect();
        out.push(esc(&format!("* not known, left out: {}", parts.join("; "))));
    }
    if !notes.is_empty() {
        out.push(String::new());
        out.push("⚠️ <b>Notes</b>".into());
        out.extend(notes.iter().map(|x| format!("• {}", esc(x))));
    }
    out.join("\n")
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("portal-sale");
    let list = |key: &str| b.get(key).and_then(Value::as_array).cloned().unwrap_or_default();

    // 1. every count of a report
    let (mut py_counts, mut rs_counts) = (Grid::new(), Grid::new());
    for (i, e) in list("counts").iter().enumerate() {
        let kind = e.get("kind").and_then(Value::as_str).unwrap_or_default();
        let got = match kind {
            "myntra" => myntra(&rows(e.get("rows"))),
            "flipkart" => flipkart(&rows(e.get("rows"))),
            "ajio" => ajio(&rows(e.get("rows")), &rows(e.get("returns"))),
            other => anyhow::bail!("unknown count {other}"),
        };
        let tag = |g: Grid| -> Grid {
            g.into_iter()
                .map(|(k, v)| (format!("#{} {kind} | {k}", i + 1), v))
                .collect()
        };
        py_counts.extend(tag(counted_grid(e.get("counted"))));
        rs_counts.extend(tag(rust_grid(&got)));
    }
    r.grid("report counts", &py_counts, &rs_counts);

    // 2. what each source writes, and the days it leaves out
    let written = list("written");
    let mut cells: HashMap<(NaiveDate, String, String), i64> = HashMap::new();
    let (mut py_notes, mut rs_notes) = (Vec::new(), Vec::new());
    for (i, e) in list("sources").iter().enumerate() {
        let days: Vec<NaiveDate> = e
            .get("days")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(date)
            .collect();
        let mut notes = strings(e.get("notes_before"));
        write_source(&source(e), &days, &mut notes, &mut cells);
        rs_notes.push(json!(notes));
        py_notes.push(
            written
                .get(i)
                .and_then(|w| w.get("notes_after"))
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    r.value(
        "notes after each source",
        &Value::Array(py_notes),
        &Value::Array(rs_notes),
    );

    // 3. the month's cells: what Rust wrote is what the sheet holds; the Telegram report from the cells
    let month = b.get("month").context("no month recorded")?;
    let day = month.get("day").and_then(date).context("month without day")?;
    let empty = serde_json::Map::new();
    let sheet = month.get("cells").and_then(Value::as_object).unwrap_or(&empty);
    let (mut py_cells, mut rs_cells) = (Grid::new(), Grid::new());
    for ((d, block, m), n) in &cells {
        if d.format("%Y-%m").to_string() != day.format("%Y-%m").to_string() || *d > day {
            continue;
        }
        let key = format!("{} | {block} | {m}", d.format("%Y-%m-%d"));
        let held = sheet
            .get(&format!("{block} | {m}"))
            .and_then(Value::as_array)
            .and_then(|a| {
                a.iter()
                    .find(|x| x.get(0).and_then(date) == Some(*d))
                    .and_then(|x| x.get(1).cloned())
            });
        // a block the sheet has no column for keeps nothing: not compared
        if let Some(held) = held {
            py_cells.insert(key.clone(), BTreeMap::from([("value".to_string(), held)]));
            rs_cells.insert(key, BTreeMap::from([("value".to_string(), Value::from(*n))]));
        }
    }
    r.grid("month cells written", &py_cells, &rs_cells);
    let notes = strings(month.get("notes"));
    r.text(
        "Telegram report",
        month.get("text").and_then(Value::as_str).unwrap_or_default(),
        &report_text(day, sheet, &notes),
    );
    Ok(r)
}
