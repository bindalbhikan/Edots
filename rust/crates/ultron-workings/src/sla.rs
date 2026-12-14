//! SLA warning (workings/sla/pipeline.py) as a shadow: the Myntra Seller API lines merged over OMSGuru's, the
//! open lines due today or overdue, the warning's blocks and its Telegram text. Sends nothing.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result};
use chrono::{NaiveDateTime, NaiveTime};
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text, parse_time, time_text};
use crate::stock_out::{Block, fits, render};

/// OMSGuru statuses that are not ready to ship yet (portals/omsguru_orders.py OPEN).
const OPEN: [&str; 4] = ["new", "pending", "processing", "packed"];

/// An order line as the warning reads it (the fields the recorder keeps, LINE_FIELDS).
#[derive(Debug, Clone)]
pub struct Line {
    pub channel: String,
    pub order: Value,
    pub awb: Value,
    pub status: String,
    pub sla: Option<NaiveDateTime>,
    pub qty: Value,
    pub skus: Value,
}

impl Line {
    fn of(v: &Value) -> Result<Self> {
        Ok(Line {
            channel: as_text(&v["channel"]),
            order: v["order"].clone(),
            awb: v["awb"].clone(),
            status: as_text(&v["status"]),
            sla: match &v["sla"] {
                Value::Null => None,
                t => Some(parse_time(t.as_str().context("sla")?).context("sla time")?),
            },
            qty: v["qty"].clone(),
            skus: v["skus"].clone(),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({"channel": self.channel, "order": self.order, "awb": self.awb, "status": self.status,
               "sla": self.sla.as_ref().map(time_text), "qty": self.qty, "skus": self.skus})
    }
}

fn lines_of(v: &Value) -> Result<Vec<Line>> {
    v.as_array().context("a list of lines")?.iter().map(Line::of).collect()
}

/// Python truthiness of a recorded value.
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

/// `int(quantity or 1)`.
fn quantity(v: &Value) -> Result<i64> {
    if !truthy(v) {
        return Ok(1);
    }
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|x| x.trunc() as i64))
            .context("quantity"),
        Value::String(s) => s.trim().parse().context("quantity"),
        Value::Bool(b) => Ok(i64::from(*b)),
        _ => anyhow::bail!("quantity {v}"),
    }
}

/// `myntra_from_api`: for each account the Seller API answered, its channel's OMSGuru lines are replaced by the
/// API's WP lines (pack-by time as the SLA); an account whose call failed keeps OMSGuru's lines.
pub fn merge(oms: &[Line], api: &[Value]) -> Result<Vec<Line>> {
    let mut out = oms.to_vec();
    for a in api {
        let Some(rows) = a.get("rows") else { continue };
        let cid = as_text(&a["channel"]);
        out.retain(|r| r.channel != cid);
        for x in rows.as_array().context("api rows")? {
            if x["status_code"].as_str() != Some("WP") {
                continue;
            }
            out.push(Line {
                channel: cid.clone(),
                order: x["sellerOrderId"].clone(),
                awb: json!(""),
                status: "New".into(),
                sla: match &x["packByTime"] {
                    Value::Null => None,
                    t => Some(parse_time(t.as_str().context("packByTime")?).context("packByTime time")?),
                },
                qty: json!(quantity(&x["quantity"])?),
                skus: if truthy(&x["sku"]) { x["sku"].clone() } else { json!("") },
            });
        }
    }
    Ok(out)
}

/// `at_risk`: open lines whose SLA is today or earlier, overdue first, then by SLA, then channel.
pub fn at_risk(lines: &[Line], now: NaiveDateTime) -> Vec<Line> {
    let end = now
        .date()
        .and_time(NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999).unwrap_or_default());
    let mut out: Vec<Line> = lines
        .iter()
        .filter(|r| OPEN.contains(&r.status.trim().to_lowercase().as_str()) && r.sla.is_some_and(|s| s <= end))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let (sa, sb) = (a.sla.unwrap_or_default(), b.sla.unwrap_or_default());
        (sa >= now, sa, &a.channel).cmp(&(sb >= now, sb, &b.channel))
    });
    out
}

