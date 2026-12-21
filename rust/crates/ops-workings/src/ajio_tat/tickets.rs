//! Which orders get an AJIO pickup ticket, a follow-up or nothing (Python `raise_pickup_tickets`), decided only:
//! the Rust build never raises a ticket, comments or attaches anything.

use std::collections::HashMap;

use chrono::TimeDelta;
use serde::Serialize;

use super::reports::short_courier;
use super::rules::{Dt, Row, awaiting_pickup, cancelled_unpicked, clean_id, day_start, sort_nulls_last};

/// The settings the decisions read (Python `num(...)` with its defaults).
#[derive(Clone, Debug)]
pub struct TicketRules {
    pub track_days: i64,
    pub only_over: bool,
    pub grace_hours: i64,
    pub cap: i64,
    pub follow_cap: i64,
}

/// One candidate order and what this run does with it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Decision {
    pub order_id: String,
    pub awb: String,
    pub courier: String,
    /// its pickup ticket ids before this run, ", " between
    pub ticket: String,
    pub cancelled: bool,
    pub courier_site: String,
    /// raise, follow-up, already has ticket, courier: <what the courier's site showed>, over cap
    pub decision: String,
    /// raise: the courier group the ticket goes to; follow-up: the ticket followed up
    pub target: String,
}

/// Packed, not picked up, ordered in the last `track_days` days, or cancelled after it was processed (Python
/// `pickup_ticket_candidates`), by pickup deadline.
pub fn candidates(rows: &[Row], now: Dt, r: &TicketRules) -> Vec<Row> {
    let since = day_start(now.date()) - TimeDelta::days(r.track_days);
    let mut out: Vec<Row> = rows
        .iter()
        .filter(|x| {
            let mut due = (awaiting_pickup(x) || cancelled_unpicked(x))
                && x.order_time.is_some_and(|t| t >= since)
                && x.order_id.is_some()
                && x.awb.is_some();
            if r.only_over {
                due = due
                    && x.dispatch_deadline
                        .is_some_and(|d| d + TimeDelta::hours(r.grace_hours) < now);
            }
            due
        })
        .cloned()
        .collect();
    sort_nulls_last(&mut out, |x| x.dispatch_deadline);
    out
}

/// Python's `str(value)`: an empty cell is "None".
fn py(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "None".into())
}

/// The decisions, in candidate order. `ids`: order id -> its pickup tickets on AJIO; `courier`: AWB -> what the
/// courier's site showed; `due`: courier ticket -> our last word on it is old enough for a follow-up (recorded
/// for the tickets Python looked at; a ticket missing there failed in Python and counts as followed up).
pub fn decide(
    cands: &[Row],
    ids: &HashMap<String, Vec<String>>,
    courier: &HashMap<String, String>,
    due: &HashMap<String, bool>,
    r: &TicketRules,
) -> Vec<Decision> {
    let mut done: Vec<Decision> = Vec::new();
    let mut raised = 0i64;
    let mut follow: Vec<(String, Vec<usize>)> = Vec::new();
    for x in cands {
        let oid = py(&x.order_id).trim().to_string();
        let awb = py(&x.awb);
        let seen = courier.get(&awb).cloned().unwrap_or_else(|| "not checked".into());
        let have = ids.get(&oid).cloned().unwrap_or_default();
        let cancelled = cancelled_unpicked(x);
        let in_master = x
            .pickup_ticket
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .any(|t| !t.is_empty() && t.to_lowercase() != "nan");
        let mut d = Decision {
            order_id: oid.clone(),
            awb,
            courier: py(&x.courier),
            ticket: have.join(", "),
            cancelled,
            courier_site: seen.clone(),
            decision: String::new(),
            target: String::new(),
        };
        if !have.is_empty() || in_master {
            d.decision = "already has ticket".into();
            if seen == "not picked" && !have.is_empty() && !cancelled {
                let tid = have.last().cloned().unwrap_or_default();
                match follow.iter_mut().find(|(t, _)| *t == tid) {
                    Some((_, v)) => v.push(done.len()),
                    None => follow.push((tid, vec![done.len()])),
                }
            }
        } else if seen != "not picked" {
            d.decision = format!("courier: {seen}");
        } else if raised >= r.cap {
            d.decision = "over cap".into();
        } else {
            raised += 1;
            d.decision = "raise".into();
            d.target = short_courier(x.courier.as_deref());
        }
        done.push(d);
    }
    for (tid, at) in follow.into_iter().take(usize::try_from(r.follow_cap).unwrap_or(0)) {
        if due.get(&tid).copied().unwrap_or(true) {
            for i in at {
                done[i].decision = "follow-up".into();
                done[i].target.clone_from(&tid);
            }
        }
    }
    done
}

/// Python's ticket record, its result put in the same words as [`Decision::decision`].
pub fn python_decision(result: &str) -> String {
    match result {
        "dry-run" | "created" => "raise".into(),
        "followed up" | "follow-up due (dry run)" => "follow-up".into(),
        r if r.starts_with("error: follow-up") => "follow-up".into(),
        r if r.starts_with("error: ") => "raise".into(),
        r => r.into(),
    }
}

/// The master's "Pickup Ticket": every pickup ticket id of the order, old and new, ", " between (Python
/// `add_ticket_ids`).
pub fn add_ticket_ids(rows: &mut [Row], ids: &HashMap<String, Vec<String>>) {
    if ids.is_empty() {
        return;
    }
    for x in rows {
        let k = clean_id(x.order_id.as_deref().unwrap_or("nan").trim());
        let Some(new) = ids.get(&k) else { continue };
        let have: Vec<String> = x
            .pickup_ticket
            .as_deref()
            .map(|o| {
                o.split(',')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let mut all: Vec<String> = Vec::new();
        for t in have.iter().chain(new) {
            if !all.contains(t) {
                all.push(t.clone());
            }
        }
        if !all.is_empty() {
            x.pickup_ticket = Some(all.join(", "));
        }
    }
}
