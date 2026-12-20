//! AJIO SPF (`ajio_spf/`): the claim rules (`claims.py`: which returns need a ticket today, the ones left to the
//! team, the ones coming up), the ticket text (`describe`), the Telegram summary and the dashboard's open returns.
//! Building the master (`master_engine.py`), the portal lookups and posting the tickets and replies stay Python's;
//! the shadow takes the master rows the rules read and the portal's answers from the Python run.

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use chrono::NaiveDate;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, py_float, py_float_of, py_round};

pub const DISPUTE: &str = "DELIVERY DISPUTE RETURNS";
pub const NOT_DELIVERED: &str = "NOT DELIVERED RETURNS";
const DELIVERED_STATUSES: [&str; 3] = ["RETURN_DELIVERED", "RETURN_PROCESSED", "CREDIT_NOTE_CREATED"];
pub const NO_PICKUP: [&str; 3] = ["NOT PICKED UP", "PICKUP CANCELLED", "PICKUP FAILED"];
pub const POD_RECEIVED: &str = "Return Received POD";
const CLOSED_TICKETS: [&str; 2] = ["RESOLVED", "CLOSED"];
pub const CN_NOTE: &str = "The credit note for this return has not been accepted.";

/// `claims.Rules`.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub dispute_after: i64,
    pub dispute_max: i64,
    pub transit_after: i64,
    pub transit_max: i64,
}

/// One master row: column name -> cell, as the Python run read it.
pub struct Row<'a> {
    cols: &'a BTreeMap<String, usize>,
    cells: &'a [Value],
}

impl<'a> Row<'a> {
    /// A row of `cells` read by the column names in `cols`.
    pub fn new(cols: &'a BTreeMap<String, usize>, cells: &'a [Value]) -> Self {
        Self { cols, cells }
    }
    pub fn get(&self, col: &str) -> &Value {
        self.cols
            .get(col)
            .and_then(|&i| self.cells.get(i))
            .unwrap_or(&Value::Null)
    }
    pub fn txt(&self, col: &str) -> String {
        txt(self.get(col))
    }
}

/// `claims.txt`: "" for None, a whole float without ".0", else `str(value).strip()`.
pub fn txt(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            if x.is_finite() && x.fract() == 0.0 {
                format!("{x:.0}")
            } else {
                py_float(x)
            }
        }
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => s.trim().to_string(),
        other => other.to_string(),
    }
}

/// `claims.amount`: `float(value)`, 0.0 when it is not a number.
pub fn amount(v: &Value) -> f64 {
    py_float_of(v).unwrap_or(0.0)
}

