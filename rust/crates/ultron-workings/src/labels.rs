//! Label check (`python run.py labels`, 6 PM; workings/labels/pipeline.py) as a shadow: the ERP's shipping-label
//! prints (report 62) against OMSGuru's order lines, matched on the AWB. The windows asked (the ERP from LABEL_ERP_DAYS
//! back, OMSGuru's last LABEL_ORDER_DAYS order days), each AWB's first print (`first_prints`), the prints of yesterday
//! and today found in OMSGuru, the three lists (printed for a cancelled order, printed but not ready to ship, ready to
//! ship with no print among the orders of the last LABEL_RTS_DAYS), the packer counts and the report with the Telegram
//! text. Reading the ERP report and OMSGuru's order list stays Python's (recorded); nothing is sent.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::listings::{Names, most_common, py_strip};
use crate::shadow_kit::{Bundle, Report, as_text, num_i64, parse_date, parse_time, py_str, time_text};
use crate::stock_out::{Block, fits, render};

/// Order statuses that are not ready to ship yet (omsguru_orders.OPEN).
pub const OPEN: [&str; 4] = ["new", "pending", "processing", "packed"];

/// One ERP label print (report 62's line).
#[derive(Debug, Clone)]
pub struct Print {
    pub order_id: Value,
    pub created_on: Option<NaiveDateTime>,
    pub created_by: Value,
}

/// Python's truthiness of a recorded value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str(value or default)`.
fn str_or(v: &Value, default: &str) -> String {
    if truthy(v) { py_str(v) } else { default.into() }
}

impl Print {
    pub fn packer(&self) -> String {
        str_or(&self.created_by, "?")
    }
}

/// One OMSGuru order line as the rules read it.
#[derive(Debug, Clone)]
pub struct Line {
    pub channel: String,
    pub status: String,
    pub awb: String,
    pub day: NaiveDate,
    pub ordered: NaiveDateTime,
}

/// `first_prints`: AWB -> its first print (the earliest Created On), in the order each AWB first came.
pub fn first_prints(rows: &[Print]) -> Vec<(String, Print)> {
    let mut out: Vec<(String, Print)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in rows {
        let awb = py_strip(&str_or(&r.order_id, "")).to_uppercase();
        let Some(on) = r.created_on else { continue };
        if awb.is_empty() {
            continue;
        }
        match at.get(&awb) {
            None => {
                at.insert(awb.clone(), out.len());
                out.push((awb, r.clone()));
            }
            Some(&i) => {
                if out[i].1.created_on.is_some_and(|first| on < first) {
                    out[i].1 = r.clone();
                }
            }
        }
    }
    out
}

/// `check`'s answer.
pub struct Checked {
    pub recent: usize,
    pub matched: usize,
    pub cancelled: Vec<(Print, Line)>,
    pub not_rts: Vec<(Print, Line)>,
    pub no_label: Vec<Line>,
    pub packers: Vec<(String, usize)>,
    pub packer_cancel: HashMap<String, usize>,
}

pub fn check(prints: &[(String, Print)], lines: &[Line], since: NaiveDateTime, rts_from: NaiveDate) -> Result<Checked> {
    let cancel = Regex::new(r"(?i)^\s*cancel")?;
    let mut by_awb: HashMap<&str, &Line> = HashMap::new();
    for l in lines.iter().filter(|l| !l.awb.is_empty()) {
        by_awb.insert(&l.awb, l); // the last line of an AWB wins, as in Python's dict
    }
    let recent: Vec<&(String, Print)> = prints
        .iter()
        .filter(|(_, p)| p.created_on.is_some_and(|t| t >= since))
        .collect();
    let matched: Vec<(&Print, &Line)> = recent
        .iter()
        .filter_map(|(k, p)| by_awb.get(k.as_str()).map(|l| (p, *l)))
        .collect();
    let cancelled: Vec<(Print, Line)> = matched
        .iter()
        .filter(|(_, l)| cancel.is_match(&l.status))
        .map(|(p, l)| ((*p).clone(), (*l).clone()))
        .collect();
    let not_rts: Vec<(Print, Line)> = matched
        .iter()
        .filter(|(_, l)| OPEN.contains(&py_strip(&l.status).to_lowercase().as_str()))
        .map(|(p, l)| ((*p).clone(), (*l).clone()))
        .collect();
    let printed: HashSet<&str> = prints.iter().map(|(k, _)| k.as_str()).collect();
    let no_label: Vec<Line> = lines
        .iter()
        .filter(|l| {
            py_strip(&l.status).to_lowercase() == "ready to ship"
                && !l.awb.is_empty()
                && !printed.contains(l.awb.as_str())
                && l.day >= rts_from
        })
        .cloned()
        .collect();
    let packers = most_common(recent.iter().map(|(_, p)| p.packer()));
    let mut packer_cancel: HashMap<String, usize> = HashMap::new();
    for (p, _) in &cancelled {
        *packer_cancel.entry(p.packer()).or_insert(0) += 1;
    }
    Ok(Checked {
        recent: recent.len(),
        matched: matched.len(),
        cancelled,
        not_rts,
        no_label,
        packers,
        packer_cancel,
    })
}

