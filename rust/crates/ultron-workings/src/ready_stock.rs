//! Ready stock order tracking (`python run.py ready-stock-orders`, 10:01 AM; workings/ready_stock_orders/pipeline.py):
//! every OMSGuru order of a ready stock SKU in ORDER SHEET.xlsx, with its status. The shadow reruns the rules on what
//! the Python run read (the master's SKUs, the sheet as it was, OMSGuru's order lines): which lines are ready stock,
//! the merge into the month sheets, the new orders by SKU and the Telegram message. It never writes to Drive.

use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, parse_date, parse_time, py_str};

pub const FOLDER: &str = "READY STOCK ORDER TRACKING";
pub const ORDERS: &str = "ORDER SHEET.xlsx";
pub const MASTER: &str = "READY STOCK MASTER SHEET.xlsx";
/// More new-order SKUs than this go to Telegram as a sheet.
pub const SHOW_SKUS: usize = 10;

/// A sheet row: DATE, PACKLOG DATE, PORTAL, ORDER ID, SKU, QTY, STATUS (and REMARK in the sheet).
pub type Row = Vec<Value>;
/// (ORDER ID, SKU) -> row, in the order first seen.
pub type Found = Vec<((String, String), Row)>;

/// Python's `norm`: str() of the value (None as ""), trimmed, upper case.
pub fn norm(v: &Value) -> String {
    if v.is_null() { String::new() } else { py_str(v) }
        .trim()
        .to_uppercase()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A recorded datetime ("YYYY-MM-DD HH:MM:SS.ffffff"): what Python held as a datetime.
fn is_time(v: &Value) -> bool {
    let Some(s) = v.as_str() else { return false };
    s.len() == 26 && s.as_bytes()[10] == b' ' && s.as_bytes()[19] == b'.' && parse_time(s).is_some()
}

/// The master lists styles, an order the size too: the style or one of its sizes.
pub fn is_ready(sku: &str, skus: &[String]) -> bool {
    let style = sku.rsplit_once('-').map_or(sku, |(a, _)| a);
    skus.iter().any(|s| s == sku || s == style)
}

/// `ready_lines`: the order lines of a ready stock style, one row per order and SKU (pieces added, statuses named).
pub fn ready_lines(lines: &[Value], skus: &[String], portals: &serde_json::Map<String, Value>) -> Found {
    let mut out: Found = Vec::new();
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    for r in lines {
        let order = &r["order"];
        let status = r["status"].as_str().unwrap_or("").to_string();
        let packed = if truthy(&r["packed"]) {
            r["packed"].clone()
        } else {
            json!("")
        };
        for pair in r["skus"].as_array().into_iter().flatten() {
            let sku = pair[0].as_str().unwrap_or("").to_string();
            let qty = pair[1].as_i64().unwrap_or(0);
            if !truthy(order) || !is_ready(&sku, skus) {
                continue;
            }
            let key = (norm(order), sku.clone());
            match at.get(&key) {
                None => {
                    let channel = r["channel"].as_str().unwrap_or("");
                    let portal = portals.get(channel).cloned().unwrap_or_else(|| json!(channel));
                    at.insert(key.clone(), out.len());
                    out.push((
                        key,
                        vec![
                            r["ordered"].clone(),
                            packed.clone(),
                            portal,
                            order.clone(),
                            json!(sku),
                            json!(qty),
                            json!(status),
                        ],
                    ));
                }
                Some(&i) => {
                    let row = &mut out[i].1;
                    row[5] = json!(row[5].as_i64().unwrap_or(0) + qty);
                    if !truthy(&row[1]) {
                        row[1] = packed.clone();
                    }
                    let now = row[6].as_str().unwrap_or("").to_string();
                    if !status.is_empty() && !now.split(" / ").any(|s| s == status) {
                        row[6] = json!(if now.is_empty() {
                            status.clone()
                        } else {
                            format!("{now} / {status}")
                        });
                    }
                }
            }
        }
    }
    out
}

/// The month sheet of an order time: DEC-26.
pub fn month_sheet(when: &Value) -> Result<String> {
    let t = when
        .as_str()
        .and_then(parse_time)
        .with_context(|| format!("an order time Python could not have put in a month sheet: {when}"))?;
    Ok(t.format("%b-%y").to_string().to_uppercase())
}

/// What `merge` gives: (sheet names, sheet -> rows, the new rows, statuses changed, rows removed).
pub struct Merged {
    pub names: Vec<String>,
    pub sheets: Vec<(String, Vec<Row>)>,
    pub added: Vec<Row>,
    pub changed: i64,
    pub removed: i64,
}

/// `merge`: the orders found into the sheets. A row already there gets the new DATE, PACKLOG DATE, QTY and STATUS
/// (REMARK stays); a new one goes to its month's sheet; an order and SKU twice keeps its first row; a row whose SKU
/// the master no longer lists is removed (the master is the only list, owner 20 Dec 2026); each sheet is sorted by
/// DATE (a cell that is not a time last), then ORDER ID.
pub fn merge(
    mut names: Vec<String>,
    mut sheets: Vec<(String, Vec<Row>)>,
    found: &Found,
    skus: &[String],
) -> Result<Merged> {
    let mut where_: HashMap<(String, String), (usize, usize)> = HashMap::new();
    let mut removed = 0i64;
    for name in &names {
        let Some(s) = sheets.iter().position(|(n, _)| n == name) else {
            continue;
        };
        let rows = std::mem::take(&mut sheets[s].1);
        let mut keep = Vec::new();
        for row in rows {
            let key = (norm(&row[3]), norm(&row[4]));
            if !is_ready(&key.1, skus) {
                removed += 1;
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = where_.entry(key) {
                e.insert((s, keep.len()));
                keep.push(row);
            }
        }
        sheets[s].1 = keep;
    }
    let (mut added, mut changed) = (Vec::new(), 0);
    for (key, new) in found {
        if let Some(&(s, i)) = where_.get(key) {
            let row = &mut sheets[s].1[i];
            let was = if truthy(&row[6]) {
                py_str(&row[6])
            } else {
                String::new()
            };
            changed += i64::from(was != new[6].as_str().unwrap_or(""));
            row[0] = new[0].clone();
            row[5] = new[5].clone();
            row[6] = new[6].clone();
            row[1] = new[1].clone();
            continue;
        }
        let name = month_sheet(&new[0])?;
        let s = match sheets.iter().position(|(n, _)| *n == name) {
            Some(s) => s,
            None => {
                sheets.push((name.clone(), Vec::new()));
                names.push(name);
                sheets.len() - 1
            }
        };
        let mut row = new.clone();
        row.push(json!(""));
        sheets[s].1.push(row);
        added.push(new.clone());
    }
    for (_, rows) in &mut sheets {
        rows.sort_by(|a, b| {
            let when = |r: &Row| {
                if is_time(&r[0]) {
                    (0, r[0].as_str().unwrap_or("").to_string())
                } else {
                    (1, String::new())
                }
            };
            when(a).cmp(&when(b)).then_with(|| py_str(&a[3]).cmp(&py_str(&b[3])))
        });
    }
    Ok(Merged {
        names,
        sheets,
        added,
        changed,
        removed,
    })
}

/// `new_units`: SKU -> pieces of the new orders, most first.
pub fn new_units(added: &[Row]) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    for row in added {
        let sku = row[4].as_str().unwrap_or("").to_string();
        let n = if truthy(&row[5]) {
            row[5].as_i64().unwrap_or(0)
        } else {
            0
        };
        match out.iter_mut().find(|(s, _)| *s == sku) {
            Some((_, m)) => *m += n,
            None => out.push((sku, n)),
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// The Telegram message.
pub fn message(today: NaiveDate, first: NaiveDate, found: usize, m: &Merged, units: &[(String, i64)]) -> String {
    let total: usize = m.sheets.iter().map(|(_, r)| r.len()).sum();
    let mut text = format!(
        "📦 <b>Ready stock orders · {}</b>\n\nOrders read: {} - {} ({found} order lines of ready stock)\n\
         ➕ New: <b>{}</b> orders, {} pieces, {} SKUs\n🔄 Status changed: <b>{}</b>\n📋 In the sheet: {total}",
        today.format("%d %b %Y"),
        first.format("%d %b"),
        today.format("%d %b"),
        m.added.len(),
        units.iter().map(|(_, n)| n).sum::<i64>(),
        units.len(),
        m.changed,
    );
    if m.removed > 0 {
        text += &format!("\n🗑 Removed: <b>{}</b> rows of SKUs no longer in {MASTER}", m.removed);
    }
    if !units.is_empty() && units.len() <= SHOW_SKUS {
        text += "\n\n<b>New orders by SKU</b>\n";
        text += &units
            .iter()
            .map(|(k, v)| format!("• {}: {v}", esc(k)))
            .collect::<Vec<_>>()
            .join("\n");
    } else if !units.is_empty() {
        text += &format!("\n\n{} SKUs: see the sheet below", units.len());
    }
    text += &format!("\n\n📁 Drive: AGENT WORK / {FOLDER} / {ORDERS}");
    text
}

fn sheets_of(v: &Value) -> Vec<(String, Vec<Row>)> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let rows = p[1]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| r.as_array().cloned().unwrap_or_default())
                .collect();
            (p[0].as_str().unwrap_or("").to_string(), rows)
        })
        .collect()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|s| s.as_str().unwrap_or("").to_string())
        .collect()
}