/// One number of a `strptime` field: 1 or 2 digits (`%d`, `%m`; " 5" too for `%d`) or exactly 4 (`%Y`).
fn field(text: &str, wide: bool, space_ok: bool) -> Option<u32> {
    if wide {
        return (text.len() == 4 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?;
    }
    let t = if space_ok {
        text.strip_prefix(' ').unwrap_or(text)
    } else {
        text
    };
    if t.is_empty() || t.len() > 2 || !t.bytes().all(|b| b.is_ascii_digit()) || (t.len() == 2 && text.len() == 3) {
        return None;
    }
    t.parse().ok()
}

/// `datetime.strptime(text, fmt)` for "%Y-%m-%d", "%d-%m-%Y" and "%d/%m/%Y".
fn strptime(text: &str, sep: char, year_first: bool) -> Option<NaiveDate> {
    let parts: Vec<&str> = text.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let (y, m, d) = if year_first {
        (
            field(parts[0], true, false)?,
            field(parts[1], false, false)?,
            field(parts[2], false, true)?,
        )
    } else {
        (
            field(parts[2], true, false)?,
            field(parts[1], false, false)?,
            field(parts[0], false, true)?,
        )
    };
    if y == 0 {
        return None; // Python's date has no year 0
    }
    NaiveDate::from_ymd_opt(y as i32, m, d)
}

/// `claims.as_date`: a date or time cell's day; text in one of three layouts (its first 10 characters).
pub fn as_date(v: &Value) -> Option<NaiveDate> {
    let Value::String(s) = v else {
        return None;
    };
    let head: String = s.trim().chars().take(10).collect();
    strptime(&head, '-', true)
        .or_else(|| strptime(&head, '-', false))
        .or_else(|| strptime(&head, '/', false))
}

pub fn is_received(r: &Row) -> bool {
    r.txt("OMSGURU STATUS").to_uppercase().contains("RECEIVED")
        || r.txt("MANUAL RETURN STATUS").to_uppercase() == "RETURN RECEIVED"
}

pub fn has_ticket(r: &Row) -> bool {
    !["", "#N/A", "NA", "-"].contains(&r.txt("TICKET ID").as_str())
}

pub fn delivered_on(r: &Row) -> Option<NaiveDate> {
    if let Some(d) = as_date(r.get("Return Delivered Date")) {
        return Some(d);
    }
    let delivered = r.txt("3PL Delivery Status").to_uppercase() == "RETURN DELIVERED"
        || DELIVERED_STATUSES.contains(&r.txt("Return Status").to_uppercase().as_str());
    if delivered {
        as_date(r.get("Delivery Challan Date"))
    } else {
        None
    }
}

pub fn not_picked(r: &Row) -> bool {
    NO_PICKUP.contains(&r.txt("COURIER PICKUP").as_str())
}

pub fn cn_accepted(r: &Row) -> bool {
    as_date(r.get("Credit Note Acceptance date")).is_some()
        || r.txt("Credit Note Posting Status").to_uppercase() == "POSTING_COMPLETED"
}

pub fn is_cancelled(r: &Row) -> bool {
    r.txt("3PL Delivery Status").to_uppercase().contains("CANCEL")
}

/// `claims.decide`: (sub issue type, reason, age) when the row needs a ticket now.
fn decide(r: &Row, today: NaiveDate, rules: Rules, accepted: bool) -> Option<(&'static str, String, i64)> {
    if is_received(r) || has_ticket(r) || not_picked(r) || r.txt("RETURN ORDER NUMBER").is_empty() {
        return None;
    }
    if cn_accepted(r) != accepted {
        return None;
    }
    if let Some(delivered) = delivered_on(r) {
        let age = (today - delivered).num_days();
        if rules.dispute_after <= age && age <= rules.dispute_max {
            let paid = if amount(r.get("G4 PAYMENT")) != 0.0 {
                " (G4 paid)"
            } else {
                ""
            };
            return Some((DISPUTE, format!("delivered {age} days ago, not received{paid}"), age));
        }
        return None;
    }
    if is_cancelled(r) {
        return None;
    }
    let age = (today - as_date(r.get("Return Created Date"))?).num_days();
    (rules.transit_after <= age && age <= rules.transit_max)
        .then(|| (NOT_DELIVERED, format!("in transit for {age} days"), age))
}

/// `claims.Candidate`: one per return order; `first` is the row of its first item.
pub struct Candidate {
    pub return_order: String,
    pub pob: String,
    pub sub: &'static str,
    pub reason: String,
    pub age: i64,
    pub rows: Vec<usize>,
}

impl Candidate {
    pub fn to_json(&self) -> Value {
        json!([
            self.return_order,
            self.pob,
            self.sub,
            self.reason,
            self.age,
            self.rows.len()
        ])
    }
}

/// `claims.candidates`, oldest first.
pub fn candidates(rows: &[Row], today: NaiveDate, rules: Rules, accepted: bool) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        let Some((sub, reason, age)) = decide(r, today, rules, accepted) else {
            continue;
        };
        let rt = r.txt("RETURN ORDER NUMBER");
        match at.get(&rt) {
            Some(&k) => found[k].rows.push(i),
            None => {
                at.insert(rt.clone(), found.len());
                found.push(Candidate {
                    return_order: rt,
                    pob: r.txt("POB ID"),
                    sub,
                    reason,
                    age,
                    rows: vec![i],
                });
            }
        }
    }
    found.sort_by(|a, b| (-a.age, &a.return_order).cmp(&(-b.age, &b.return_order)));
    found
}

