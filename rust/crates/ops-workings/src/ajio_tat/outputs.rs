//! What the AJIO TAT run sends besides the TAT report (Python `pipeline.py`): the courier scorecard, the
//! dashboard's numbers, the pickup pending message as Telegram report blocks, the courier pickup tickets (their
//! texts, attachment and Telegram report), which orders each ticket already names, when a ticket is due a
//! follow-up, and the AJIO pickup form's responses.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeDelta, Timelike};
use ops_core::telegram::esc;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::reports::short_courier;
use super::rules::{Dt, PICKED, Row, awaiting_pickup, day_start, fmt_time, pickup_pending, sort_nulls_last, trunc_day};
use crate::stock_out::Block;

/// Python's `round` of a float: half to even.
pub fn py_round(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        let t = x.trunc();
        if (t as i64) % 2 == 0 { t as i64 } else { r as i64 }
    } else {
        r as i64
    }
}

/// `datetime.isoformat()`: microseconds only when there are any.
pub fn iso(t: Dt) -> String {
    if t.nanosecond() == 0 {
        t.format("%Y-%m-%dT%H:%M:%S").to_string()
    } else {
        t.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
    }
}

fn py_text(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "None".into())
}

// ------------------------------------------------------------------ courier scorecard

/// The scorecard's settings (Python `num(...)` with its defaults).
#[derive(Clone, Copy, Debug)]
pub struct ScoreRules {
    pub days: i64,
    pub alert_pct: f64,
    pub alert_days: usize,
}

impl Default for ScoreRules {
    fn default() -> Self {
        Self {
            days: 7,
            alert_pct: 70.0,
            alert_days: 3,
        }
    }
}

/// `{x:.0f}` of Python: half to even.
fn f0(x: f64) -> String {
    format!("{}", py_round(x))
}

