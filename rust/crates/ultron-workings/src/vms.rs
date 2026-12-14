//! Myntra VMS report (vms/pipeline.py and erp_vms.py), as a shadow: the Myntra accounts (MYNTRA_CHANNELS plus any new
//! one OMSGuru lists), the order and VMS counts per SLA date, the NO VMS list, ERP vs VMS per day with the parcels
//! that have no packing video, and the Telegram texts.
//!
//! Reading OMSGuru, the shipping labels, VMS, the ERP and the workbook stays Python's; the shadow takes the orders,
//! scans and parcels Python read and computes the rest. It writes no sheet and sends nothing.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::{Days, NaiveDate};
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text, num_i64, parse_date};

const DEFAULT_CHANNELS: &str = "45111:TLPL,47460:MMRJ,49234:BOAT,64106:EXIM";
const OTHER: &str = "OTHER";

/// code -> (orders, with a VMS scan), in the report's code order.
pub type Counts = Vec<(String, (i64, i64))>;
/// code -> [packed in the ERP, with a VMS scan].
pub type ErpRow = Vec<(String, [i64; 2])>;

/// An OMSGuru channel as `client.channels()` lists it.
#[derive(Clone, Debug)]
pub struct Listed {
    pub id: String,
    pub channel: String,
    pub account: String,
}

/// pipeline.py `channels`: channel id -> report code, in Python's dict order.
pub fn channels(setting: &str, listed: Option<&[Listed]>) -> Vec<(String, String)> {
    let setting = if setting.trim().is_empty() {
        DEFAULT_CHANNELS
    } else {
        setting.trim()
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for part in setting.split(',').filter(|p| p.contains(':')) {
        let bits: Vec<&str> = part.split(':').collect();
        if let [k, v] = bits[..] {
            let (k, v) = (k.trim().to_string(), v.trim().to_string());
            match out.iter_mut().find(|(id, _)| *id == k) {
                Some(slot) => slot.1 = v,
                None => out.push((k, v)),
            }
        }
    }
    let Some(listed) = listed else { return out };
    let has = |out: &[(String, String)], id: &str| out.iter().any(|(k, _)| k == id);
    let logins: HashSet<String> = listed
        .iter()
        .filter(|c| has(&out, &c.id) && !c.account.is_empty())
        .map(|c| c.account.to_lowercase())
        .collect();
    let word = Regex::new(r"[A-Z0-9]+").expect("code pattern");
    for c in listed {
        let name = c.channel.to_uppercase();
        if !name.contains("MYNTRA") || has(&out, &c.id) || logins.contains(&c.account.to_lowercase()) {
            continue;
        }
        let rest = name.replace("MYNTRA", " ");
        let code: String = word
            .find(&rest)
            .map(|m| m.as_str().chars().take(5).collect())
            .unwrap_or_default();
        let taken = out.iter().any(|(_, v)| *v == code) || code == "OTHER" || code == "TOTAL";
        let value = if !code.is_empty() && !taken { code } else { c.id.clone() };
        out.push((c.id.clone(), value));
    }
    out
}

/// One Myntra order of the report's SLA dates, as `collect` left it.
#[derive(Clone, Debug)]
pub struct Order {
    pub sla: NaiveDate,
    pub code: String,
    pub myntra_awb: String,
    pub in_vms: bool,
}

/// pipeline.py `day_counts`: code -> (orders, with a VMS scan) on one SLA date.
pub fn day_counts(orders: &[Order], day: NaiveDate, codes: &[String]) -> Vec<(String, (i64, i64))> {
    codes
        .iter()
        .map(|c| {
            let on: Vec<&Order> = orders.iter().filter(|o| o.sla == day && o.code == *c).collect();
            (
                c.clone(),
                (on.len() as i64, on.iter().filter(|o| o.in_vms).count() as i64),
            )
        })
        .collect()
}

/// The NO VMS rows: no scan, on a report date, by SLA date, code and Myntra AWB.
pub fn no_vms<'a>(orders: &'a [Order], dates: &[NaiveDate]) -> Vec<&'a Order> {
    let mut out: Vec<&Order> = orders.iter().filter(|o| !o.in_vms && dates.contains(&o.sla)).collect();
    out.sort_by(|a, b| (a.sla, &a.code, &a.myntra_awb).cmp(&(b.sla, &b.code, &b.myntra_awb)));
    out
}

fn pct(v: i64, o: i64) -> f64 {
    if o == 0 { 0.0 } else { v as f64 / o as f64 * 100.0 }
}

fn table_line(c: &str, o: i64, v: i64) -> String {
    format!("{c:<5} {o:>5} {v:>5} {:>5.1}%", pct(v, o))
}

