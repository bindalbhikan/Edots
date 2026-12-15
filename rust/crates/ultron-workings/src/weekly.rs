//! Weekly business review (Mondays; workings/weekly/pipeline.py) as a shadow: the last 7 days against the 7 before,
//! per channel (units, order value, cancel %), the top styles and the styles that fell most, the label prints per
//! packer from the ERP, the message and the model's input; the model's lines are taken as Python wrote them. The
//! OMSGuru lines and the ERP rows are what the Python run read. Sends nothing.

use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::evening::{change, head, py_round0};
use crate::shadow_kit::{Bundle, Report, as_text, num_i64, parse_date, parse_time, py_str};
use crate::stock_out::{CANCELLED, style_size};
use crate::ticket_followup::truthy;

pub const TOP: usize = 10;

/// (this week = the last 7 complete days, last week = the 7 before).
pub fn weeks(today: NaiveDate) -> (Vec<NaiveDate>, Vec<NaiveDate>) {
    let this: Vec<NaiveDate> = (1..8).map(|i| today - Duration::days(i)).collect();
    let last = this.iter().map(|d| *d - Duration::days(7)).collect();
    (this, last)
}

/// An order line as the review reads it.
#[derive(Debug, Clone)]
pub struct Line {
    pub day: NaiveDate,
    pub channel: String,
    pub qty: i64,
    pub value: f64,
    pub status: String,
    pub skus: Vec<(String, i64)>,
}

