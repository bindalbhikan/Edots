//! Monthly MIS (the 2nd; workings/mis/pipeline.py) as a shadow: last month against the month before per channel
//! (units, order value, cancelled share, the sale after cancels) and, where MIS_RATES gives a channel's commission %
//! and shipping per unit, commission, shipping and the net; the message, the model's input and the Telegram text (the
//! model's plan taken as Python wrote it). The OMSGuru lines are what the Python run read. Sends nothing.

use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::{Datelike, Duration, NaiveDate};
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::evening::{change, head, py_round0};
use crate::shadow_kit::{Bundle, Report, as_text, num_i64, parse_date, py_float_of};
use crate::stock_out::CANCELLED;
use crate::ticket_followup::truthy;
use crate::weekly::{plain, rupees};

/// (last month's days, the month before's days).
pub fn months(today: NaiveDate) -> (Vec<NaiveDate>, Vec<NaiveDate>) {
    let first = |d: NaiveDate| d - Duration::days(i64::from(d.day()) - 1);
    let end = first(today) - Duration::days(1);
    let start = first(end);
    let prev_end = start - Duration::days(1);
    let prev_start = first(prev_end);
    let span = |a: NaiveDate, b: NaiveDate| (0..=(b - a).num_days()).map(|i| a + Duration::days(i)).collect();
    (span(start, end), span(prev_start, prev_end))
}

/// An order line as the MIS reads it.
#[derive(Debug, Clone)]
pub struct Line {
    pub day: NaiveDate,
    pub channel: String,
    pub qty: i64,
    pub value: f64,
    pub status: String,
}

fn lines_of(v: &Value) -> Result<Vec<Line>> {
    v.as_array()
        .context("a list of lines")?
        .iter()
        .map(|v| {
            Ok(Line {
                day: parse_date(&as_text(&v["day"])).context("day")?,
                channel: as_text(&v["channel"]),
                qty: num_i64(&v["qty"]).context("qty")?,
                value: if truthy(&v["value"]) {
                    v["value"].as_f64().context("value")?
                } else {
                    0.0
                },
                status: as_text(&v["status"]),
            })
        })
        .collect()
}

/// `rates_for`: the rates of the longest key the channel starts with (case left out; equal lengths: the first).
pub fn rates_for<'a>(channel: &str, rates: &'a [(String, Value)]) -> Option<&'a Value> {
    let mut keys: Vec<&(String, Value)> = rates.iter().collect();
    keys.sort_by_key(|(k, _)| std::cmp::Reverse(k.chars().count()));
    let low = channel.to_lowercase();
    keys.iter()
        .find(|(k, _)| low.starts_with(&k.to_lowercase()))
        .map(|(_, v)| v)
}

/// One channel's month.
#[derive(Debug, Clone)]
pub struct Row {
    pub channel: String,
    pub units: i64,
    pub units_prev: i64,
    pub value: f64,
    pub value_prev: f64,
    pub cancel_pct: i64,
    pub net_sale: f64,
    /// (commission, shipping, net) where the rates are known.
    pub priced: Option<(f64, f64, f64)>,
}

impl Row {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("channel".into(), json!(self.channel));
        m.insert("units".into(), json!(self.units));
        m.insert("units_prev".into(), json!(self.units_prev));
        m.insert("value".into(), json!(self.value));
        m.insert("value_prev".into(), json!(self.value_prev));
        m.insert("cancel_pct".into(), json!(self.cancel_pct));
        m.insert("net_sale".into(), json!(self.net_sale));
        if let Some((c, s, n)) = self.priced {
            m.insert("commission".into(), json!(c));
            m.insert("shipping".into(), json!(s));
            m.insert("net".into(), json!(n));
        }
        Value::Object(m)
    }
}

/// `float(r.get(name, 0))` of a channel's rates.
fn rate(r: &Value, name: &str) -> f64 {
    r.get(name).map_or(Some(0.0), py_float_of).unwrap_or(f64::NAN)
}