/// pipeline.py `_table` (and `_erp_table`, which leaves out an OTHER row with no parcels).
fn table(head: &str, counts: &[(String, (i64, i64))], skip_empty_other: bool) -> String {
    let mut lines = vec![format!("{:<5} {head:>5} {:>5} {:>6}", "Code", "VMS", "%")];
    let (mut to, mut tv) = (0, 0);
    for (c, (o, v)) in counts {
        if skip_empty_other && c == OTHER && *o == 0 {
            continue;
        }
        to += o;
        tv += v;
        lines.push(table_line(c, *o, *v));
    }
    lines.push(table_line("Total", to, tv));
    format!("<pre>{}</pre>", esc(&lines.join("\n")))
}

/// pipeline.py `telegram_report`.
pub fn telegram_report(per_day: &[(NaiveDate, Counts)], month: &[(String, (i64, i64))], today: NaiveDate) -> String {
    let mut lines = vec![
        format!("📹 <b>Myntra VMS · {}</b>", today.format("%d %b %Y")),
        "<i>orders with a packing video, by SLA date</i>".to_string(),
    ];
    for (d, counts) in per_day {
        lines.push(String::new());
        lines.push(format!("<b>📅 SLA {}</b>", d.format("%d %b")));
        lines.push(table("Order", counts, false));
    }
    lines.push(String::new());
    lines.push(format!("<b>🗓 {} 1-{}</b>", today.format("%B"), today.format("%-d")));
    lines.push(table("Order", month, false));
    lines.join("\n")
}

/// One ERP parcel: first packed day, who packed it, the voucher and its SKUs.
#[derive(Clone, Debug)]
pub struct Parcel {
    pub awb: String,
    pub date: NaiveDate,
    pub packed_by: Value,
    pub voucher: Value,
    pub skus: Vec<String>,
}

/// erp_vms.py `run` after the reads: (days with code -> [erp, vms], missing rows, totals, parcels counted as OTHER).
pub struct ErpOut {
    pub days: Vec<(NaiveDate, ErpRow)>,
    pub missing: Vec<Value>,
    pub total: Vec<(String, [i64; 2])>,
    pub unknown: i64,
}

/// erp_vms.py `compare` and the per-day padding of `run` (yesterday..today).
pub fn erp_compare(
    parcels: &[Parcel],
    codes_of: &HashMap<String, String>,
    scanned: &HashSet<String>,
    codes: &[String],
    from: NaiveDate,
    to: NaiveDate,
) -> ErpOut {
    let every: Vec<String> = codes.iter().cloned().chain([OTHER.to_string()]).collect();
    let zero = || every.iter().map(|c| (c.clone(), [0i64, 0])).collect::<Vec<_>>();
    let mut sorted: Vec<&Parcel> = parcels.iter().collect();
    sorted.sort_by(|a, b| (a.date, &a.awb).cmp(&(b.date, &b.awb)));
    let mut per_day: BTreeMap<NaiveDate, ErpRow> = BTreeMap::new();
    let mut missing = Vec::new();
    for p in sorted {
        let code = codes_of.get(&p.awb).cloned().unwrap_or_else(|| OTHER.to_string());
        let day = per_day.entry(p.date).or_insert_with(zero);
        // Python: day[code] on a code the zero row lacks would fail; codes_of only holds this run's codes.
        let slot = match day.iter_mut().position(|(c, _)| *c == code) {
            Some(i) => i,
            None => {
                day.push((code.clone(), [0, 0]));
                day.len() - 1
            }
        };
        day[slot].1[0] += 1;
        if scanned.contains(&p.awb) {
            day[slot].1[1] += 1;
        } else {
            missing.push(
                json!({"date": p.date.format("%Y-%m-%d").to_string(), "code": code, "awb": p.awb,
                "packed_by": p.packed_by, "voucher": p.voucher, "skus": p.skus.join(", ")}),
            );
        }
    }
    let mut days = Vec::new();
    let mut d = from;
    while d <= to {
        days.push((d, per_day.get(&d).cloned().unwrap_or_else(zero)));
        d = d.checked_add_days(Days::new(1)).expect("next day");
    }
    let get = |row: &[(String, [i64; 2])], c: &str| row.iter().find(|(k, _)| k == c).map_or([0, 0], |(_, v)| *v);
    let unknown = days.iter().map(|(_, row)| get(row, OTHER)[0]).sum();
    let total = every
        .iter()
        .map(|c| {
            let sum = |k: usize| days.iter().map(|(_, row)| get(row, c)[k]).sum::<i64>();
            (c.clone(), [sum(0), sum(1)])
        })
        .collect();
    ErpOut {
        days,
        missing,
        total,
        unknown,
    }
}