/// `courier_scorecard` without the model's take: (the Telegram text, the plain text the model reads); ("", "") when
/// no order falls in the days.
pub fn courier_scorecard(rows: &[Row], now: Dt, s: ScoreRules) -> (String, String) {
    let yday = day_start(now.date()) - TimeDelta::days(2);
    let first = yday - TimeDelta::days(s.days - 1);
    let live: Vec<(&Row, Dt)> = rows
        .iter()
        .filter(|r| r.pickup_status.as_deref() != Some("Cancelled"))
        .filter_map(|r| r.order_time.map(|t| (r, trunc_day(t))))
        .filter(|(_, d)| *d >= first && *d <= yday)
        .collect();
    if live.is_empty() {
        return (String::new(), String::new());
    }
    let on = |r: &Row| r.pickup_status.as_deref() == Some("On Time");
    let late = |r: &Row| r.pickup_status.as_deref() == Some("Late") || pickup_pending(r, now);
    let pct = |g: &[&(&Row, Dt)]| -> Option<i64> {
        let o = g.iter().filter(|(r, _)| on(r)).count();
        let l = g.iter().filter(|(r, _)| late(r)).count();
        (o + l > 0).then(|| py_round(100.0 * o as f64 / (o + l) as f64))
    };
    let shown = |p: Option<i64>| p.map_or("-".to_string(), |p| format!("{p}%"));
    let name = |r: &Row| short_courier(Some(r.courier.as_deref().unwrap_or("UNKNOWN")));
    let mut names: Vec<String> = live.iter().map(|(r, _)| name(r)).collect();
    names.sort();
    names.dedup();
    let mut groups: Vec<(String, Vec<&(&Row, Dt)>)> = names
        .into_iter()
        .map(|c| {
            let g: Vec<&(&Row, Dt)> = live.iter().filter(|(r, _)| name(r) == c).collect();
            (c, g)
        })
        .collect();
    groups.sort_by_key(|(_, g)| std::cmp::Reverse(g.len()));
    let days: Vec<Dt> = (0..=(yday - first).num_days())
        .map(|i| first + TimeDelta::days(i))
        .collect();
    let (mut table_rows, mut alerts) = (Vec::new(), Vec::new());
    for (courier, g) in &groups {
        let on_day = |d: Dt| -> Vec<&(&Row, Dt)> { g.iter().filter(|(_, x)| *x == d).copied().collect() };
        let y = pct(&on_day(yday));
        let short: String = courier.chars().take(7).collect();
        table_rows.push(format!(
            "{short:<7}{:>5}{:>5}{:>5}{:>6}",
            g.len(),
            g.iter().filter(|(r, _)| late(r)).count(),
            shown(pct(g)),
            shown(y)
        ));
        let mut streak = Vec::new();
        for d in days.iter().rev() {
            let gd = on_day(*d);
            match pct(&gd) {
                Some(p) if gd.len() >= 5 && (p as f64) < s.alert_pct => streak.push(p),
                _ => break,
            }
        }
        if streak.len() >= s.alert_days {
            alerts.push(format!(
                "\u{26a0}\u{fe0f} {courier}: pickup on time under {}% for {} days in a row ({})",
                f0(s.alert_pct),
                streak.len(),
                streak
                    .iter()
                    .rev()
                    .map(|p| format!("{p}%"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let all: Vec<&(&Row, Dt)> = live.iter().collect();
    let mut table = vec![format!(
        "{:<7}{:>5}{:>5}{:>5}{:>6}",
        "Courier",
        "Ord",
        "Late",
        "OnT%",
        yday.format("%d%b").to_string()
    )];
    table.extend(table_rows);
    table.push(format!(
        "{:<7}{:>5}{:>5}{:>5}",
        "Total",
        live.len(),
        live.iter().filter(|(r, _)| late(r)).count(),
        shown(pct(&all))
    ));
    let bad: Vec<&&(&Row, Dt)> = all
        .iter()
        .filter(|(r, d)| *d == yday && r.tat_result.as_deref() == Some("NOT CORRECT"))
        .collect();
    let ours = bad
        .iter()
        .filter(|(r, _)| r.process_status.as_deref() != Some("On Time"))
        .count();
    let day = yday.format("%d %b");
    let mut lines = vec![
        format!(
            "\u{1f69a} <b>AJIO Courier Pickup \u{b7} {} - {day}</b>",
            first.format("%d %b")
        ),
        "<i>order days whose deadlines have all passed</i>".to_string(),
        format!("<pre>{}</pre>", esc(&table.join("\n"))),
        format!(
            "NOT CORRECT on {day}: <b>{}</b> \u{b7} our side (processing late) {ours} \u{b7} courier side (pickup late) {}",
            bad.len(),
            bad.len() - ours
        ),
    ];
    lines.extend(alerts.iter().cloned());
    lines.push(
        "<i>Late = picked after the deadline or still waiting past it; OnT% = on time / (on time + late); picked with \
         no time known is left out</i>"
            .into(),
    );
    let plain = format!(
        "{}\nNOT CORRECT on {day}: {}, ours {ours}, courier {}\n{}",
        table.join("\n"),
        bad.len(),
        bad.len() - ours,
        alerts.join("\n")
    );
    (lines.join("\n"), plain)
}

// ------------------------------------------------------------------ dashboard

/// `dashboard_data`: day-wise TAT for the last 45 order days, the month's courier table and every AWB still waiting
/// for pickup (without `lookup_errors`, which the run adds).
pub fn dashboard_data(rows: &[Row], now: Dt, today: NaiveDate, track_days: i64) -> Value {
    let today = day_start(today);
    let live: Vec<(&Row, Option<Dt>)> = rows
        .iter()
        .filter(|r| r.pickup_status.as_deref() != Some("Cancelled"))
        .map(|r| (r, r.order_time.map(trunc_day)))
        .collect();
    let picked = |r: &Row| r.pickup_status.as_deref().is_some_and(|s| PICKED.contains(&s));
    let not_proc = |r: &Row| r.process_status.as_deref() == Some("Not Processed");
    let is = |v: &Option<String>, t: &str| v.as_deref() == Some(t);
    let mut by_day: BTreeMap<Dt, [i64; 10]> = BTreeMap::new();
    for (r, d) in &live {
        let Some(d) = d.filter(|d| *d >= today - TimeDelta::days(44)) else {
            continue;
        };
        let e = by_day.entry(d).or_default();
        let add = [
            true,
            is(&r.process_status, "On Time"),
            is(&r.process_status, "Late"),
            is(&r.process_status, "Not Processed"),
            picked(r),
            pickup_pending(r, now),
            is(&r.tat_result, "CORRECT"),
            is(&r.tat_result, "NOT CORRECT"),
            is(&r.tat_result, "PENDING"),
            // packed late by us; the other NOT CORRECT ones are the courier's pickup (as in the scorecard)
            is(&r.tat_result, "NOT CORRECT") && !is(&r.process_status, "On Time"),
        ];
        for (slot, yes) in e.iter_mut().zip(add) {
            *slot += i64::from(yes);
        }
    }
    let keys = [
        "orders",
        "on_time",
        "late",
        "not_processed",
        "picked",
        "pickup_overdue",
        "correct",
        "not_correct",
        "pending",
        "ours",
    ];
    let days: Vec<Value> = by_day
        .iter()
        .map(|(d, n)| {
            let mut m = Map::new();
            m.insert("date".into(), json!(d.format("%Y-%m-%d").to_string()));
            for (k, v) in keys.iter().zip(n) {
                m.insert((*k).into(), json!(v));
            }
            Value::Object(m)
        })
        .collect();
    let month = day_start(today.date().with_day(1).unwrap_or(today.date()));
    let mut by_courier: BTreeMap<String, [i64; 5]> = BTreeMap::new();
    for (r, d) in &live {
        if !d.is_some_and(|d| d >= month) {
            continue;
        }
        let c = r.courier.clone().unwrap_or_else(|| "UNKNOWN".into());
        let over = pickup_pending(r, now);
        let e = by_courier.entry(c).or_default();
        let add = [true, picked(r), over, !picked(r) && !not_proc(r) && !over, not_proc(r)];
        for (slot, yes) in e.iter_mut().zip(add) {
            *slot += i64::from(yes);
        }
    }
    let couriers: Vec<Value> = by_courier
        .iter()
        .map(|(c, n)| {
            json!({"courier": short_courier(Some(c)), "orders": n[0], "done": n[1], "pend": n[2], "due": n[3],
                   "proc": n[4]})
        })
        .collect();
    let since = today - TimeDelta::days(track_days);
    let mut pend: Vec<Row> = rows
        .iter()
        .filter(|r| awaiting_pickup(r) && r.order_time.is_some_and(|t| t >= since))
        .cloned()
        .collect();
    sort_nulls_last(&mut pend, |r| r.order_time);
    let pickup: Vec<Value> = pend
        .iter()
        .take(500)
        .map(|r| {
            json!({"awb": py_text(&r.awb), "courier": short_courier(r.courier.as_deref()),
                   "over": r.dispatch_deadline.is_some_and(|d| d < now),
                   "order_time": r.order_time.map(iso), "ready": r.rts_time.map(iso)})
        })
        .collect();
    json!({"at": iso(now), "days": days, "couriers": couriers, "pickup_pending": pickup})
}

// ------------------------------------------------------------------ pickup pending message

/// `pickup_pending_report` as report blocks (its AWB table inline when it fits, every AWB in the Excel); empty when
/// nothing waits.
pub fn pickup_pending_blocks(rows: &[Row], now: Dt, track_days: i64, pob: &str) -> Vec<Block> {
    let since = day_start(now.date()) - TimeDelta::days(track_days);
    let mut pend: Vec<Row> = rows
        .iter()
        .filter(|r| awaiting_pickup(r) && r.order_time.is_some_and(|t| t >= since))
        .cloned()
        .collect();
    if pend.is_empty() {
        return Vec::new();
    }
    let over = |r: &Row| r.dispatch_deadline.is_some_and(|d| d < now);
    sort_nulls_last(&mut pend, |r| r.rts_time);
    sort_nulls_last(&mut pend, |r| r.courier.clone());
    pend.sort_by_key(|r| !over(r));
    let n = pend.len();
    let n_over = pend.iter().filter(|r| over(r)).count();
    let table: Vec<String> = pend
        .iter()
        .map(|r| {
            let awb: String = py_text(&r.awb).chars().take(15).collect();
            let c: String = short_courier(r.courier.as_deref()).chars().take(7).collect();
            format!("{awb:<15} {c:<7} {}", if over(r) { "Over" } else { "Due" })
        })
        .collect();
    let text = |v: &Option<String>| v.clone().unwrap_or_default();
    let time = |v: Option<Dt>| v.map_or(Value::Null, |t| json!(fmt_time(t)));
    let excel: Vec<Map<String, Value>> = pend
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("AWB".into(), json!(text(&r.awb)));
            m.insert("Courier".into(), json!(text(&r.courier)));
            m.insert("TAT".into(), json!(if over(r) { "Over" } else { "Due" }));
            m.insert("Order ID".into(), json!(text(&r.order_id)));
            m.insert("Order Time".into(), time(r.order_time));
            m.insert("Ready (RTS)".into(), time(r.rts_time));
            m.insert("Pickup Deadline".into(), time(r.dispatch_deadline));
            m.insert("Pickup Ticket".into(), json!(text(&r.pickup_ticket)));
            m
        })
        .collect();
    let n_ticket = excel
        .iter()
        .filter(|m| m["Pickup Ticket"].as_str().is_some_and(|t| !t.is_empty()))
        .count();
    vec![
        Block::Text(format!("\u{1f4ee} <b>Pickup Pending \u{b7} {n} AWB</b>")),
        Block::Text(format!(
            "\u{1f534} Over (TAT passed) {n_over} \u{b7} \u{1f7e1} Due {} \u{b7} \u{1f3ab} AJIO ticket {n_ticket}",
            n - n_over
        )),
        Block::Text(String::new()),
        Block::Text(format!("<b>Subject:</b> Pickup Pending - POB ID {pob} - {n} shipments")),
        Block::Text(String::new()),
        Block::Text("Dear Team,".into()),
        Block::Text(
            "Below shipments are packed and ready, but pickup is still pending. Kindly arrange the pickup today on \
             priority."
                .into(),
        ),
        Block::Text(format!("POB ID: {pob}")),
        Block::Listing {
            title: String::new(),
            lines: vec![format!(
                "<pre>{}</pre>",
                esc(&format!("{:<15} {:<7} TAT\n{}", "AWB", "Courier", table.join("\n")))
            )],
            rows: excel,
            sheet: "Pickup pending".into(),
        },
        Block::Text("Regards,".into()),
        Block::Text("Bindal Exports".into()),
    ]
}

// ------------------------------------------------------------------ pickup tickets

pub static ORDER_IN_TICKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Order ID (\d+)").expect("regex"));

/// Python `str()` of a JSON value: null "None", a text as is.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        other => other.to_string(),
    }
}

/// `str(x or "")`: a missing, null or empty value is "".
fn or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(false)) => String::new(),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => String::new(),
        Some(other) => py_str(other),
    }
}

