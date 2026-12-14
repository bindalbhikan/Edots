//! Stock-out alert (`python run.py stock`, 10:30 AM; workings/stock/pipeline.py): SKUs that sell and are out of stock
//! or about to be. Sold = units on the order lines of the last STOCK_SALE_DAYS order days, cancelled lines left out;
//! stock = the OMSGuru inventory exports summed. At risk = sold at least STOCK_MIN_SOLD and STOCK_DAYS of stock or
//! less at that pace. The shadow reruns sold, at risk and the Telegram report on what the Python run read.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::telegram::{MAX_LEN, esc};

use crate::shadow_kit::{Bundle, Report, num_i64, number, py_g, py_round};

/// OMSGuru's cancelled statuses (ultron.portals.omsguru_orders.CANCELLED).
pub static CANCELLED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(cancelled|cancelled before shipping|removed before shipping)\s*$").expect("cancelled pattern")
});
static SIZE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(XXS|XS|S|M|L|XL|XXL|XXXL|[2-6]XL|FS|F|\d{2,3})$").expect("size pattern"));
const SIZE_ORDER: [&str; 15] = [
    "XXS", "XS", "S", "M", "L", "XL", "XXL", "2XL", "XXXL", "3XL", "4XL", "5XL", "6XL", "FS", "F",
];

/// An order line as the stock alert reads it: its status and its (SKU, units).
#[derive(Debug, Clone)]
pub struct Line {
    pub status: String,
    pub skus: Vec<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Risk {
    pub sku: String,
    pub sold: i64,
    pub per_day: f64,
    pub stock: i64,
    pub days_left: f64,
}

/// A report block (workings/core/telegram.py): text, or a list shown inline when the report fits one message.
#[derive(Debug, Clone)]
pub enum Block {
    Text(String),
    Listing {
        title: String,
        lines: Vec<String>,
        rows: Vec<Map<String, Value>>,
        sheet: String,
    },
}

impl Block {
    pub fn to_json(&self) -> Value {
        match self {
            Block::Text(t) => json!(t),
            Block::Listing {
                title,
                lines,
                rows,
                sheet,
            } => json!({"title": title, "lines": lines, "rows": rows, "sheet": sheet}),
        }
    }
}

/// `telegram.render`: the lists inline, or their titles with a pointer to the Excel.
pub fn render(report: &[Block], inline: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    for b in report {
        match b {
            Block::Text(t) => out.push(t.clone()),
            Block::Listing {
                title,
                lines,
                rows,
                sheet,
            } => {
                out.push(title.clone());
                if inline || rows.is_empty() {
                    out.extend(lines.iter().cloned());
                } else {
                    out.push(format!(
                        "📎 all {} in the Excel below (sheet {})",
                        rows.len(),
                        esc(sheet)
                    ));
                }
            }
        }
    }
    out.join("\n")
}

/// `telegram.fits`: the whole report in one message.
pub fn fits(report: &[Block]) -> bool {
    render(report, true).chars().count() <= MAX_LEN
}

/// Order key of a size: the named sizes in their order, then numbers, then anything else.
pub(crate) fn size_key(size: &str) -> (u8, i64, String) {
    if let Some(i) = SIZE_ORDER.iter().position(|s| *s == size) {
        (0, i as i64, String::new())
    } else if !size.is_empty() && size.chars().all(|c| c.is_ascii_digit()) {
        (1, size.parse().unwrap_or(0), String::new())
    } else {
        (2, 0, size.to_string())
    }
}

/// ("COORD-AE-1-N10", "L") from COORD-AE-1-N10-L; a SKU without a size suffix is its own style.
pub fn style_size(sku: &str) -> (String, String) {
    match sku.rsplit_once('-') {
        Some((head, tail)) if !head.is_empty() && SIZE.is_match(tail) => (head.to_string(), tail.to_uppercase()),
        _ => (sku.to_string(), String::new()),
    }
}

/// SKU -> units on the order lines that are not cancelled, in the order first seen.
pub fn sold_of(lines: &[Line]) -> Vec<(String, i64)> {
    let mut order: Vec<String> = Vec::new();
    let mut sold: HashMap<String, i64> = HashMap::new();
    for line in lines {
        if CANCELLED.is_match(&line.status) {
            continue;
        }
        for (sku, qty) in &line.skus {
            if !sold.contains_key(sku) {
                order.push(sku.clone());
            }
            *sold.entry(sku.clone()).or_insert(0) += qty;
        }
    }
    order.into_iter().map(|s| (s.clone(), sold[&s])).collect()
}

/// SKUs known to the inventory that sold `min_sold`+ and have `cover_days` of stock or less, fastest first.
pub fn at_risk(
    sold: &[(String, i64)],
    stock: &HashMap<String, i64>,
    days: i64,
    min_sold: i64,
    cover_days: f64,
) -> Vec<Risk> {
    let mut out = Vec::new();
    for (sku, n) in sold {
        let Some(have) = stock.get(sku) else { continue };
        if *n < min_sold {
            continue;
        }
        let per_day = *n as f64 / days as f64;
        let left = *have as f64 / per_day;
        if left <= cover_days {
            out.push(Risk {
                sku: sku.clone(),
                sold: *n,
                per_day,
                stock: (*have).max(0),
                days_left: left.max(0.0),
            });
        }
    }
    out.sort_by(|a, b| b.per_day.total_cmp(&a.per_day).then_with(|| a.sku.cmp(&b.sku)));
    out
}

/// The Telegram report (workings/stock/pipeline.py `message`).
pub fn message(risk: &[Risk], days: i64, cover_days: f64, today: NaiveDate) -> Vec<Block> {
    let mut styles: Vec<(String, Vec<&Risk>)> = Vec::new();
    for r in risk {
        let style = style_size(&r.sku).0;
        match styles.iter_mut().find(|(s, _)| *s == style) {
            Some((_, items)) => items.push(r),
            None => styles.push((style, vec![r])),
        }
    }
    let total = |items: &[&Risk]| items.iter().map(|r| r.per_day).sum::<f64>();
    styles.sort_by(|a, b| total(&b.1).total_cmp(&total(&a.1)));
    let oos = risk.iter().filter(|r| r.stock == 0).count();
    let lost: f64 = risk.iter().filter(|r| r.stock == 0).map(|r| r.per_day).sum();
    let mut out = vec![
        Block::Text(format!("📦 <b>Stock-out alert · {}</b>", today.format("%d %b"))),
        Block::Text(format!(
            "<i>SKUs selling in the last {days} days with {} days of stock or less</i>",
            py_g(cover_days)
        )),
        Block::Text(format!(
            "Out of stock: <b>{oos}</b> SKUs (about {lost:.0} units a day not sold) · running out: <b>{}</b>",
            risk.len() - oos
        )),
    ];
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    for (style, mut items) in styles {
        items.sort_by_key(|r| size_key(&style_size(&r.sku).1));
        let sizes: Vec<String> = items
            .iter()
            .map(|r| {
                let size = style_size(&r.sku).1;
                let name = if size.is_empty() { r.sku.clone() } else { size };
                let tail = if r.stock != 0 {
                    format!(" ({:.1}d)", r.days_left)
                } else {
                    " (OUT)".into()
                };
                format!("{name} {}{tail}", r.stock)
            })
            .collect();
        lines.push(format!(
            "• <b>{}</b> · sells {:.1}/day · {}",
            esc(&style),
            total(&items),
            esc(&sizes.join(", "))
        ));
        for r in items {
            let mut row = Map::new();
            row.insert("Style".into(), json!(style));
            row.insert("SKU".into(), json!(r.sku));
            row.insert("Size".into(), json!(style_size(&r.sku).1));
            row.insert("Stock".into(), json!(r.stock));
            row.insert(format!("Sold {days}d"), json!(r.sold));
            row.insert("Per day".into(), json!(py_round(r.per_day, 2)));
            row.insert(
                "Days left".into(),
                if r.stock != 0 {
                    json!(py_round(r.days_left, 1))
                } else {
                    json!("OUT")
                },
            );
            rows.push(row);
        }
    }
    out.push(Block::Listing {
        title: String::new(),
        lines,
        rows,
        sheet: "Stock-out".into(),
    });
    out.push(Block::Text(String::new()));
    out.push(Block::Text(
        "<i>size stock (days left at the current pace); OUT = 0 in stock. Sold = every channel, cancelled orders \
         left out.</i>"
            .into(),
    ));
    out
}

fn risk_json(r: &Risk) -> Value {
    json!({"sku": r.sku, "sold": r.sold, "per_day": r.per_day, "stock": r.stock, "days_left": number(r.days_left)})
}

pub(crate) fn lines_of(v: &Value) -> Result<Vec<Line>> {
    v.as_array()
        .context("lines is not a list")?
        .iter()
        .map(|x| {
            let skus = x["skus"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), num_i64(p.get(1)?)?)))
                        .collect()
                })
                .unwrap_or_default();
            Ok(Line {
                status: x["status"].as_str().unwrap_or("").to_string(),
                skus,
            })
        })
        .collect()
}