/// `message`: counts per channel (overdue / later today), then the orders channel by channel.
pub fn message(risk: &[Line], chans: &HashMap<String, String>, now: NaiveDateTime, notes: &[String]) -> Vec<Block> {
    let chan = |r: &Line| chans.get(&r.channel).cloned().unwrap_or_else(|| r.channel.clone());
    let over = |r: &Line| r.sla.is_some_and(|s| s < now);
    let mut per: HashMap<(String, bool), i64> = HashMap::new();
    for r in risk {
        *per.entry((chan(r), over(r))).or_default() += 1;
    }
    let count = |c: &str, o: bool| per.get(&(c.to_string(), o)).copied().unwrap_or(0);
    let mut names: Vec<String> = per
        .keys()
        .map(|(c, _)| c.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    names.sort_by_key(|c| -(count(c, true) + count(c, false)));
    let n_over = risk.iter().filter(|r| over(r)).count();
    let mut table = vec![format!("{:<12}{:>6}{:>7}", "Channel", "Over", "Today")];
    for c in &names {
        let short: String = c.chars().take(12).collect();
        table.push(format!("{short:<12}{:>6}{:>7}", count(c, true), count(c, false)));
    }
    table.push(format!("{:<12}{n_over:>6}{:>7}", "Total", risk.len() - n_over));
    let (mut listed, mut rows) = (Vec::new(), Vec::new());
    for c in &names {
        listed.push(String::new());
        listed.push(format!("<b>{}</b>", esc(c)));
        for r in risk.iter().filter(|r| &chan(r) == c) {
            let sla = r.sla.unwrap_or_default();
            let when = if over(r) {
                "<b>OVER</b>".to_string()
            } else {
                format!("due {}", sla.format("%I:%M %p"))
            };
            listed.push(format!("• {} · {} · {when}", esc(&as_text(&r.order)), esc(&r.status)));
            let mut row = Map::new();
            row.insert("Channel".into(), json!(c));
            row.insert("Order".into(), r.order.clone());
            row.insert("AWB".into(), if truthy(&r.awb) { r.awb.clone() } else { json!("") });
            row.insert("Status".into(), json!(r.status));
            row.insert("SLA".into(), json!(time_text(&sla)));
            row.insert("Over".into(), json!(if over(r) { "OVER" } else { "today" }));
            rows.push(row);
        }
    }
    let mut out = vec![
        Block::Text(format!("⏰ <b>SLA warning · {}</b>", now.format("%d %b, %I:%M %p"))),
        Block::Text(format!(
            "<i>{} order{} due today or overdue, not ready to ship yet</i>",
            risk.len(),
            if risk.len() != 1 { "s" } else { "" }
        )),
        Block::Text(format!("<pre>{}</pre>", esc(&table.join("\n")))),
        Block::Listing {
            title: String::new(),
            lines: listed,
            rows,
            sheet: "SLA orders".into(),
        },
        Block::Text(String::new()),
    ];
    out.extend(notes.iter().map(|n| Block::Text(format!("<i>{}</i>", esc(n)))));
    out.push(Block::Text(
        "<i>Over = SLA already passed; Today = due later today. Pack them and mark them ready to ship first.</i>"
            .into(),
    ));
    out
}

fn as_json(lines: &[Line]) -> Value {
    Value::Array(lines.iter().map(Line::to_json).collect())
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("sla");
    let now = b.time("now")?;
    let oms = lines_of(b.get("oms")?)?;
    let api = b.value("api").as_array().cloned().unwrap_or_default();
    let lines = merge(&oms, &api)?;
    r.same_value("lines after the Seller API", b.get("lines")?, &as_json(&lines));
    let risk = at_risk(&lines, now);
    r.same_value("due today or overdue", b.get("risk")?, &as_json(&risk));
    let chans: HashMap<String, String> = b
        .get("chans")?
        .as_object()
        .context("chans")?
        .iter()
        .map(|(k, v)| (k.clone(), as_text(v)))
        .collect();
    let notes: Vec<String> = b
        .get("notes")?
        .as_array()
        .context("notes")?
        .iter()
        .map(as_text)
        .collect();
    let report = if risk.is_empty() {
        Vec::new()
    } else {
        message(&risk, &chans, now, &notes)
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

    fn line(ch: &str, status: &str, sla: Option<&str>) -> Line {
        Line {
            channel: ch.into(),
            order: json!("O1"),
            awb: json!(""),
            status: status.into(),
            sla: sla.and_then(parse_time),
            qty: json!(1),
            skus: json!(""),
        }
    }

    #[test]
    fn open_lines_due_by_today_overdue_first() {
        let now = parse_time("2026-12-15 12:00:00").expect("now");
        let lines = vec![
            line("B", "New", Some("2026-12-15 18:00:00")),
            line("A", " packed ", Some("2026-12-14 09:00:00")),
            line("A", "Shipped", Some("2026-12-14 09:00:00")),
            line("A", "New", Some("2026-12-16 09:00:00")),
            line("A", "New", None),
            line("C", "Pending", Some("2026-12-15 23:59:59")),
        ];
        let got: Vec<String> = at_risk(&lines, now).iter().map(|r| r.channel.clone()).collect();
        assert_eq!(got, ["A", "B", "C"]);
    }

    #[test]
    fn quantity_as_python_int() {
        assert_eq!(quantity(&Value::Null).expect("q"), 1);
        assert_eq!(quantity(&json!(0)).expect("q"), 1);
        assert_eq!(quantity(&json!("3")).expect("q"), 3);
        assert_eq!(quantity(&json!(2)).expect("q"), 2);
    }
}