/// The pickup tickets listed (`subCategory` PICKUP NOT DONE) and which of them are courier tickets (their orders
/// are only in their details): (pickup tickets, courier ticket ids).
pub fn pickup_tickets(tickets: &[Value], sub_category: &str) -> (Vec<Value>, Vec<String>) {
    let pickup: Vec<Value> = tickets
        .iter()
        .filter(|t| or_empty(t.get("subCategory")).to_uppercase() == sub_category)
        .cloned()
        .collect();
    let courier = pickup
        .iter()
        .filter(|t| !or_empty(t.get("subject")).starts_with("PICKUP NOT DONE | Order "))
        .map(|t| py_str(&t["ticketId"]))
        .collect();
    (pickup, courier)
}

/// `pickup_ticket_ids`' answer: order id -> its pickup ticket ids, oldest ticket first. `details`: the courier
/// tickets' details by id.
pub fn ticket_ids(pickup: &[Value], details: &HashMap<String, Value>) -> Vec<(String, Vec<String>)> {
    let mut sorted: Vec<&Value> = pickup.iter().collect();
    sorted.sort_by_key(|t| py_str(t.get("createdDate").unwrap_or(&Value::Null)));
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for t in sorted {
        let tid = py_str(&t["ticketId"]);
        let orders: Vec<String> = match details.get(&tid) {
            Some(d) => ORDER_IN_TICKET
                .captures_iter(&or_empty(d.get("description")))
                .map(|c| c[1].to_string())
                .collect(),
            None => vec![or_empty(t.get("orderId")).trim().to_string()],
        };
        for oid in orders.into_iter().filter(|o| !o.is_empty()) {
            match out.iter_mut().find(|(k, _)| *k == oid) {
                Some((_, v)) => {
                    if !v.contains(&tid) {
                        v.push(tid.clone());
                    }
                }
                None => out.push((oid, vec![tid.clone()])),
            }
        }
    }
    out
}

