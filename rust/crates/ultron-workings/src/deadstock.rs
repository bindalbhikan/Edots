//! Dead and slow stock (`python run.py deadstock`, monthly; workings/deadstock/pipeline.py): units in the warehouse
//! that do not sell. Dead = DEAD_MIN_STOCK+ in stock and nothing sold in DEAD_SALE_DAYS; slow = the stock lasts
//! DEAD_SLOW_DAYS+ at the current pace. The shadow reruns sold, the two lists and the report on what the Python run
//! read; the model's note under the report is left out (it is the model's, not a rule's).

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, num_i64, py_round};
use crate::stock_out::{Block, counts, fits, lines_of, render, size_key, sold_of, style_size};

/// One SKU of the dead or slow list.
#[derive(Debug, Clone)]
pub struct Item {
    pub sku: String,
    pub stock: i64,
    pub sold: i64,
    pub days_left: Option<f64>,
}

impl Item {
    fn to_json(&self) -> Value {
        json!({"sku": self.sku, "stock": self.stock, "sold": self.sold, "days_left": self.days_left})
    }
}

/// `classify`: (dead, slow), most stock first.
pub fn classify(
    stock: &[(String, i64)],
    sold: &[(String, i64)],
    days: i64,
    min_stock: i64,
    slow_days: f64,
) -> (Vec<Item>, Vec<Item>) {
    let sold: std::collections::HashMap<&str, i64> = sold.iter().map(|(s, n)| (s.as_str(), *n)).collect();
    let (mut dead, mut slow) = (Vec::new(), Vec::new());
    for (sku, qty) in stock {
        if *qty < min_stock {
            continue;
        }
        let n = sold.get(sku.as_str()).copied().unwrap_or(0);
        if n == 0 {
            dead.push(Item {
                sku: sku.clone(),
                stock: *qty,
                sold: 0,
                days_left: None,
            });
        } else {
            let left = *qty as f64 / (n as f64 / days as f64);
            if left >= slow_days {
                slow.push(Item {
                    sku: sku.clone(),
                    stock: *qty,
                    sold: n,
                    days_left: Some(left),
                });
            }
        }
    }
    let key = |a: &Item, b: &Item| (-a.stock, &a.sku).cmp(&(-b.stock, &b.sku));
    dead.sort_by(key);
    slow.sort_by(key);
    (dead, slow)
}

/// `by_style`: (style, units, items) by units, most first (ties keep the order first seen).
fn by_style(items: &[Item]) -> Vec<(String, i64, Vec<Item>)> {
    let mut styles: Vec<(String, Vec<Item>)> = Vec::new();
    for r in items {
        let style = style_size(&r.sku).0;
        match styles.iter_mut().find(|(s, _)| *s == style) {
            Some((_, v)) => v.push(r.clone()),
            None => styles.push((style, vec![r.clone()])),
        }
    }
    let mut out: Vec<(String, i64, Vec<Item>)> = styles
        .into_iter()
        .map(|(s, v)| (s, v.iter().map(|r| r.stock).sum(), v))
        .collect();
    out.sort_by_key(|t| -t.1);
    out
}

/// `section`: one list of the report.
fn section(title: &str, items: &[Item], slow: bool) -> Block {
    let styles = by_style(items);
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    for (style, units, mut rs) in styles.iter().cloned() {
        rs.sort_by_key(|r| size_key(&style_size(&r.sku).1));
        let sizes: Vec<String> = rs
            .iter()
            .map(|r| {
                let size = style_size(&r.sku).1;
                format!("{} {}", if size.is_empty() { r.sku.clone() } else { size }, r.stock)
            })
            .collect();
        let extra = if slow {
            format!(" · sold {}", rs.iter().map(|r| r.sold).sum::<i64>())
        } else {
            String::new()
        };
        lines.push(format!(
            "• <b>{}</b> {units} units{extra} · {}",
            esc(&style),
            esc(&sizes.join(", "))
        ));
        for r in &rs {
            let mut row = Map::new();
            row.insert("Style".into(), json!(style));
            row.insert("SKU".into(), json!(r.sku));
            row.insert("Size".into(), json!(style_size(&r.sku).1));
            row.insert("Stock".into(), json!(r.stock));
            row.insert("Sold".into(), json!(r.sold));
            if slow {
                row.insert(
                    "Days of stock".into(),
                    json!(py_round(r.days_left.unwrap_or(0.0), 0) as i64),
                );
            }
            rows.push(row);
        }
    }
    Block::Listing {
        title: format!(
            "<b>{title}: {} units in {} SKUs, {} styles</b>",
            items.iter().map(|r| r.stock).sum::<i64>(),
            items.len(),
            styles.len()
        ),
        lines,
        rows,
        sheet: if slow { "Slow" } else { "Dead" }.into(),
    }
}

/// The report before the model's note.
pub fn report(dead: &[Item], slow: &[Item], days: i64, slow_days: f64, today: NaiveDate) -> Vec<Block> {
    let mut out = vec![
        Block::Text(format!("🧊 <b>Dead and slow stock · {}</b>", today.format("%B %Y"))),
        Block::Text(format!(
            "<i>in stock against units sold in the last {days} days, every channel</i>"
        )),
        Block::Text(String::new()),
    ];
    out.push(if dead.is_empty() {
        Block::Text("No dead stock.".into())
    } else {
        section(&format!("Dead (nothing sold in {days} days)"), dead, false)
    });
    out.push(Block::Text(String::new()));
    out.push(if slow.is_empty() {
        Block::Text("No slow stock.".into())
    } else {
        section(&format!("Slow ({slow_days:.0}+ days of stock)"), slow, true)
    });
    out
}

/// The shadow: sold, the dead and slow lists and the report on the Python run's inputs.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("deadstock");
    let settings = b.get("settings")?;
    let days = num_i64(&settings["days"]).context("days")?;
    let min_stock = num_i64(&settings["min_stock"]).context("min_stock")?;
    let slow_days = settings["slow_days"].as_f64().context("slow_days")?;
    let today = b.date("today")?;
    let mut stock: Vec<(String, i64)> = counts(b.get("stock")?)?.into_iter().collect();
    stock.sort();
    let lines = lines_of(b.get("lines")?)?;
    let sold = sold_of(&lines);
    let sold_json: Map<String, Value> = sold.iter().map(|(k, n)| (k.clone(), json!(n))).collect();
    r.same_value("sold", b.get("sold")?, &Value::Object(sold_json));
    let (dead, slow) = classify(&stock, &sold, days, min_stock, slow_days);
    let list = |v: &[Item]| Value::Array(v.iter().map(Item::to_json).collect());
    r.same_value("dead", b.get("dead")?, &list(&dead));
    r.same_value("slow", b.get("slow")?, &list(&slow));
    let out = report(&dead, &slow, days, slow_days, today);
    r.same_value(
        "report blocks",
        b.get("report")?,
        &Value::Array(out.iter().map(Block::to_json).collect()),
    );
    r.same_text("telegram text", &b.text("text")?, &render(&out, fits(&out)));
    Ok(r)
}