fn sheets_json(sheets: &[(String, Vec<Row>)]) -> Value {
    Value::Array(sheets.iter().map(|(n, r)| json!([n, r])).collect())
}

/// The shadow compare of one run's bundle.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("ready-stock-orders");
    let skus = strings(b.value("skus"));
    let empty = serde_json::Map::new();
    let portals = b.value("portals").as_object().unwrap_or(&empty);
    let lines = b.value("lines").as_array().cloned().unwrap_or_default();
    let found = ready_lines(&lines, &skus, portals);
    let found_json = Value::Array(found.iter().map(|((o, s), row)| json!([[o, s], row])).collect());
    r.same_value("ready stock order lines", b.value("found"), &found_json);

    let inp = b.get("in")?;
    let merged = match merge(strings(&inp["names"]), sheets_of(&inp["sheets"]), &found, &skus) {
        Ok(m) => m,
        Err(e) => {
            r.failed("order sheet", &e);
            return Ok(r);
        }
    };
    let out = b.get("out")?;
    r.same_value("sheet names", &out["names"], &json!(merged.names));
    r.same_value("order sheet", &out["sheets"], &sheets_json(&merged.sheets));
    r.same_value("new orders", &out["added"], &json!(merged.added));
    r.same_value("statuses changed", &out["changed"], &json!(merged.changed));
    if !out["removed"].is_null() {
        r.same_value("rows removed", &out["removed"], &json!(merged.removed));
    }
    let units = new_units(&merged.added);
    let units_json = Value::Array(units.iter().map(|(k, v)| json!([k, v])).collect());
    r.same_value("new orders by SKU", &out["units"], &units_json);
    let today = b.date("today")?;
    let first = parse_date(b.value("first").as_str().unwrap_or("")).context("first day")?;
    r.same_text(
        "telegram text",
        out["text"].as_str().unwrap_or(""),
        &message(today, first, found.len(), &merged, &units),
    );
    Ok(r)
}