/// `claims.upcoming`: {"dispute", "transit", "missed_dispute"} counts.
pub fn upcoming(rows: &[Row], today: NaiveDate, rules: Rules) -> BTreeMap<&'static str, i64> {
    let mut soon = BTreeMap::from([("dispute", 0), ("transit", 0), ("missed_dispute", 0)]);
    for r in rows {
        if is_received(r) || has_ticket(r) || not_picked(r) {
            continue;
        }
        if let Some(delivered) = delivered_on(r) {
            let age = (today - delivered).num_days();
            if rules.dispute_after - 2 <= age && age < rules.dispute_after {
                *soon.entry("dispute").or_default() += 1;
            } else if age > rules.dispute_max {
                *soon.entry("missed_dispute").or_default() += 1;
            }
            continue;
        }
        if let Some(created) = as_date(r.get("Return Created Date")) {
            let age = (today - created).num_days();
            if !is_cancelled(r) && rules.transit_after - 7 <= age && age < rules.transit_after {
                *soon.entry("transit").or_default() += 1;
            }
        }
    }
    soon
}

fn day(v: &Value) -> String {
    as_date(v).map(|d| d.format("%d-%m-%Y").to_string()).unwrap_or_default()
}

/// `pipeline.describe`: the ticket's description.
pub fn describe(c: &Candidate, rows: &[Row]) -> String {
    let r = &rows[c.rows[0]];
    let (rt, awb, carrier) = (
        r.txt("RETURN ORDER NUMBER"),
        r.txt("Return AWB No"),
        r.txt("Return Carrier Name"),
    );
    if c.sub == DISPUTE {
        let mut on = day(r.get("Return Delivered Date"));
        if on.is_empty() {
            on = day(r.get("Delivery Challan Date"));
        }
        if on.is_empty() {
            on = "the portal".into();
        }
        let mut text = format!(
            "Return {rt} (AWB {awb}, {carrier}) is marked delivered on {on}, but the shipment has not been received at \
             our warehouse - there is no inward / GRN entry for it."
        );
        if amount(r.get("IC REVERSE")) != 0.0 {
            text.push_str(" The invoice payment was later reversed.");
        }
        return format!("{text} {CN_NOTE} Kindly share the POD or reimburse the invoice amount under SPF.");
    }
    format!(
        "Return {rt} (AWB {awb}, {carrier}) was created on {} and has still not been received at our warehouse. \
         {CN_NOTE} Kindly check and refund the invoice amount under SPF.",
        day(r.get("Return Created Date"))
    )
}

/// `pipeline.pod_tickets`: (return order, ticket, ticket status) of POD returns whose ticket is still open.
fn pod_tickets(rows: &[Row]) -> Vec<(String, String, String)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in rows {
        let rt = r.txt("RETURN ORDER NUMBER");
        let status = r.txt("STATUS");
        if r.txt("OMSGURU STATUS") == POD_RECEIVED
            && has_ticket(r)
            && !CLOSED_TICKETS.contains(&status.to_uppercase().as_str())
            && !seen.contains(&rt)
        {
            seen.insert(rt.clone());
            out.push((rt, r.txt("TICKET ID"), status));
        }
    }
    out
}

/// Python's `str.title()`.
pub fn py_title(s: &str) -> String {
    let mut out = String::new();
    let mut prev_cased = false;
    for ch in s.chars() {
        if prev_cased {
            out.extend(ch.to_lowercase());
        } else {
            out.extend(ch.to_uppercase());
        }
        prev_cased = ch.is_alphabetic();
    }
    out
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => crate::shadow_kit::py_str(other),
    }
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

pub fn posted(r: &Value) -> bool {
    r["result"].as_str().unwrap_or("").starts_with("created")
}