/// `message`: the Telegram report.
pub fn message(
    res: &Checked,
    ids: &HashMap<String, String>,
    names: &Names,
    now: NaiveDateTime,
    since: NaiveDateTime,
    rts_from: NaiveDate,
) -> Vec<Block> {
    let chan = |l: &Line| names.line(ids.get(&l.channel).unwrap_or(&l.channel));
    let printed = |title: String, items: &[(Print, Line)], sheet: &str| Block::Listing {
        title,
        lines: items
            .iter()
            .map(|(p, l)| {
                format!(
                    "• {} · {} · {} · {} {}",
                    esc(&l.awb),
                    esc(&chan(l)),
                    esc(&l.status),
                    esc(&p.packer()),
                    p.created_on
                        .map(|t| t.format("%d %b %H:%M").to_string())
                        .unwrap_or_default()
                )
            })
            .collect(),
        rows: items
            .iter()
            .map(|(p, l)| {
                let mut row = Map::new();
                row.insert("AWB".into(), json!(l.awb));
                row.insert("Channel".into(), json!(chan(l)));
                row.insert("OMSGuru status".into(), json!(l.status));
                row.insert("Printed by".into(), json!(p.packer()));
                row.insert("Printed on".into(), json!(p.created_on.map(|t| time_text(&t))));
                row
            })
            .collect(),
        sheet: sheet.into(),
    };
    let mut out = vec![
        Block::Text(format!("🏷 <b>Label check · {}</b>", now.format("%d %b, %I:%M %p"))),
        Block::Text(format!(
            "ERP label prints since {}: <b>{}</b> · found in OMSGuru {}",
            since.format("%d %b"),
            res.recent,
            res.matched
        )),
    ];
    if !res.cancelled.is_empty() {
        out.push(Block::Text(String::new()));
        out.push(printed(
            format!(
                "🛑 <b>Printed for cancelled orders: {}</b> (check them; hold any not handed over yet)",
                res.cancelled.len()
            ),
            &res.cancelled,
            "Printed cancelled",
        ));
    }
    if !res.not_rts.is_empty() {
        out.push(Block::Text(String::new()));
        out.push(printed(
            format!("⏳ <b>Printed, not ready to ship in OMSGuru: {}</b>", res.not_rts.len()),
            &res.not_rts,
            "Printed not RTS",
        ));
    }
    if !res.no_label.is_empty() {
        let per = most_common(res.no_label.iter().map(&chan));
        out.push(Block::Text(String::new()));
        out.push(Block::Text(format!(
            "❓ <b>Ready to ship in OMSGuru, no ERP label: {}</b> (orders since {}; packed outside the ERP, stock not \
             taken off there)",
            res.no_label.len(),
            rts_from.format("%d %b")
        )));
        out.push(Block::Listing {
            title: per
                .iter()
                .map(|(c, n)| format!("{} {n}", esc(c)))
                .collect::<Vec<_>>()
                .join(" · "),
            lines: res
                .no_label
                .iter()
                .map(|l| {
                    format!(
                        "• {} · {} · ordered {}",
                        esc(&l.awb),
                        esc(&chan(l)),
                        l.ordered.format("%d %b")
                    )
                })
                .collect(),
            rows: res
                .no_label
                .iter()
                .map(|l| {
                    let mut row = Map::new();
                    row.insert("AWB".into(), json!(l.awb));
                    row.insert("Channel".into(), json!(chan(l)));
                    row.insert("Ordered".into(), json!(time_text(&l.ordered)));
                    row
                })
                .collect(),
            sheet: "RTS no label".into(),
        });
    }
    if res.cancelled.is_empty() && res.not_rts.is_empty() && res.no_label.is_empty() {
        out.push(Block::Text(String::new()));
        out.push(Block::Text(
            "✅ No mismatch between ERP label prints and OMSGuru.".into(),
        ));
    }
    let mut table = vec![format!("{:<14}{:>7}{:>6}", "Packer", "Labels", "Cncl")];
    for (p, n) in &res.packers {
        let short: String = p.chars().take(14).collect();
        table.push(format!(
            "{short:<14}{n:>7}{:>6}",
            res.packer_cancel.get(p).copied().unwrap_or(0)
        ));
    }
    out.push(Block::Text(String::new()));
    out.push(Block::Text(format!(
        "👷 <b>Packers since {}</b>",
        since.format("%d %b")
    )));
    out.push(Block::Text(format!("<pre>{}</pre>", esc(&table.join("\n")))));
    out.push(Block::Text(
        "<i>Cncl = labels printed for orders now cancelled</i>".into(),
    ));
    out
}