/// `fromisoformat(str(v)[:26].replace("Z", "+00:00"))` with the zone dropped.
pub fn ticket_time(v: &Value) -> Option<Dt> {
    let s: String = py_str(v).chars().take(26).collect();
    let s = s.replace('Z', "+00:00");
    let base = match s.find(['+']).or_else(|| s.rfind('-').filter(|&i| i > 10)) {
        Some(i) if i > 10 => &s[..i],
        _ => s.as_str(),
    };
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(t) = NaiveDateTime::parse_from_str(base, f) {
            return Some(t);
        }
    }
    NaiveDate::parse_from_str(base, "%Y-%m-%d").ok().map(day_start)
}

/// `due_followup`: our last word on the ticket (its creation, or our last comment) is `hours` old or more.
pub fn due_followup(ticket: &Value, seller_id: &str, now: Dt, hours: i64) -> bool {
    let mut times: Vec<Dt> = ticket
        .get("comments")
        .and_then(Value::as_array)
        .map(|cs| {
            cs.iter()
                .filter(|c| {
                    or_empty(c.get("authorType")).to_uppercase() == "SELLER" || or_empty(c.get("authorId")) == seller_id
                })
                .filter_map(|c| ticket_time(c.get("createdAt").unwrap_or(&Value::Null)))
                .collect()
        })
        .unwrap_or_default();
    if let Some(t) = ticket_time(ticket.get("createdDate").unwrap_or(&Value::Null)) {
        times.push(t);
    }
    times
        .into_iter()
        .max()
        .is_none_or(|last| now - last >= TimeDelta::hours(hours))
}