pub(crate) fn counts(v: &Value) -> Result<HashMap<String, i64>> {
    v.as_object()
        .context("not a SKU table")?
        .iter()
        .map(|(k, n)| Ok((k.clone(), num_i64(n).context("units not a number")?)))
        .collect()
}

/// The shadow: sold, at risk and the report on the Python run's inputs.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("stock");
    let settings = b.get("settings")?;
    let days = num_i64(&settings["days"]).context("days")?;
    let min_sold = num_i64(&settings["min_sold"]).context("min_sold")?;
    let cover = settings["cover"].as_f64().context("cover")?;
    let today = b.date("today")?;
    let stock = counts(b.get("stock")?)?;
    let lines = lines_of(b.get("lines")?)?;

    let sold = sold_of(&lines);
    let sold_json: BTreeMap<&str, i64> = sold.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    r.same_value("sold", b.get("sold")?, &json!(sold_json));
    let risk = at_risk(&sold, &stock, days, min_sold, cover);
    r.same_value(
        "at risk",
        b.get("risk")?,
        &Value::Array(risk.iter().map(risk_json).collect()),
    );
    let report = if risk.is_empty() {
        Vec::new()
    } else {
        message(&risk, days, cover, today)
    };
    r.same_value(
        "report blocks",
        b.get("report")?,
        &Value::Array(report.iter().map(Block::to_json).collect()),
    );
    let text = if report.is_empty() {
        String::new()
    } else {
        render(&report, fits(&report))
    };
    r.same_text("telegram text", &b.text("text")?, &text);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_and_size() {
        assert_eq!(style_size("COORD-AE-1-N10-L"), ("COORD-AE-1-N10".into(), "L".into()));
        assert_eq!(style_size("DRESS-34"), ("DRESS".into(), "34".into()));
        assert_eq!(style_size("KURTI-RED"), ("KURTI-RED".into(), String::new()));
        assert!(size_key("S") < size_key("XL"));
        assert!(size_key("XL") < size_key("34"));
    }
}
