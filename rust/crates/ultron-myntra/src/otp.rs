//! Myntra courier OTPs (Python `src/ultron/workings/myntra_otp/pipeline.py`): today's pickup and return codes per
//! warehouse, the rows they add to (or change in) the team's Daily OTP sheet, and the Telegram message.

use anyhow::Result;
use chrono::NaiveDateTime;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle};
use crate::compare::Report;

/// (warehouse code, trip label, [(courier, code or "-")]) in the order the portal gave them.
pub type Codes = (String, String, Vec<(String, Value)>);

fn account_name(code: &str) -> &str {
    match code {
        "TLPL" => "Myntra Main",
        "MMRJ" => "Myntra DBCC",
        "BOAT" => "Myntra FF X MUR CC",
        "EXIM" => "Myntra Exim",
        other => other,
    }
}

fn portal_name(code: &str) -> String {
    match code {
        "TLPL" => "Myntra_Main_TLPL".into(),
        "MMRJ" => "Myntra_DBCC_MMRJ".into(),
        "BOAT" => "Myntra_FF X MUR CC_BOAT".into(),
        "EXIM" => "Myntra_Exim".into(),
        other => format!("Myntra_{other}"),
    }
}

fn tag(courier: &str) -> &str {
    match courier {
        "MYE" => "EK",
        "MYS" => "FL",
        other => other,
    }
}

fn s(v: &Value) -> String {
    bundle::text(v).unwrap_or_else(|| "None".into())
}

/// A code that is not a code: None, "" or "-".
fn blank(v: &Value) -> bool {
    matches!(v, Value::Null) || matches!(v.as_str(), Some("" | "-"))
}

/// The new sheet rows and {sheet row number: new code} (Python `sheet_rows`); notes get the team rows left alone.
pub fn sheet_rows(
    rows: &[Codes],
    now: NaiveDateTime,
    existing: &[Vec<Value>],
    name: &str,
    notes: &mut Vec<String>,
) -> (Vec<Vec<String>>, Vec<(usize, String)>) {
    let grid: Vec<Vec<String>> = existing
        .iter()
        .map(|x| {
            let mut r: Vec<String> = x.iter().map(s).collect();
            r.resize(r.len().max(7), String::new());
            r.truncate(7);
            r
        })
        .collect();
    let day = now.format("%d-%m-%Y").to_string();
    let mut codes_today: Vec<String> = grid
        .iter()
        .filter(|r| r[0].trim() == day)
        .map(|r| r[3].trim().to_string())
        .collect();
    let (mut out, mut replace): (Vec<Vec<String>>, Vec<(usize, String)>) = (vec![], vec![]);
    for (code, label, codes) in rows {
        for (courier, otc) in codes {
            let otc_s = s(otc);
            if blank(otc) || codes_today.contains(&otc_s) {
                continue;
            }
            let base = portal_name(code);
            let (status, t) = (label.to_uppercase(), tag(courier));
            let portal = format!("{base}_{t}");
            let mine: Vec<usize> = grid
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r[0].trim() == day
                        && r[4].trim().to_uppercase() == status
                        && (r[1].trim() == portal || (r[1].trim() == base && r[6].trim() == t))
                })
                .map(|(i, _)| i)
                .collect();
            codes_today.push(otc_s.clone());
            if let Some(&i) = mine.last() {
                if grid[i][2].trim().is_empty() {
                    match replace.iter_mut().find(|(r, _)| *r == i + 1) {
                        Some(slot) => slot.1 = otc_s,
                        None => replace.push((i + 1, otc_s)),
                    }
                } else {
                    notes.push(format!(
                        "{portal} {status}: new code {otc_s}, the team's row has {} (left)",
                        grid[i][3]
                    ));
                }
                continue;
            }
            out.push(vec![
                day.clone(),
                portal,
                String::new(),
                otc_s,
                status,
                name.to_string(),
            ]);
        }
    }
    (out, replace)
}