/// One candidate order of the pickup ticket run, as Python's record (its keys in Python's order).
#[derive(Clone, Debug, PartialEq)]
pub struct TicketRec {
    pub order_id: String,
    pub awb: String,
    pub courier: String,
    pub deadline: Option<Dt>,
    pub ticket: String,
    pub result: String,
    pub cancelled: bool,
    pub courier_site: String,
    /// the ticket this run raised (Python's "New")
    pub new: Option<String>,
}

impl TicketRec {
    /// The record as the shadow bundle holds it (`ticket_done`).
    pub fn to_json(&self) -> Value {
        let mut m = self.row();
        if let Some(n) = &self.new {
            m.insert("New".into(), json!(n));
        }
        Value::Object(m)
    }

    /// The record without "New" (the Excel's row).
    pub fn row(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("Order ID".into(), json!(self.order_id));
        m.insert("AWB".into(), json!(self.awb));
        m.insert("Courier".into(), json!(self.courier));
        m.insert(
            "Pickup Deadline".into(),
            self.deadline.map_or(Value::Null, |t| json!(fmt_time(t))),
        );
        m.insert("Ticket".into(), json!(self.ticket));
        m.insert("Result".into(), json!(self.result));
        m.insert("Cancelled".into(), json!(self.cancelled));
        m.insert("Courier Site".into(), json!(self.courier_site));
        m
    }
}