/// pipeline.py `erp_text`.
pub fn erp_text(e: &ErpOut, codes: &[String]) -> String {
    let every: Vec<String> = codes.iter().cloned().chain([OTHER.to_string()]).collect();
    let mut out = vec![
        "🏭 <b>ERP vs VMS</b>".to_string(),
        "<i>parcels packed in the ERP, with a VMS video</i>".to_string(),
    ];
    let last = &e.days[e.days.len().saturating_sub(2)..];
    for ((day, row), label) in last.iter().zip(["Yesterday", "Today"]) {
        let counts: Vec<(String, (i64, i64))> = every
            .iter()
            .map(|c| {
                let [o, v] = row.iter().find(|(k, _)| k == c).map_or([0, 0], |(_, v)| *v);
                (c.clone(), (o, v))
            })
            .collect();
        out.push(String::new());
        out.push(format!("<b>📅 {label} · {}</b>", day.format("%d %b")));
        out.push(table("Pack", &counts, true));
    }
    let mut notes = Vec::new();
    if !e.missing.is_empty() {
        notes.push(format!(
            "{} packed parcels have no VMS (sheet: ERP NO VMS)",
            e.missing.len()
        ));
    }
    if e.unknown != 0 {
        notes.push(format!("{} parcels not found in OMSGuru (counted as OTHER)", e.unknown));
    }
    if !notes.is_empty() {
        out.push(String::new());
        out.push("⚠️ <b>Notes</b>".to_string());
        out.extend(notes.iter().map(|n| format!("• {}", esc(n))));
    }
    out.join("\n")
}

fn not_updated(icon_title: &str, error: &str) -> String {
    let short: String = error.chars().take(300).collect();
    format!("{icon_title}\n\n⚠️ Not updated: <code>{}</code>", esc(&short))
}

fn pairs_json(rows: &[(String, (i64, i64))]) -> Value {
    json!(rows.iter().map(|(c, (o, v))| json!([c, [o, v]])).collect::<Vec<_>>())
}

fn counts_of(v: &Value) -> Result<Vec<(String, (i64, i64))>> {
    v.as_array()
        .context("counts")?
        .iter()
        .map(|p| {
            Ok((
                as_text(&p[0]),
                (num_i64(&p[1][0]).context("count")?, num_i64(&p[1][1]).context("count")?),
            ))
        })
        .collect()
}