/// The Telegram message (Python `message`).
pub fn message(rows: &[Codes], notes: &[String], now: NaiveDateTime) -> String {
    let mut out = vec![format!("🔐 <b>Myntra courier OTP · {}</b>", now.format("%d %b %Y"))];
    let mut last: Option<&str> = None;
    for (code, label, codes) in rows {
        if last != Some(code.as_str()) {
            out.push(String::new());
            out.push(format!("<b>{}</b> ({})", esc(code), esc(account_name(code))));
            last = Some(code);
        }
        let mut order: Vec<&(String, Value)> = codes.iter().collect();
        order.sort_by(|a, b| tag(&a.0).cmp(tag(&b.0)));
        let parts: Vec<String> = order
            .iter()
            .map(|(c, v)| {
                let shown = if v.as_str() == Some("-") {
                    "no trip".to_string()
                } else {
                    s(v)
                };
                esc(&format!("{}: {shown}", tag(c)))
            })
            .collect();
        out.push(format!("{label}: {}", parts.join(" | ")));
    }
    out.push(String::new());
    out.push("Pickup = forward pickup OTP, Return = return handover OTP".into());
    if !notes.is_empty() {
        out.push(String::new());
        out.extend(notes.iter().map(|n| format!("⚠️ {}", esc(n))));
    }
    out.join("\n")
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(s).collect())
        .unwrap_or_default()
}

/// The recorded codes.
pub fn codes_of(v: Option<&Value>) -> Vec<Codes> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| {
                    let pairs = r
                        .get(2)
                        .and_then(Value::as_array)
                        .map(|p| {
                            p.iter()
                                .map(|x| {
                                    (
                                        s(x.get(0).unwrap_or(&Value::Null)),
                                        x.get(1).cloned().unwrap_or(Value::Null),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    (
                        s(r.get(0).unwrap_or(&Value::Null)),
                        s(r.get(1).unwrap_or(&Value::Null)),
                        pairs,
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-otp");
    let rows = codes_of(b.get("rows"));
    let now = b.time("now")?;
    let retry = b.get("retry").and_then(Value::as_bool).unwrap_or(false);
    let mut notes = strings(b.get("notes_read"));
    let mut added: Option<usize> = None;
    let mut had_today = false;
    if let Some(existing) = b.get("existing").and_then(Value::as_array) {
        let grid: Vec<Vec<Value>> = existing
            .iter()
            .map(|r| r.as_array().cloned().unwrap_or_default())
            .collect();
        let day = now.format("%d-%m-%Y").to_string();
        had_today = grid.iter().any(|r| r.first().map(s).is_some_and(|c| c.trim() == day));
        let name = b.str("name").unwrap_or_else(|_| "Bhikan".into());
        let (new, replace) = sheet_rows(&rows, now, &grid, &name, &mut notes);
        rep.value(
            "sheet new rows",
            &json!(new),
            b.get("sheet_new").unwrap_or(&Value::Null),
        );
        let replace: Vec<Value> = replace.iter().map(|(r, c)| json!([r, c])).collect();
        rep.value(
            "sheet changed codes",
            &Value::Array(replace.clone()),
            b.get("sheet_replace").unwrap_or(&Value::Null),
        );
        if b.get("sheet_note").is_none() {
            added = Some(new.len() + replace.len());
        }
    }
    if let Some(note) = b.get("sheet_note") {
        notes.push(s(note));
    }
    let quiet = retry && added == Some(0) && had_today && !notes.iter().any(|n| n.ends_with("(left)"));
    rep.value("message sent", &json!(!quiet), b.get("sent").unwrap_or(&Value::Null));
    if !quiet {
        let mut text = message(&rows, &notes, now);
        if retry {
            text = text.replacen("</b>", " · 11:40 AM update</b>", 1);
        }
        rep.text(
            "telegram",
            &text,
            b.get("text").and_then(Value::as_str).unwrap_or_default(),
        );
    }
    Ok(rep)
}