pub fn kind_name(t: &str) -> Option<&'static str> {
    match t {
        DISPUTE => Some("Dispute"),
        NOT_DELIVERED => Some("Not delivered"),
        _ => None,
    }
}

/// What `pipeline.summary` reads besides the rows.
pub struct SummaryInput<'a> {
    pub raised: &'a [Value],
    pub replies: &'a [Value],
    pub soon: &'a BTreeMap<&'static str, i64>,
    pub ctx: &'a Value,
    pub manual: &'a [Candidate],
    pub dry: bool,
    pub today: NaiveDate,
    pub dispute_max: i64,
}

/// `pipeline.summary`: the Telegram message.
pub fn summary(rows: &[Row], s: &SummaryInput) -> String {
    let pending = rows.iter().filter(|r| !is_received(r)).count();
    let ok_raise: Vec<&Value> = s
        .raised
        .iter()
        .filter(|r| posted(r) || r["result"].as_str() == Some("dry-run"))
        .collect();
    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    for r in &ok_raise {
        *by_type.entry(as_text(&r["type"])).or_default() += 1;
    }
    let sent: Vec<&Value> = s
        .replies
        .iter()
        .filter(|r| matches!(r["result"].as_str(), Some("sent" | "dry-run")))
        .collect();
    let mut lines = vec![format!("🧾 <b>AJIO SPF · {}</b>", s.today.format("%d %b %Y"))];
    if truthy(&s.ctx["disputes_only"]) {
        lines.push(format!(
            "<i>Master + delivery disputes due (day 6) — replies and transit tickets on Wed + Sat</i>{}",
            if s.dry { " · 🧪 dry run" } else { "" }
        ));
    } else if truthy(&s.ctx["master_only"]) {
        lines.push("<i>Master update — tickets and replies run on Wed + Sat</i>".into());
    } else if s.dry {
        lines.push("🧪 <i>Dry run — nothing posted</i>".into());
    }
    let types = if by_type.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = by_type
            .iter()
            .map(|(k, v)| {
                format!(
                    "{} {v}",
                    kind_name(k).map(str::to_string).unwrap_or_else(|| py_title(k))
                )
            })
            .collect();
        format!(" ({})", parts.join(", "))
    };
    let reopen = if sent.is_empty() {
        String::new()
    } else {
        format!(" · re-open {}", sent.iter().filter(|r| truthy(&r["reopen"])).count())
    };
    lines.extend([
        String::new(),
        format!("📦 Returns {}", rows.len()),
        format!("✅ Received {} · ⏳ Open {pending}", rows.len() - pending),
        format!(
            "🎫 Tickets {}: <b>{}</b>{types}",
            if s.dry { "to raise" } else { "raised" },
            ok_raise.len()
        ),
        format!(
            "💬 Replies {}: <b>{}</b>{reopen}",
            if s.dry { "drafted" } else { "sent" },
            sent.len()
        ),
        format!(
            "🔜 Coming: dispute {} · transit {}",
            s.soon["dispute"], s.soon["transit"]
        ),
    ]);
    let pk = &s.ctx["pickup"];
    if truthy(pk) {
        let n = |k: &str| pk.get(k).map(crate::shadow_kit::py_str).unwrap_or_else(|| "0".into());
        lines.extend([
            String::new(),
            "🚚 <b>Courier pickup</b> (open returns)".into(),
            format!("   picked {} · not picked {}", n("PICKED UP"), n("NOT PICKED UP")),
            format!("   cancelled {} · failed {}", n("PICKUP CANCELLED"), n("PICKUP FAILED")),
            format!("   no tracking {}", n("NO TRACKING")),
        ]);
    } else if truthy(&s.ctx["pickup_error"]) {
        lines.push(format!(
            "🚚 Pickup check failed: {}",
            cut(&esc(&as_text(&s.ctx["pickup_error"])), 120)
        ));
    }
    if s.soon["missed_dispute"] != 0 {
        lines.push(format!(
            "⌛ Too old for a ticket (>{} days): {}",
            s.dispute_max, s.soon["missed_dispute"]
        ));
    }
    let pod_open = pod_tickets(rows);
    if !pod_open.is_empty() {
        lines.extend([
            String::new(),
            format!(
                "📬 <b>Parcel came back (POD), ticket still open</b>: {}",
                pod_open.len()
            ),
            "<i>book it in OMS / ERP and get the ticket closed - the bot no longer answers it</i>".into(),
        ]);
        lines.extend(
            pod_open
                .iter()
                .take(15)
                .map(|(rt, t, st)| format!("• {} · {} <i>{}</i>", esc(rt), esc(t), esc(st))),
        );
        if pod_open.len() > 15 {
            lines.push(format!(
                "… +{} more (OMSGURU STATUS = {POD_RECEIVED})",
                pod_open.len() - 15
            ));
        }
    }
    if !s.manual.is_empty() {
        lines.extend([
            String::new(),
            format!(
                "✋ <b>Claim by hand</b> (credit note accepted, bot leaves these): {}",
                s.manual.len()
            ),
        ]);
        lines.extend(
            s.manual
                .iter()
                .take(10)
                .map(|c| format!("• {} <i>{}</i>", esc(&c.return_order), esc(&c.reason))),
        );
        if s.manual.len() > 10 {
            lines.push(format!(
                "… +{} more (CLAIM STATUS = MANUAL CLAIM on the master)",
                s.manual.len() - 10
            ));
        }
    }
    let other = s
        .raised
        .iter()
        .filter(|r| !(posted(r) && r["result"].as_str() == Some("created")) && r["result"].as_str() != Some("dry-run"))
        .count();
    if other > 0 {
        lines.push(format!("↪️ Skipped / failed: {other}"));
    }
    if !ok_raise.is_empty() {
        lines.push(String::new());
    }
    for r in ok_raise.iter().take(10) {
        let t = as_text(&r["type"]);
        let kind = kind_name(&t).map(str::to_string).unwrap_or_else(|| esc(&py_title(&t)));
        let amt = py_float_of(&r["amount"]).unwrap_or(f64::NAN);
        lines.push(format!(
            "• <b>{}</b> {kind} ₹{}",
            esc(&as_text(&r["return_order"])),
            fixed0(amt)
        ));
        lines.push(format!("   <i>{}</i>", esc(&as_text(&r["reason"]))));
    }
    if ok_raise.len() > 10 {
        lines.push(format!("… +{} more in the file", ok_raise.len() - 10));
    }
    let errors = s.ctx["errors"].as_array().cloned().unwrap_or_default();
    if !errors.is_empty() {
        lines.extend([String::new(), "⚠️ <b>Errors</b> (raising and replies paused):".into()]);
        lines.extend(errors.iter().map(|e| format!("• {}", cut(&esc(&as_text(e)), 160))));
    }
    if let Some(url) = s.ctx["drive_url"].as_str() {
        lines.extend([String::new(), format!("📄 <a href=\"{url}\">Open AJIO MASTER</a>")]);
    }
    lines.join("\n")
}