impl Line {
    fn of(v: &Value) -> Result<Self> {
        Ok(Self {
            day: parse_date(&as_text(&v["day"])).context("day")?,
            channel: as_text(&v["channel"]),
            qty: num_i64(&v["qty"]).context("qty")?,
            value: if truthy(&v["value"]) {
                v["value"].as_f64().context("value")?
            } else {
                0.0
            },
            status: as_text(&v["status"]),
            skus: v["skus"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|p| Some((as_text(p.get(0)?), num_i64(p.get(1)?)?)))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

pub fn lines_of(v: &Value) -> Result<Vec<Line>> {
    v.as_array().context("a list of lines")?.iter().map(Line::of).collect()
}

/// Where `name` stands in the order Python listed (`[[name, ...], ...]`): ties of a sorted set keep Python's order.
pub fn place(order: &Value, name: &str) -> usize {
    order
        .as_array()
        .and_then(|a| a.iter().position(|r| r.get(0).map(as_text).as_deref() == Some(name)))
        .unwrap_or(usize::MAX)
}

/// A channel's week: (channel, units now, units before, value now, value before, cancel % now).
pub type Channel = (String, i64, i64, f64, f64, i64);

/// `by_channel`, biggest first; `order` is Python's list for ties.
pub fn by_channel(
    lines: &[Line],
    chans: &HashMap<String, String>,
    this: &[NaiveDate],
    last: &[NaiveDate],
    order: &Value,
) -> Vec<Channel> {
    let mut names: Vec<String> = Vec::new();
    let mut units: HashMap<(String, bool), i64> = HashMap::new();
    let mut value: HashMap<(String, bool), f64> = HashMap::new();
    let mut canc: HashMap<String, i64> = HashMap::new();
    for l in lines {
        let now = if this.contains(&l.day) {
            true
        } else if last.contains(&l.day) {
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
        if now && CANCELLED.is_match(&l.status) {
            *canc.entry(c).or_default() += l.qty;
        }
    }
    let u = |c: &str, now: bool| units.get(&(c.to_string(), now)).copied().unwrap_or(0);
    let v = |c: &str, now: bool| value.get(&(c.to_string(), now)).copied().unwrap_or(0.0);
    names.sort_by_key(|c| (-u(c, true), place(order, c)));
    names
        .iter()
        .map(|c| {
            let n = u(c, true);
            #[allow(clippy::cast_precision_loss)]
            let cp = if n != 0 {
                py_round0(100.0 * canc.get(c).copied().unwrap_or(0) as f64 / n as f64)
            } else {
                0
            };
            (c.clone(), n, u(c, false), v(c, true), v(c, false), cp)
        })
        .collect()
}

/// A style's weeks: (style, units now, units before).
pub type Style = (String, i64, i64);

/// `by_style`: (top styles by units this week, styles that fell most), cancelled lines left out.
pub fn by_style(lines: &[Line], this: &[NaiveDate], last: &[NaiveDate]) -> (Vec<Style>, Vec<Style>) {
    let mut now: Vec<(String, i64)> = Vec::new();
    let mut before: Vec<(String, i64)> = Vec::new();
    for l in lines {
        if CANCELLED.is_match(&l.status) || (!this.contains(&l.day) && !last.contains(&l.day)) {
            continue;
        }
        let counter = if this.contains(&l.day) { &mut now } else { &mut before };
        for (sku, qty) in &l.skus {
            let style = style_size(sku).0;
            match counter.iter_mut().find(|(s, _)| *s == style) {
                Some(slot) => slot.1 += qty,
                None => counter.push((style, *qty)),
            }
        }
    }
    let get = |c: &[(String, i64)], s: &str| c.iter().find(|(x, _)| x == s).map_or(0, |(_, n)| *n);
    let mut common = now.clone();
    common.sort_by_key(|(_, n)| -n); // stable: ties in the order first counted, as most_common
    let top = common
        .iter()
        .take(TOP)
        .map(|(s, n)| (s.clone(), *n, get(&before, s)))
        .collect();
    let mut fell: Vec<Style> = before
        .iter()
        .filter(|(s, b)| *b >= 10 && get(&now, s) < *b)
        .map(|(s, b)| (s.clone(), get(&now, s), *b))
        .collect();
    fell.sort_by_key(|(_, n, b)| n - b);
    fell.truncate(TOP);
    (top, fell)
}

/// `packers`: label prints per packer this week and last from ERP report 62 (`[{by, on, is_time}]`); `order` is
/// Python's list for ties.
pub fn packers(erp: &[Value], this: &[NaiveDate], last: &[NaiveDate], order: &Value) -> Vec<Style> {
    let mut names: Vec<String> = Vec::new();
    let mut count: HashMap<(String, bool), i64> = HashMap::new();
    for r in erp {
        if r["is_time"].as_bool() != Some(true) {
            continue;
        }
        let Some(day) = parse_time(&as_text(&r["on"])).map(|t| t.date()) else {
            continue;
        };
        let now = if this.contains(&day) {
            true
        } else if last.contains(&day) {
            false
        } else {
            continue;
        };
        let by = if truthy(&r["by"]) { py_str(&r["by"]) } else { "?".into() };
        if !names.contains(&by) {
            names.push(by.clone());
        }
        *count.entry((by, now)).or_default() += 1;
    }
    let c = |p: &str, now: bool| count.get(&(p.to_string(), now)).copied().unwrap_or(0);
    names.sort_by_key(|p| (-c(p, true), place(order, p)));
    names.iter().map(|p| (p.clone(), c(p, true), c(p, false))).collect()
}

/// `rupees`: lakh with 2 decimals from 1 lakh, else thousands.
pub fn rupees(v: f64) -> String {
    if v >= 1e5 {
        format!("{:.2}L", v / 1e5)
    } else {
        format!("{:.0}K", v / 1e3)
    }
}

pub fn message(
    ch: &[Channel],
    top: &[Style],
    fell: &[Style],
    pk: &[Style],
    this: &[NaiveDate],
    last: &[NaiveDate],
) -> String {
    let mut t = vec![format!("{:<11}{:>6}{:>6}{:>5}", "Channel", "Units", "\u{b1}", "Cn%")];
    let mut tv = vec![format!("{:<11}{:>8}{:>6}", "Channel", "Value", "\u{b1}")];
    for (c, n, b, v, vb, cp) in ch {
        t.push(format!("{:<11}{n:>6}{:>6}{cp:>5}", head(c, 11), change(*n, *b)));
        tv.push(format!(
            "{:<11}{:>8}{:>6}",
            head(c, 11),
            rupees(*v),
            change(py_round0(*v), py_round0(*vb))
        ));
    }
    let n: i64 = ch.iter().map(|r| r.1).sum();
    let b: i64 = ch.iter().map(|r| r.2).sum();
    let v = ch.iter().fold(0.0, |s, r| s + r.3);
    let vb = ch.iter().fold(0.0, |s, r| s + r.4);
    t.push(format!("{:<11}{n:>6}{:>6}", "Total", change(n, b)));
    tv.push(format!(
        "{:<11}{:>8}{:>6}",
        "Total",
        rupees(v),
        change(py_round0(v), py_round0(vb))
    ));
    let (first, end) = (this[this.len() - 1], this[0]);
    let (lfirst, lend) = (last[last.len() - 1], last[0]);
    let mut out = vec![
        format!(
            "\u{1f4ca} <b>Weekly review \u{b7} {} - {}</b>",
            first.format("%d %b"),
            end.format("%d %b")
        ),
        format!(
            "<i>against {} - {}; units and order value by order date</i>",
            lfirst.format("%d %b"),
            lend.format("%d %b")
        ),
        String::new(),
        "<b>Units</b> (Cn% = cancelled)".into(),
        format!("<pre>{}</pre>", esc(&t.join("\n"))),
        "<b>Order value</b>".into(),
        format!("<pre>{}</pre>", esc(&tv.join("\n"))),
        format!(
            "Order value {} ({} on {})",
            rupees(v),
            change(py_round0(v), py_round0(vb)),
            rupees(vb)
        ),
        String::new(),
        "<b>Top styles</b> (units, \u{b1} last week)".into(),
    ];
    out.extend(
        top.iter()
            .map(|(s, n, b)| format!("\u{2022} {} {n} ({})", esc(s), change(*n, *b))),
    );
    if !fell.is_empty() {
        out.push(String::new());
        out.push("<b>Fell most</b> (units now / last week)".into());
        out.extend(fell.iter().map(|(s, n, b)| format!("\u{2022} {} {n} / {b}", esc(s))));
    }
    if !pk.is_empty() {
        out.push(String::new());
        out.push("<b>Packers</b> (ERP label prints, this week / last)".into());
        out.extend(pk.iter().map(|(p, n, b)| format!("\u{2022} {} {n} / {b}", esc(p))));
    }
    out.join("\n")
}

/// The model's input: the message without its tags.
pub fn plain(text: &str) -> String {
    text.replace("<pre>", "")
        .replace("</pre>", "")
        .replace("<b>", "")
        .replace("</b>", "")
        .replace("<i>", "")
        .replace("</i>", "")
}

fn chans_of(b: &Bundle) -> Result<HashMap<String, String>> {
    Ok(b.get("chans")?
        .as_object()
        .context("chans")?
        .iter()
        .map(|(k, v)| (k.clone(), as_text(v)))
        .collect())
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("weekly");
    let today = b.date("today")?;
    let (this, last) = weeks(today);
    let lines = lines_of(b.get("lines")?)?;
    let chans = chans_of(b)?;
    let ch = by_channel(&lines, &chans, &this, &last, b.value("channels"));
    r.same_value(
        "channels",
        b.get("channels")?,
        &json!(
            ch.iter()
                .map(|c| json!([c.0, c.1, c.2, c.3, c.4, c.5]))
                .collect::<Vec<_>>()
        ),
    );
    let (top, fell) = by_style(&lines, &this, &last);
    r.same_value(
        "top styles and styles that fell",
        &json!([b.get("top")?, b.get("fell")?]),
        &json!([top, fell]),
    );
    r.same_value(
        "ERP rows asked from",
        b.get("erp_since")?,
        &json!(format!("{}T00:00:00", last[last.len() - 1].format("%Y-%m-%d"))),
    );
    let pk = match b.value("erp").as_array() {
        Some(rows) => packers(rows, &this, &last, b.value("packers")),
        None => Vec::new(),
    };
    r.same_value("packers", b.get("packers")?, &json!(pk));
    let text = message(&ch, &top, &fell, &pk, &this, &last);
    r.same_text("review message", &b.text("message")?, &text);
    if b.has("plain") {
        r.same_text("model input", &b.text("plain")?, &plain(&text));
    }
    let note = b.value("note_html").as_str().unwrap_or_default();
    let full = if note.is_empty() {
        text
    } else {
        format!("{text}\n\n\u{1f9e0} <b>Ultron's take</b>\n{note}")
    };
    r.same_text("Telegram report", &b.text("text")?, &full);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rupees_as_python() {
        assert_eq!(rupees(0.0), "0K");
        assert_eq!(rupees(499.0), "0K");
        assert_eq!(rupees(500.0), "0K");
        assert_eq!(rupees(1500.0), "2K");
        assert_eq!(rupees(99_999.0), "100K");
        assert_eq!(rupees(100_000.0), "1.00L");
        assert_eq!(rupees(1_234_567.0), "12.35L");
    }

    #[test]
    fn weeks_are_the_last_complete_days() {
        let (this, last) = weeks(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap_or_default());
        assert_eq!(this[0].to_string(), "2026-12-13");
        assert_eq!(this[6].to_string(), "2026-12-07");
        assert_eq!(last[6].to_string(), "2026-11-30");
    }
}