fn dates_of(v: &Value) -> Result<Vec<NaiveDate>> {
    v.as_array()
        .context("dates")?
        .iter()
        .map(|d| parse_date(&as_text(d)).context("date"))
        .collect()
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("vms");
    let setting = as_text(&b.value("env")["MYNTRA_CHANNELS"]);
    let listed: Option<Vec<Listed>> = b.value("listed").as_array().map(|rows| {
        rows.iter()
            .map(|c| Listed {
                id: as_text(&c["id"]),
                channel: as_text(&c["channel"]),
                account: as_text(&c["account"]),
            })
            .collect()
    });
    let chans = channels(&setting, listed.as_deref());
    r.same_value(
        "Myntra accounts (channel id -> code)",
        b.get("chans")?,
        &json!(chans.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()),
    );
    if !b.has("codes") {
        return Ok(r);
    }
    let codes: Vec<String> = b
        .get("codes")?
        .as_array()
        .context("codes")?
        .iter()
        .map(as_text)
        .collect();
    let dates = dates_of(b.get("dates")?)?;
    let code_of: HashMap<&str, &str> = chans.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut texts: Vec<String> = Vec::new();
    let sla_error = b.text("sla_error")?;
    if !sla_error.is_empty() {
        texts.push(not_updated("📹 <b>Myntra VMS by SLA date</b>", &sla_error));
    }
    if b.has("per_day") {
        let rows = b.get("orders")?["rows"].as_array().context("orders")?;
        let orders: Vec<Order> = rows
            .iter()
            .map(|o| {
                Ok(Order {
                    sla: parse_date(&as_text(&o[1])).context("SLA date")?,
                    code: code_of
                        .get(as_text(&o[2]).as_str())
                        .map(|c| c.to_string())
                        .unwrap_or_default(),
                    myntra_awb: as_text(&o[4]),
                    in_vms: o[5].as_bool().context("In VMS")?,
                })
            })
            .collect::<Result<_>>()?;
        let per_day: Vec<(NaiveDate, Counts)> = dates.iter().map(|d| (*d, day_counts(&orders, *d, &codes))).collect();
        r.same_value(
            "orders and VMS counts per SLA date",
            b.get("per_day")?,
            &json!(
                per_day
                    .iter()
                    .map(|(d, c)| json!([d.format("%Y-%m-%d").to_string(), pairs_json(c)]))
                    .collect::<Vec<_>>()
            ),
        );
        let missing = no_vms(&orders, &dates);
        r.same_value(
            "NO VMS list",
            &b.get("no_vms")?["rows"],
            &json!(
                missing
                    .iter()
                    .map(|o| json!([o.sla.format("%Y-%m-%d").to_string(), o.code, o.myntra_awb]))
                    .collect::<Vec<_>>()
            ),
        );
        if b.has("month") {
            let month = counts_of(b.get("month")?)?;
            let shown = &per_day[per_day.len().saturating_sub(2)..];
            let mut text = telegram_report(shown, &month, *dates.last().context("no report date")?);
            let errors = b.int("label_errors")?;
            if errors > 0 {
                text += &format!(
                    "\n\n⚠️ <b>Notes</b>\n• {errors} shipping label(s) not readable: Myntra AWB unknown, counted as NO VMS"
                );
            }
            texts.push(text);
        }
    }
    if b.has("erp_out") {
        let e = b.get("erp_in")?;
        let ecodes: Vec<String> = e["codes"]
            .as_array()
            .context("erp codes")?
            .iter()
            .map(as_text)
            .collect();
        let parcels: Vec<Parcel> = e["parcels"]
            .as_array()
            .context("parcels")?
            .iter()
            .map(|p| {
                Ok(Parcel {
                    awb: as_text(&p[0]),
                    date: parse_date(&as_text(&p[1]["date"])).context("parcel date")?,
                    packed_by: p[1]["packed_by"].clone(),
                    voucher: p[1]["voucher"].clone(),
                    skus: p[1]["skus"].as_array().context("skus")?.iter().map(as_text).collect(),
                })
            })
            .collect::<Result<_>>()?;
        let codes_of: HashMap<String, String> = e["codes_of"]
            .as_object()
            .context("codes_of")?
            .iter()
            .map(|(k, v)| (k.clone(), as_text(v)))
            .collect();
        let scanned: HashSet<String> = e["scanned"]
            .as_array()
            .context("scanned")?
            .iter()
            .map(as_text)
            .collect();
        let from = parse_date(&as_text(&e["from"])).context("from")?;
        let to = parse_date(&as_text(&e["to"])).context("to")?;
        let got = erp_compare(&parcels, &codes_of, &scanned, &ecodes, from, to);
        let py = b.get("erp_out")?;
        let rows = |row: &[(String, [i64; 2])]| json!(row.iter().map(|(c, v)| json!([c, v])).collect::<Vec<_>>());
        r.same_value(
            "ERP vs VMS per day",
            &py["days"],
            &json!(
                got.days
                    .iter()
                    .map(|(d, row)| json!([d.format("%Y-%m-%d").to_string(), rows(row)]))
                    .collect::<Vec<_>>()
            ),
        );
        r.same_value("ERP NO VMS list", &py["missing"], &json!(got.missing));
        r.same_value("ERP vs VMS totals", &py["total"], &rows(&got.total));
        r.same_value("parcels counted as OTHER", &py["unknown_channel"], &json!(got.unknown));
        texts.push(erp_text(&got, &ecodes));
    } else if b.has("erp_error") && !b.text("erp_error")?.is_empty() {
        texts.push(not_updated("🏭 <b>ERP vs VMS</b>", &b.text("erp_error")?));
    }
    if b.has("texts") {
        let py: Vec<String> = b
            .get("texts")?
            .as_array()
            .context("texts")?
            .iter()
            .map(as_text)
            .collect();
        r.same_value("number of Telegram messages", &json!(py.len()), &json!(texts.len()));
        for (i, (p, rs)) in py.iter().zip(&texts).enumerate() {
            r.same_text(&format!("Telegram message {}", i + 1), p, rs);
        }
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(id: &str, channel: &str, account: &str) -> Listed {
        Listed {
            id: id.into(),
            channel: channel.into(),
            account: account.into(),
        }
    }

    #[test]
    fn new_accounts() {
        let listed = [
            l("45111", "Myntra PPMP", "a@x"),
            l("7", "Myntra PPMP 2", "A@X"),
            l("8", "MYNTRA TLPL", "b@x"),
            l("9", "Myntra Other", "c@x"),
            l("10", "Flipkart", "d@x"),
        ];
        let got = channels("", Some(&listed));
        assert_eq!(got.len(), 6);
        assert_eq!(got[4], ("8".into(), "8".into()));
        assert_eq!(got[5], ("9".into(), "9".into()));
        assert_eq!(
            channels("1:A, 2 : B ,bad", None),
            vec![("1".into(), "A".into()), ("2".into(), "B".into())]
        );
    }

    #[test]
    fn tables() {
        let t = table("Order", &[("TLPL".into(), (8, 1))], false);
        assert!(t.contains("TLPL      8     1  12.5%"));
        assert!(t.ends_with("Total     8     1  12.5%</pre>"));
    }
}