/// `mis`: the rows, biggest order value first; `order` is Python's rows for ties.
pub fn mis(
    lines: &[Line],
    chans: &HashMap<String, String>,
    now_days: &[NaiveDate],
    prev_days: &[NaiveDate],
    rates: &[(String, Value)],
    order: &Value,
) -> Vec<Row> {
    let mut names: Vec<String> = Vec::new();
    let mut units: HashMap<(String, bool), i64> = HashMap::new();
    let mut value: HashMap<(String, bool), f64> = HashMap::new();
    let mut cunits: HashMap<(String, bool), i64> = HashMap::new();
    let mut cvalue: HashMap<(String, bool), f64> = HashMap::new();
    for l in lines {
        let now = if now_days.contains(&l.day) {
            true
        } else if prev_days.contains(&l.day) {
            false
        } else {
            continue;
        };
        let c = chans.get(&l.channel).cloned().unwrap_or_else(|| l.channel.clone());
        if !names.contains(&c) {
            names.push(c.clone());
        }
        *units.entry((c.clone(), now)).or_default() += l.qty;
        *value.entry((c.clone(), now)).or_default() += l.value;
        if CANCELLED.is_match(&l.status) {
            *cunits.entry((c.clone(), now)).or_default() += l.qty;
            *cvalue.entry((c, now)).or_default() += l.value;
        }
    }
    let i = |m: &HashMap<(String, bool), i64>, c: &str, now: bool| m.get(&(c.to_string(), now)).copied().unwrap_or(0);
    let f = |m: &HashMap<(String, bool), f64>, c: &str, now: bool| m.get(&(c.to_string(), now)).copied().unwrap_or(0.0);
    let pos = |c: &str| {
        order
            .as_array()
            .and_then(|a| a.iter().position(|r| as_text(&r["channel"]) == c))
            .unwrap_or(usize::MAX)
    };
    let mut keyed: Vec<(f64, usize, String)> = names.iter().map(|c| (-f(&value, c, true), pos(c), c.clone())).collect();
    keyed.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    keyed
        .into_iter()
        .map(|(_, _, c)| {
            let n = i(&units, &c, true);
            let net_sale = f(&value, &c, true) - f(&cvalue, &c, true);
            #[allow(clippy::cast_precision_loss)]
            let cancel_pct = if n != 0 {
                py_round0(100.0 * i(&cunits, &c, true) as f64 / n as f64)
            } else {
                0
            };
            #[allow(clippy::cast_precision_loss)]
            let priced = rates_for(&c, rates).filter(|r| truthy(r)).map(|r| {
                let kept = n - i(&cunits, &c, true);
                let commission = net_sale * rate(r, "commission") / 100.0;
                let shipping = kept as f64 * rate(r, "shipping");
                (commission, shipping, net_sale - commission - shipping)
            });
            Row {
                units: n,
                units_prev: i(&units, &c, false),
                value: f(&value, &c, true),
                value_prev: f(&value, &c, false),
                cancel_pct,
                net_sale,
                priced,
                channel: c,
            }
        })
        .collect()
}

/// `lakh` of the priced table: lakh with 1 decimal from 1 lakh either way, else thousands.
pub fn lakh(v: f64) -> String {
    if v.abs() >= 1e5 {
        format!("{:.1}L", v / 1e5)
    } else {
        format!("{:.0}K", v / 1e3)
    }
}

