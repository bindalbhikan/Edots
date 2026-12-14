//! Myntra monthly payment (Python `src/ultron/workings/myntra_payment/pipeline.py`): what Myntra paid each seller
//! account in the month before, from the partner portal's payment history, as one Telegram message.

use anyhow::Result;
use chrono::{Datelike, Duration, NaiveDate};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle};
use crate::compare::Report;
use crate::pyfmt::rupees;

/// One account's month.
#[derive(Debug, Clone, PartialEq)]
pub struct Month {
    pub total: f64,
    pub prepaid: f64,
    pub postpaid: f64,
    pub other: f64,
    pub payouts: usize,
}

impl Month {
    pub fn to_value(&self) -> Value {
        json!({"total": self.total, "prepaid": self.prepaid, "postpaid": self.postpaid, "other": self.other,
               "payouts": self.payouts})
    }
}

/// The first and last day of the month before `today`.
pub fn last_month(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let end = today.with_day(1).unwrap_or(today) - Duration::days(1);
    (end.with_day(1).unwrap_or(end), end)
}

/// Python's `str(x or "")`.
fn or_empty(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        other => bundle::text(other).unwrap_or_default(),
    }
}

/// {total, prepaid, postpaid, other, payouts} of the payouts paid start..end, one per UTR (the last one seen wins,
/// in the place of the first).
pub fn month_total(payouts: &[Value], start: NaiveDate, end: NaiveDate) -> Result<Month> {
    let mut seen: Vec<(String, (String, f64))> = vec![];
    for p in payouts {
        let day_text = bundle::text(p.get("paymentDate").unwrap_or(&Value::Null)).unwrap_or_else(|| "None".into());
        let day = NaiveDate::parse_from_str(day_text.get(..10).unwrap_or(&day_text), "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("payment date {day_text:?} is not a date"))?;
        if !(start <= day && day <= end) {
            continue;
        }
        let utr = or_empty(p.get("utrNumber").unwrap_or(&Value::Null));
        let method = or_empty(p.get("paymentMethod").unwrap_or(&Value::Null)).to_lowercase();
        let amount = match p.get("amount") {
            None | Some(Value::Null) => 0.0,
            Some(v) => bundle::num(v).ok_or_else(|| anyhow::anyhow!("amount {v} is not a number"))?,
        };
        match seen.iter_mut().find(|(u, _)| *u == utr) {
            Some(slot) => slot.1 = (method, amount),
            None => seen.push((utr, (method, amount))),
        }
    }
    let sum = |f: &dyn Fn(&str) -> bool| seen.iter().filter(|(_, (m, _))| f(m)).fold(0.0, |s, (_, (_, a))| s + a);
    let pre = sum(&|m| m == "prepaid");
    let post = sum(&|m| m == "postpaid");
    let other = sum(&|m| m != "prepaid" && m != "postpaid");
    let r = |x: f64| crate::pyfmt::round(x, 2);
    Ok(Month {
        total: r(pre + post + other),
        prepaid: r(pre),
        postpaid: r(post),
        other: r(other),
        payouts: seen.len(),
    })
}

/// The Telegram message (Python `message`).
pub fn message(
    month: NaiveDate,
    rows: &[(String, Month)],
    failed: &[(String, String)],
    seller: &dyn Fn(&str) -> String,
) -> String {
    let mut lines = vec![
        format!("💰 <b>Myntra payment · {}</b>", month.format("%b %Y")),
        "<i>paid by Myntra in the month, per seller account</i>".to_string(),
        String::new(),
    ];
    for (acc, r) in rows {
        if r.payouts == 0 {
            lines.push(format!(
                "<b>{}</b> ({}): no payout in the month (read OK)",
                esc(acc),
                seller(acc)
            ));
            continue;
        }
        lines.push(format!(
            "<b>{}</b> ({}): <b>{}</b>",
            esc(acc),
            seller(acc),
            rupees(r.total)
        ));
        lines.push(format!(
            "   prepaid {} · postpaid {}{} · {} payouts",
            rupees(r.prepaid),
            rupees(r.postpaid),
            if r.other != 0.0 {
                format!(" · other {}", rupees(r.other))
            } else {
                String::new()
            },
            r.payouts
        ));
    }
    if !rows.is_empty() {
        let total = rows.iter().fold(0.0, |s, (_, r)| s + r.total);
        lines.push(String::new());
        lines.push(format!("<b>Total ({} accounts): {}</b>", rows.len(), rupees(total)));
    }
    if !failed.is_empty() {
        lines.push(String::new());
        lines.push("⚠️ <b>Not read (left out of the total)</b>".into());
        for (a, e) in failed {
            lines.push(format!(
                "• {}: {}",
                esc(a),
                esc(e).chars().take(160).collect::<String>()
            ));
        }
    }
    lines.join("\n")
}

fn pairs(v: Option<&Value>) -> Vec<(String, Value)> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some((
                        p.get(0)?.as_str()?.to_string(),
                        p.get(1).cloned().unwrap_or(Value::Null),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The shadow run: Rust's month per account and message against Python's.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-payment");
    let today = b.date("today")?;
    let (start, end) = last_month(today);
    rep.value(
        "month",
        &json!([start.format("%Y-%m-%d").to_string(), end.format("%Y-%m-%d").to_string()]),
        &json!([b.get("start"), b.get("end")]),
    );
    let sellers = pairs(b.get("sellers"));
    let seller = |acc: &str| {
        sellers
            .iter()
            .find(|(a, _)| a == acc)
            .and_then(|(_, s)| bundle::text(s))
            .unwrap_or_default()
    };
    let mut rows = vec![];
    for entry in b.get("payouts").and_then(Value::as_array).cloned().unwrap_or_default() {
        let acc = entry
            .get("account")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let list = entry
            .get("payouts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        match month_total(&list, start, end) {
            Ok(m) => rows.push((acc, m)),
            Err(e) => rep.error(format!("{acc}: {e:#}")),
        }
    }
    let mine: Vec<Value> = rows.iter().map(|(a, m)| json!([a, m.to_value()])).collect();
    rep.value("accounts", &Value::Array(mine), b.get("rows").unwrap_or(&Value::Null));
    let failed: Vec<(String, String)> = pairs(b.get("failed"))
        .into_iter()
        .map(|(a, e)| (a, bundle::text(&e).unwrap_or_default()))
        .collect();
    let text = message(start, &rows, &failed, &seller);
    rep.text(
        "telegram",
        &text,
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
    );
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_payout_per_utr() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("date");
        let p = vec![
            json!({"paymentDate": "2026-11-03", "utrNumber": "U1", "paymentMethod": "PREPAID", "amount": 100.5}),
            json!({"paymentDate": "2026-11-03T00:00:00", "utrNumber": "U1", "paymentMethod": "prepaid", "amount": 101}),
            json!({"paymentDate": "2026-11-30", "utrNumber": "U2", "paymentMethod": "postpaid", "amount": "20.25"}),
            json!({"paymentDate": "2026-12-01", "utrNumber": "U3", "paymentMethod": "postpaid", "amount": 7}),
        ];
        let (s, e) = last_month(d("2026-12-03"));
        assert_eq!((s, e), (d("2026-11-01"), d("2026-11-30")));
        let m = month_total(&p, s, e).expect("month");
        assert_eq!((m.total, m.prepaid, m.postpaid, m.payouts), (121.25, 101.0, 20.25, 2));
    }
}