fn prints_of(v: &Value) -> Result<Vec<Print>> {
    v.as_array()
        .context("erp_rows")?
        .iter()
        .map(|r| {
            let on = &r["Created On"];
            let created_on = if truthy(on) {
                Some(parse_time(&as_text(on)).with_context(|| format!("Created On {on} is not a time"))?)
            } else {
                None
            };
            Ok(Print {
                order_id: r["Order ID"].clone(),
                created_on,
                created_by: r["Created By"].clone(),
            })
        })
        .collect()
}

fn lines_of(v: &Value) -> Result<Vec<Line>> {
    v.as_array()
        .context("lines")?
        .iter()
        .map(|l| {
            Ok(Line {
                channel: as_text(&l["channel"]),
                status: as_text(&l["status"]),
                awb: as_text(&l["awb"]),
                day: parse_date(&as_text(&l["day"])).context("an order line's day")?,
                ordered: parse_time(&as_text(&l["ordered"])).context("an order line's order time")?,
            })
        })
        .collect()
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("labels");
    let now = b.time("now")?;
    let settings = b.get("settings")?;
    let setting = |k: &str| num_i64(&settings[k]).with_context(|| format!("{k} is not a number"));
    let today = now.date();
    let Some(midnight) = (today - TimeDelta::days(1)).and_hms_opt(0, 0, 0) else {
        bail!("no midnight before {today}");
    };
    let since = midnight;
    let rts_from = today - TimeDelta::days(setting("LABEL_RTS_DAYS")?);
    let window = today - TimeDelta::days(setting("LABEL_ERP_DAYS")?);
    let days: Vec<String> = (0..setting("LABEL_ORDER_DAYS")?)
        .map(|i| (today - TimeDelta::days(i)).format("%Y-%m-%d").to_string())
        .collect();
    r.same_value(
        "windows asked",
        &json!({"erp": b.value("erp_where"), "omsguru": b.value("order_days")}),
        &json!({"erp": [["TRANS_DATE", ">=", format!("{}T00:00:00", window.format("%Y-%m-%d"))]], "omsguru": days}),
    );
    let rows = prints_of(b.get("erp_rows")?)?;
    let prints = first_prints(&rows);
    let first: Map<String, Value> = prints
        .iter()
        .map(|(k, p)| (k.clone(), json!(p.created_on.map(|t| time_text(&t)))))
        .collect();
    r.same_value("first print per AWB", b.get("first_prints")?, &Value::Object(first));
    if !b.has("lines") {
        // the Python run stopped reading OMSGuru: nothing more to compare
        return Ok(r);
    }
    let lines = lines_of(b.get("lines")?)?;
    let res = check(&prints, &lines, since, rts_from)?;
    let awbs = |items: &[(Print, Line)]| items.iter().map(|(_, l)| l.awb.clone()).collect::<Vec<_>>();
    r.same_value(
        "counts and lists",
        b.get("counts")?,
        &json!({
            "recent": res.recent,
            "matched": res.matched,
            "cancelled": awbs(&res.cancelled),
            "not_rts": awbs(&res.not_rts),
            "no_label": res.no_label.iter().map(|l| l.awb.clone()).collect::<Vec<_>>(),
            "packers": res.packers.iter().map(|(p, n)| json!([p, n])).collect::<Vec<_>>(),
            "packer_cancel": res.packer_cancel,
        }),
    );
    let ids: HashMap<String, String> = b
        .value("names")
        .as_array()
        .map(|a| a.iter().map(|p| (as_text(&p[0]), as_text(&p[1]))).collect())
        .unwrap_or_default();
    let names = Names::of(b.value("channel_config"));
    let report = message(&res, &ids, &names, now, since, rts_from);
    r.same_value(
        "report blocks",
        b.get("report")?,
        &Value::Array(report.iter().map(Block::to_json).collect()),
    );
    r.same_text("telegram text", &b.text("text")?, &render(&report, fits(&report)));
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(d: u32, h: u32) -> Option<NaiveDateTime> {
        NaiveDate::from_ymd_opt(2026, 12, d).and_then(|x| x.and_hms_opt(h, 0, 0))
    }

    #[test]
    fn the_first_print_of_each_awb() {
        let p = |id: Value, on, by: &str| Print {
            order_id: id,
            created_on: on,
            created_by: json!(by),
        };
        let rows = [
            p(json!(" awb1 "), at(14, 10), "A"),
            p(json!("AWB2"), at(14, 9), "B"),
            p(json!("AWB1"), at(14, 8), "C"),
            p(json!(""), at(14, 8), "D"),
            p(json!("AWB3"), None, "E"),
            p(json!(0), at(14, 8), "F"),
        ];
        let got = first_prints(&rows);
        let keys: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["AWB1", "AWB2"]);
        assert_eq!(got[0].1.packer(), "C");
        assert_eq!(str_or(&json!(null), "?"), "?");
    }
}