fn order_lines(recs: &[&TicketRec]) -> String {
    recs.iter()
        .enumerate()
        .map(|(i, r)| format!("{}. Order ID {} - AWB {}", i + 1, r.order_id, r.awb))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `pickup_ticket_text`: (subject, description) of one courier ticket.
pub fn pickup_ticket_text(courier: &str, recs: &[&TicketRec], part: usize, parts: usize) -> (String, String) {
    let more = if parts > 1 {
        format!(" ({part}/{parts})")
    } else {
        String::new()
    };
    let one = recs.len() == 1;
    let subject = format!(
        "PICKUP NOT DONE | {courier} | {} {}{more}",
        recs.len(),
        if one { "order" } else { "orders" }
    );
    let description = format!(
        "Hi Team,\n\nThe below {} {courier} {} ready to ship on time, but the pickup is still pending. Kindly arrange \
         the pickup, and no penalty should be applied to {}.\n\n{}\n\nThanks & regards,\nBindal Exports",
        recs.len(),
        if one { "shipment was" } else { "shipments were" },
        if one { "this order" } else { "these orders" },
        order_lines(recs)
    );
    (subject, description)
}

/// `pickup_followup_text`.
pub fn pickup_followup_text(recs: &[&TicketRec]) -> String {
    let these = if recs.len() == 1 { "this order" } else { "these orders" };
    let which = if recs.len() == 1 {
        "this order".to_string()
    } else {
        format!("these {} orders", recs.len())
    };
    format!(
        "Pickup is still pending for {which}. Kindly arrange the pickup today, and no penalty should be applied to \
         {these}.\n\n{}",
        order_lines(recs)
    )
}

/// `pickup_ticket_file`: the ticket's attachment, its orders as an Excel (Order ID, AWB, Courier).
pub fn pickup_ticket_file(courier: &str, recs: &[&TicketRec], now: Dt) -> Result<(String, Vec<u8>)> {
    use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Pickup pending")?;
    let bold = Format::new()
        .set_bold()
        .set_border(FormatBorder::Thin)
        .set_align(FormatAlign::Center);
    for (j, h) in ["Order ID", "AWB", "Courier"].iter().enumerate() {
        ws.write_string_with_format(0, j as u16, *h, &bold)?;
    }
    for (i, r) in recs.iter().enumerate() {
        for (j, v) in [r.order_id.as_str(), r.awb.as_str(), courier].iter().enumerate() {
            ws.write_string(i as u32 + 1, j as u16, *v)?;
        }
    }
    Ok((
        format!("PICKUP PENDING {courier} {}.xlsx", now.format("%d-%m-%y")),
        wb.save_to_buffer()?,
    ))
}

/// `pickup_ticket_report`: the Telegram report of the tickets this run raised (or would raise), the follow-ups and
/// the failures; empty when none.
pub fn pickup_ticket_report(done: &[TicketRec]) -> Vec<Block> {
    let new: Vec<&TicketRec> = done
        .iter()
        .filter(|d| d.result == "created" || d.result == "dry-run")
        .collect();
    let failed: Vec<&TicketRec> = done.iter().filter(|d| d.result.starts_with("error")).collect();
    let followed: Vec<&TicketRec> = done.iter().filter(|d| d.result == "followed up").collect();
    if new.is_empty() && failed.is_empty() && followed.is_empty() {
        return Vec::new();
    }
    let dry = new.iter().any(|d| d.result == "dry-run");
    let mut per_ticket: Vec<((String, String), usize)> = Vec::new();
    for d in &new {
        let k = (short_courier(Some(&d.courier)), d.new.clone().unwrap_or_default());
        match per_ticket.iter_mut().find(|(x, _)| *x == k) {
            Some((_, n)) => *n += 1,
            None => per_ticket.push((k, 1)),
        }
    }
    let table: Vec<String> = per_ticket
        .iter()
        .map(|((c, t), n)| {
            let c: String = c.chars().take(7).collect();
            format!("{c:<7} {n:>6}  {}", if t.is_empty() { "-" } else { t })
        })
        .collect();
    let n_tickets = if dry {
        per_ticket.len()
    } else {
        let mut t: Vec<&String> = per_ticket.iter().map(|((_, t), _)| t).collect();
        t.sort();
        t.dedup();
        t.len()
    };
    let mut lines = vec![
        Block::Text(format!(
            "\u{1f3ab} <b>AJIO Pickup Tickets \u{b7} {} orders, {n_tickets} courier {}{}</b>",
            new.len(),
            if n_tickets == 1 { "ticket" } else { "tickets" },
            if dry { " to raise (dry run)" } else { " raised" }
        )),
        Block::Text("<i>ORDERS \u{203a} Pickup not done, one ticket per courier with its orders listed</i>".into()),
    ];
    let picked = done.iter().filter(|d| d.result == "courier: picked").count();
    let unchecked = done.iter().filter(|d| d.result == "courier: not checked").count();
    if picked > 0 || unchecked > 0 {
        lines.push(Block::Text(format!(
            "Not raised: {picked} picked per the courier's site{}",
            if unchecked > 0 {
                format!(", {unchecked} courier site not reachable")
            } else {
                String::new()
            }
        )));
    }
    if !followed.is_empty() {
        let mut tickets: Vec<String> = Vec::new();
        for d in &followed {
            let t = d.ticket.split(", ").last().unwrap_or("").to_string();
            if !tickets.contains(&t) {
                tickets.push(t);
            }
        }
        lines.push(Block::Text(format!(
            "\u{1f501} Followed up {} courier tickets ({} orders still not picked up): {}{}",
            tickets.len(),
            followed.len(),
            tickets.iter().take(15).cloned().collect::<Vec<_>>().join(", "),
            if tickets.len() > 15 { " \u{2026}" } else { "" }
        )));
    }
    if !failed.is_empty() {
        lines.push(Block::Text(format!(
            "\u{26a0}\u{fe0f} {} failed: {}",
            failed.len(),
            failed
                .iter()
                .take(10)
                .map(|d| d.order_id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    if !table.is_empty() {
        lines.push(Block::Listing {
            title: String::new(),
            lines: vec![format!(
                "<pre>{}</pre>",
                esc(&format!(
                    "{:<7} {:>6}  Ticket\n{}",
                    "Courier",
                    "Orders",
                    table.join("\n")
                ))
            )],
            rows: done.iter().map(TicketRec::row).collect(),
            sheet: "Pickup tickets".into(),
        });
    }
    lines
}

// ------------------------------------------------------------------ the AJIO pickup form

const FORM_COURIERS: [(&str, &str); 6] = [
    ("BLUEDART", "Bluedart"),
    ("XPRESSBEES", "Xpressbees"),
    ("SHADOWFAX", "Shadowfax"),
    ("DELHIVERY", "Delhivery"),
    ("SHIPROCKET", "Shiprocket"),
    ("BLITZ", "Blitz"),
];

/// `form_courier`: the courier as the form's list names it.
pub fn form_courier(name: &str) -> Option<&'static str> {
    let key = name.to_uppercase().replace(' ', "");
    FORM_COURIERS.iter().find(|(k, _)| key.contains(k)).map(|(_, v)| *v)
}

/// One form response: the courier, the earliest deadline passed, the orders.
#[derive(Clone, Debug, PartialEq)]
pub struct FormResponse {
    pub courier: &'static str,
    pub since: Dt,
    pub orders: usize,
}

impl FormResponse {
    /// `what` in the Telegram lines.
    pub fn what(&self) -> String {
        format!(
            "{} ({} orders, not picked up since {})",
            self.courier,
            self.orders,
            self.since.format("%d %b")
        )
    }
}

/// `responses`: per form courier, the orders the courier's site shows not picked up past their deadline.
pub fn form_responses(done: &[TicketRec], now: Dt) -> Vec<FormResponse> {
    let mut out: Vec<FormResponse> = Vec::new();
    for d in done {
        let Some(dl) = d.deadline else { continue };
        if d.courier_site != "not picked" || dl >= now {
            continue;
        }
        let Some(c) = form_courier(&d.courier) else {
            continue;
        };
        match out.iter_mut().find(|r| r.courier == c) {
            Some(r) => {
                r.since = r.since.min(dl);
                r.orders += 1;
            }
            None => out.push(FormResponse {
                courier: c,
                since: dl,
                orders: 1,
            }),
        }
    }
    out.sort_by_key(|r| r.courier);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_half_to_even() {
        assert_eq!(py_round(62.5), 62);
        assert_eq!(py_round(63.5), 64);
        assert_eq!(py_round(66.7), 67);
        assert_eq!(py_round(0.4), 0);
    }

    #[test]
    fn ticket_times_drop_the_zone() {
        let t = ticket_time(&json!("2026-12-12T10:00:00Z")).expect("time");
        assert_eq!(t.to_string(), "2026-12-12 10:00:00");
        let t = ticket_time(&json!("2026-12-12T10:00:00.123+05:30")).expect("time");
        assert_eq!(t.to_string(), "2026-12-12 10:00:00.123");
        assert!(ticket_time(&Value::Null).is_none());
    }

    #[test]
    fn follow_up_after_our_last_word() {
        let now = NaiveDateTime::parse_from_str("2026-12-14 18:05:00", "%Y-%m-%d %H:%M:%S").expect("now");
        let t = json!({"createdDate": "2026-12-12T10:00:00", "comments": [
            {"authorType": "SELLER", "createdAt": "2026-12-14T09:00:00"},
            {"authorType": "AGENT", "createdAt": "2026-12-14T17:00:00"}]});
        assert!(!due_followup(&t, "S1", now, 22));
        assert!(due_followup(&t, "S1", now, 9));
        assert!(due_followup(&json!({}), "S1", now, 22));
    }

    #[test]
    fn courier_ticket_orders_from_details() {
        let pickup = vec![
            json!({"ticketId": "TK-9001", "subject": "PICKUP NOT DONE | DELHIVERY | 1 order",
                   "createdDate": "2026-12-12T10:00:00", "orderId": "300002"}),
            json!({"ticketId": "TK-7001", "subject": "PICKUP NOT DONE | Order 300099",
                   "createdDate": "2026-12-01T10:00:00", "orderId": "300099"}),
        ];
        let details: HashMap<String, Value> = [(
            "TK-9001".to_string(),
            json!({"description": "1. Order ID 300002 - AWB DL1002\n2. Order ID 300003 - AWB X"}),
        )]
        .into_iter()
        .collect();
        assert_eq!(
            ticket_ids(&pickup, &details),
            vec![
                ("300099".to_string(), vec!["TK-7001".to_string()]),
                ("300002".to_string(), vec!["TK-9001".to_string()]),
                ("300003".to_string(), vec!["TK-9001".to_string()]),
            ]
        );
    }

    #[test]
    fn ticket_texts_like_python() {
        let r = TicketRec {
            order_id: "1".into(),
            awb: "A".into(),
            courier: "BLUEDART".into(),
            deadline: None,
            ticket: String::new(),
            result: String::new(),
            cancelled: false,
            courier_site: "not picked".into(),
            new: None,
        };
        let (s, d) = pickup_ticket_text("BLUEDART", &[&r], 1, 1);
        assert_eq!(s, "PICKUP NOT DONE | BLUEDART | 1 order");
        assert!(d.contains("The below 1 BLUEDART shipment was ready to ship on time"));
        assert!(d.contains("1. Order ID 1 - AWB A"));
        let (s, _) = pickup_ticket_text("BLUEDART", &[&r, &r], 2, 3);
        assert_eq!(s, "PICKUP NOT DONE | BLUEDART | 2 orders (2/3)");
        assert!(pickup_followup_text(&[&r, &r]).starts_with("Pickup is still pending for these 2 orders."));
    }
}