pub fn message(rows: &[Row], now_days: &[NaiveDate], prev_days: &[NaiveDate]) -> String {
    let mut t = vec![format!("{:<11}{:>8}{:>6}", "Channel", "Value", "\u{b1}")];
    let mut u = vec![format!("{:<11}{:>6}{:>6}{:>5}", "Channel", "Units", "\u{b1}", "Cn%")];
    for r in rows {
        t.push(format!(
            "{:<11}{:>8}{:>6}",
            head(&r.channel, 11),
            rupees(r.value),
            change(py_round0(r.value), py_round0(r.value_prev))
        ));
        u.push(format!(
            "{:<11}{:>6}{:>6}{:>5}",
            head(&r.channel, 11),
            r.units,
            change(r.units, r.units_prev),
            r.cancel_pct
        ));
    }
    let tv = rows.iter().fold(0.0, |s, r| s + r.value);
    let tp = rows.iter().fold(0.0, |s, r| s + r.value_prev);
    t.push(format!(
        "{:<11}{:>8}{:>6}",
        "Total",
        rupees(tv),
        change(py_round0(tv), py_round0(tp))
    ));
    let tu: i64 = rows.iter().map(|r| r.units).sum();
    let tup: i64 = rows.iter().map(|r| r.units_prev).sum();
    u.push(format!("{:<11}{tu:>6}{:>6}", "Total", change(tu, tup)));
    let mut out = vec![
        format!("\u{1f4d1} <b>Monthly MIS \u{b7} {}</b>", now_days[0].format("%B %Y")),
        format!(
            "<i>against {}; order value by order date (OMSGuru), cancelled included in Value</i>",
            prev_days[0].format("%B")
        ),
        String::new(),
        "<b>Order value</b>".into(),
        format!("<pre>{}</pre>", esc(&t.join("\n"))),
        format!(
            "Sale after cancels: <b>{}</b>",
            rupees(rows.iter().fold(0.0, |s, r| s + r.net_sale))
        ),
        String::new(),
        "<b>Units</b> (Cn% = cancelled)".into(),
        format!("<pre>{}</pre>", esc(&u.join("\n"))),
    ];
    let priced: Vec<(&Row, (f64, f64, f64))> = rows.iter().filter_map(|r| Some((r, r.priced?))).collect();
    if !priced.is_empty() {
        let mut n = vec![format!("{:<11}{:>6}{:>5}{:>6}", "Channel", "Sale", "Comm", "Net")];
        n.extend(priced.iter().map(|(r, (c, _, net))| {
            format!(
                "{:<11}{:>6}{:>5}{:>6}",
                head(&r.channel, 11),
                lakh(r.net_sale),
                lakh(*c),
                lakh(*net)
            )
        }));
        out.push(String::new());
        out.push("<b>After commission and shipping</b> (MIS_RATES)".into());
        out.push(format!("<pre>{}</pre>", esc(&n.join("\n"))));
        out.push(format!(
            "Shipping: {} \u{b7} Net = Sale - Comm - Shipping",
            rupees(priced.iter().fold(0.0, |s, (_, (_, sh, _))| s + sh))
        ));
    }
    let missing: Vec<&str> = rows
        .iter()
        .filter(|r| r.priced.is_none())
        .map(|r| r.channel.as_str())
        .collect();
    if !missing.is_empty() {
        out.push(format!(
            "<i>No commission / shipping rate for: {} (set the MIS_RATES repo variable)</i>",
            esc(&missing.join(", "))
        ));
    }
    out.join("\n")
}

fn rates_of(v: &Value) -> Vec<(String, Value)> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((as_text(p.get(0)?), p.get(1)?.clone())))
                .collect()
        })
        .unwrap_or_default()
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("mis");
    let today = b.date("today")?;
    let (now_days, prev_days) = months(today);
    let rates = rates_of(b.value("rates"));
    let setting = as_text(&b.value("env")["MIS_RATES"]);
    let parsed: Value = serde_json::from_str(if setting.trim().is_empty() { "{}" } else { &setting })
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    r.same_value(
        "MIS_RATES read",
        &parsed,
        &Value::Object(rates.iter().cloned().collect()),
    );
    let lines = lines_of(b.get("lines")?)?;
    let chans: HashMap<String, String> = b
        .get("chans")?
        .as_object()
        .context("chans")?
        .iter()
        .map(|(k, v)| (k.clone(), as_text(v)))
        .collect();
    let rows = mis(&lines, &chans, &now_days, &prev_days, &rates, b.value("rows"));
    r.same_value(
        "channel rows",
        b.get("rows")?,
        &Value::Array(rows.iter().map(Row::to_json).collect()),
    );
    let text = message(&rows, &now_days, &prev_days);
    r.same_text("MIS message", &b.text("message")?, &text);
    if b.has("plain") {
        r.same_text("model input", &b.text("plain")?, &plain(&text));
    }
    let note = b.value("note_html").as_str().unwrap_or_default();
    let full = if note.is_empty() {
        text
    } else {
        format!("{text}\n\n\u{1f9ed} <b>Plan for this month</b>\n{note}")
    };
    r.same_text("Telegram report", &b.text("text")?, &full);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_before_the_day() {
        let (now, prev) = months(NaiveDate::from_ymd_opt(2026, 3, 2).unwrap_or_default());
        assert_eq!(now.len(), 28);
        assert_eq!(now[0].to_string(), "2026-02-01");
        assert_eq!(prev.len(), 31);
        assert_eq!(prev[30].to_string(), "2026-01-31");
    }

    #[test]
    fn the_longest_key_wins() {
        let rates = vec![
            ("Myntra".to_string(), json!({"commission": 20})),
            ("Myntra DBCC".to_string(), json!({"commission": 25})),
        ];
        assert_eq!(rates_for("myntra dbcc", &rates), Some(&json!({"commission": 25})));
        assert_eq!(rates_for("Myntra MAIN", &rates), Some(&json!({"commission": 20})));
        assert_eq!(rates_for("Ajio", &rates), None);
        assert_eq!(lakh(-400.0), "-0K");
        assert_eq!(lakh(-150_000.0), "-1.5L");
    }
}