/// Python's `f"{x:.0f}"`.
fn fixed0(x: f64) -> String {
    if x.is_nan() {
        "nan".into()
    } else if x.is_infinite() {
        if x > 0.0 { "inf" } else { "-inf" }.into()
    } else {
        let s = format!("{x:.0}");
        if s == "-0" { "-0".into() } else { s }
    }
}

/// `pipeline.dashboard_data`'s open returns: counts, open returns by age (count and value), those with a ticket.
pub fn dashboard(rows: &[Row], today: NaiveDate) -> Value {
    let names = ["0-30", "31-60", "61-90", "90+"];
    let mut ages = [(0i64, 0.0f64); 4];
    let mut with_ticket = 0;
    for r in rows {
        if is_received(r) || is_cancelled(r) {
            continue;
        }
        let Some(created) = as_date(r.get("Return Created Date")) else {
            continue;
        };
        let age = (today - created).num_days();
        let k = if age <= 30 {
            0
        } else if age <= 60 {
            1
        } else if age <= 90 {
            2
        } else {
            3
        };
        ages[k].0 += 1;
        ages[k].1 += amount(r.get("FWD B2B Invoice Amt"));
        with_ticket += i64::from(has_ticket(r));
    }
    let pending = rows.iter().filter(|r| !is_received(r)).count();
    let by_age: Vec<Value> = names
        .iter()
        .zip(ages)
        .map(|(n, (c, v))| json!({"age": n, "count": c, "value": py_round(v, 0) as i64}))
        .collect();
    json!({"returns": rows.len(), "received": rows.len() - pending, "open": pending, "open_by_age": by_age,
           "open_with_ticket": with_ticket})
}

/// The run's bundle against these rules.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("ajio-spf");
    let cols: BTreeMap<String, usize> = b
        .value("columns")
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, c)| c.as_str().map(|c| (c.to_string(), i)))
        .collect();
    let cells: Vec<Vec<Value>> = b
        .value("rows")
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row.as_array().cloned().unwrap_or_default())
        .collect();
    let rows: Vec<Row> = cells.iter().map(|c| Row { cols: &cols, cells: c }).collect();
    let today = b.date("today")?;
    let rule = |i: usize| b.value("rules").get(i).and_then(Value::as_i64).unwrap_or(0);
    let rules = Rules {
        dispute_after: rule(0),
        dispute_max: rule(1),
        transit_after: rule(2),
        transit_max: rule(3),
    };

    let cands = candidates(&rows, today, rules, false);
    let as_json = |c: &[Candidate]| Value::Array(c.iter().map(Candidate::to_json).collect());
    r.same_value("returns to claim", b.value("candidates"), &as_json(&cands));
    let texts: Vec<Value> = cands.iter().map(|c| json!(describe(c, &rows))).collect();
    r.same_value("ticket descriptions", b.value("descriptions"), &Value::Array(texts));
    let manual = candidates(&rows, today, rules, true);
    r.same_value("claims left to the team", b.value("manual"), &as_json(&manual));
    let soon = upcoming(&rows, today, rules);
    r.same_value("coming up", b.value("soon"), &json!(soon));

    if b.has("text") {
        let max = b
            .value("env")
            .get("DISPUTE_MAX_DAYS")
            .and_then(Value::as_str)
            .unwrap_or("");
        let dispute_max = crate::reports_batch::num(&json!({"x": max}), "x", 365);
        let input = SummaryInput {
            raised: b.value("raised").as_array().map(Vec::as_slice).unwrap_or(&[]),
            replies: b.value("replies").as_array().map(Vec::as_slice).unwrap_or(&[]),
            soon: &soon,
            ctx: b.value("ctx"),
            manual: &manual,
            dry: b.value("act_dry").as_bool().unwrap_or(true),
            today,
            dispute_max,
        };
        r.same_text("telegram text", &b.text("text")?, &summary(&rows, &input));
        r.same_value("dashboard open returns", b.value("dashboard"), &dashboard(&rows, today));
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(y, m, day)
    }

    #[test]
    fn dates_read_like_strptime() {
        assert_eq!(as_date(&json!("2026-10-05")), d(2026, 10, 5));
        assert_eq!(as_date(&json!("2026-10-05 10:30:00.000000")), d(2026, 10, 5));
        assert_eq!(as_date(&json!("5-10-2026")), d(2026, 10, 5));
        assert_eq!(as_date(&json!(" 05/10/2026 ")), d(2026, 10, 5));
        assert_eq!(as_date(&json!("5/10/2026 10:00")), None);
        assert_eq!(as_date(&json!("2026-02-30")), None);
        assert_eq!(as_date(&json!(45000)), None);
    }

    #[test]
    fn text_of_cells() {
        assert_eq!(txt(&json!(12.0)), "12");
        assert_eq!(txt(&json!(12.5)), "12.5");
        assert_eq!(txt(&json!(" a ")), "a");
        assert_eq!(py_title("3pl delivery"), "3Pl Delivery");
    }
}
