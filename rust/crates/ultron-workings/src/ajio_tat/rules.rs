//! The TAT rules (Python `ajio_tat/tat_engine.py` and the rule parts of `ajio_tat/pipeline.py`), row by row.
//!
//! The master is a few thousand rows, so the rules work on typed rows ([`Row`]) rather than Polars frames: every
//! Polars expression of the Python code is one plain function here, with the same null handling (a comparison with
//! an empty value is false, `fill_null` defaults as written in Python).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use regex::Regex;

pub type Dt = NaiveDateTime;

pub const PENDING_PREFIX: &str = "PENDING-";
pub const NEXT_DAY_PICKUP: &str = "Next Day Pickup";
pub const OPEN_PICKUP: [&str; 2] = ["Pending Pickup", NEXT_DAY_PICKUP];
pub const PICKED: [&str; 3] = ["On Time", "Late", "Picked (Time N/A)"];
pub const NOT_PICKED_COURIER_STATUSES: [&str; 9] = [
    "UNKNOWN",
    "NOT_FOUND",
    "PENDING",
    "OUT_FOR_PICKUP",
    "PICKUP_FAILED",
    "RETURN_PENDING",
    "nan",
    "None",
    "",
];
const PICKUP_STATUSES: [&str; 5] = ["shipment picked up", "pickdone", "picked up", "pickup done", "picked"];

fn re(p: &str) -> Regex {
    Regex::new(p).expect("valid pattern")
}

static PRE_PICKUP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)data received|manifest|pickup employee|out for pick|pickup has been|pickup re-scheduled|auto pickup|p/u|pending|registered|order cancelled|pickup scheduled|shipment created|outforpickup|notpicked|rtoconfirmed|marked rto",
    )
});
static PICKUP_ATTEMPT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)pickup employee|out for pick|pickup has been|auto pickup|pickup scheduled|outforpickup"));
static PICKUP_SCAN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(?:pickupreceived|pickup from seller)\b"));
static CANCEL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)cancel"));
static PICKED_ITEM: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)in transit|delivered|return|rto|rtv"));
static AWB_HEAD: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*([A-Za-z0-9]+)"));
static DOT_ZERO: LazyLock<Regex> = LazyLock::new(|| re(r"\.0$"));

fn hm(h: u32, m: u32, s: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, s).expect("valid time")
}

fn cutoff() -> NaiveTime {
    hm(10, 0, 0)
}
fn end_of_day() -> NaiveTime {
    hm(23, 59, 59)
}
fn next_day_after() -> NaiveTime {
    hm(12, 0, 0)
}
fn psd_from() -> Dt {
    day_start(NaiveDate::from_ymd_opt(2026, 7, 29).expect("valid day"))
}

pub fn day_start(d: NaiveDate) -> Dt {
    d.and_time(NaiveTime::MIN)
}

/// `dt.truncate("1d")`
pub fn trunc_day(t: Dt) -> Dt {
    day_start(t.date())
}

/// Microseconds, as Polars keeps a time (`time_unit="us"`).
pub fn to_us(t: Dt) -> Dt {
    let n = t.nanosecond() / 1000 * 1000;
    t.with_nanosecond(n).unwrap_or(t)
}

// ------------------------------------------------------------------ parsing

/// Python `parse_when`: "YYYY-MM-DD HH:MM:SS[.ffffff]", "...T...", "YYYY-MM-DD HH:MM" or a day; else empty.
pub fn parse_when(s: Option<&str>) -> Option<Dt> {
    let s = s?.trim().replacen('T', " ", 1);
    for f in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(&s, f) {
            return Some(to_us(t));
        }
    }
    NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok().map(day_start)
}

/// Python `parse_oms`: OMSGuru's "December 14, 2026 10:05:00 AM".
pub fn parse_oms(s: Option<&str>) -> Option<Dt> {
    NaiveDateTime::parse_from_str(s?.trim(), "%B %d, %Y %I:%M:%S %p").ok()
}

/// The AJIO order report's "Pickup Timestamp": "Mon Dec 14 10:05:00 IST 2026".
pub fn parse_ajio_pickup(s: Option<&str>) -> Option<Dt> {
    let s = s.unwrap_or("nan").replacen(" IST", "", 1);
    NaiveDateTime::parse_from_str(&s, "%a %b %d %H:%M:%S %Y").ok()
}

/// `pclean_id`: no ".0" a sheet number gets.
pub fn clean_id(s: &str) -> String {
    DOT_ZERO.replace(s, "").into_owned()
}

/// Python `_key`: text, outer spaces out, upper case, no ".0"; an empty one is "NAN".
pub fn key(s: Option<&str>) -> String {
    clean_id(&s.unwrap_or("nan").trim().to_uppercase())
}

/// `awb_of`: the AWB at the start of OMSGuru's tracker cell; "" when none ("nan" for an empty cell, as Python).
pub fn awb_of(s: Option<&str>) -> String {
    AWB_HEAD
        .captures(s.unwrap_or("nan"))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ the master row

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub invoice_no: Option<String>,
    pub order_id: Option<String>,
    pub cust_order_no: Option<String>,
    pub awb: Option<String>,
    pub courier: Option<String>,
    pub order_time: Option<Dt>,
    pub dispatch_deadline: Option<Dt>,
    pub processed_time: Option<Dt>,
    pub rts_time: Option<Dt>,
    pub rts_exact: Option<bool>,
    pub pickup_attempt_time: Option<Dt>,
    pub pickup_time: Option<Dt>,
    pub oms_item_status: Option<String>,
    pub courier_status: Option<String>,
    pub erp_label_time: Option<Dt>,
    pub erp_label_by: Option<String>,
    pub pickup_ticket: Option<String>,
    pub last_updated: Option<Dt>,
    pub process_status: Option<String>,
    pub pickup_status: Option<String>,
    pub tat_result: Option<String>,
    pub label_printed: Option<String>,
}

/// One cell for comparing: a time "YYYY-MM-DD HH:MM:SS.ffffff", a flag "true" / "false".
pub enum Cell<'a> {
    Text(&'a Option<String>),
    Time(&'a Option<Dt>),
    Flag(&'a Option<bool>),
}

impl Cell<'_> {
    /// The cell as the shadow bundle writes it (a time "YYYY-MM-DD HH:MM:SS.ffffff", a flag "true" / "false").
    pub fn show(&self) -> Option<String> {
        match self {
            Cell::Text(v) => (*v).clone(),
            Cell::Time(v) => v.map(fmt_time),
            Cell::Flag(v) => v.map(|b| b.to_string()),
        }
    }
}

pub fn fmt_time(t: Dt) -> String {
    t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

pub const DATA_COLS: [&str; 18] = [
    "Invoice No",
    "Order ID",
    "Cust Order No",
    "AWB",
    "Courier",
    "Order Time",
    "Dispatch Deadline",
    "Processed Time",
    "RTS Time",
    "RTS Exact",
    "Pickup Attempt Time",
    "Pickup Time",
    "OMS Item Status",
    "Courier Status",
    "ERP Label Time",
    "ERP Label By",
    "Pickup Ticket",
    "Last Updated",
];
pub const STATUS_COLS: [&str; 4] = ["Process Status", "Pickup Status", "TAT Result", "Label Printed"];

impl Row {
    /// Every column of the master after the rules (DATA_COLS, then the statuses), in Python's order.
    pub fn cells(&self) -> Vec<(&'static str, Cell<'_>)> {
        use Cell::*;
        vec![
            ("Invoice No", Text(&self.invoice_no)),
            ("Order ID", Text(&self.order_id)),
            ("Cust Order No", Text(&self.cust_order_no)),
            ("AWB", Text(&self.awb)),
            ("Courier", Text(&self.courier)),
            ("Order Time", Time(&self.order_time)),
            ("Dispatch Deadline", Time(&self.dispatch_deadline)),
            ("Processed Time", Time(&self.processed_time)),
            ("RTS Time", Time(&self.rts_time)),
            ("RTS Exact", Flag(&self.rts_exact)),
            ("Pickup Attempt Time", Time(&self.pickup_attempt_time)),
            ("Pickup Time", Time(&self.pickup_time)),
            ("OMS Item Status", Text(&self.oms_item_status)),
            ("Courier Status", Text(&self.courier_status)),
            ("ERP Label Time", Time(&self.erp_label_time)),
            ("ERP Label By", Text(&self.erp_label_by)),
            ("Pickup Ticket", Text(&self.pickup_ticket)),
            ("Last Updated", Time(&self.last_updated)),
            ("Process Status", Text(&self.process_status)),
            ("Pickup Status", Text(&self.pickup_status)),
            ("TAT Result", Text(&self.tat_result)),
            ("Label Printed", Text(&self.label_printed)),
        ]
    }

    fn pickup_status_is(&self, among: &[&str]) -> bool {
        self.pickup_status.as_deref().is_some_and(|s| among.contains(&s))
    }
}

// ------------------------------------------------------------------ deadlines

/// Due date (10:10 rule) at the courier's pickup time, or 23:59:59 before 29 Jul 2026.
pub fn deadline(order: Option<Dt>, courier: Option<&str>) -> Option<Dt> {
    let o = order?;
    let day = o.date();
    let due = if o.time() < cutoff() {
        day
    } else {
        day + TimeDelta::days(1)
    };
    let pick = match courier.unwrap_or("None").trim().to_uppercase().as_str() {
        "XPRESSBEES" | "BLUEDART" => hm(12, 0, 0),
        "SHADOWFAX" | "DELHIVERY" => hm(12, 30, 0),
        _ => end_of_day(),
    };
    let at = if o >= psd_from() { pick } else { end_of_day() };
    Some(due.and_time(at))
}

pub fn dispatch_deadlines(rows: &mut [Row]) {
    for r in rows {
        r.dispatch_deadline = deadline(r.order_time, r.courier.as_deref());
    }
}

// ------------------------------------------------------------------ courier tracking

/// A courier tracking summary row (only what the rules read).
#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub awb: Option<String>,
    pub status: Option<String>,
}

/// A courier scan.
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub awb: Option<String>,
    pub seq: Option<i64>,
    pub timestamp: Option<String>,
    pub status: Option<String>,
    pub ts: Option<Dt>,
}

/// `prepare_tracking`'s events: times read, unreadable ones out, sorted by AWB, time, sequence (stable).
pub fn prepare_events(mut ev: Vec<Event>) -> Vec<Event> {
    for e in &mut ev {
        e.ts = parse_when(e.timestamp.as_deref());
    }
    ev.retain(|e| e.ts.is_some());
    ev.sort_by(|a, b| (&a.awb, a.ts, a.seq).cmp(&(&b.awb, b.ts, b.seq)));
    ev
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pickup {
    pub time: Option<Dt>,
    pub attempt: Option<Dt>,
}

/// AWB -> pickup time and pickup attempt time (Python `pickup_times`): the first pickup scan, else the first
/// movement after a history that starts before pickup. `ev` as [`prepare_events`] leaves it.
pub fn pickup_times(ev: &[Event]) -> HashMap<String, Pickup> {
    let mut groups: Vec<(Option<&str>, Vec<&Event>)> = Vec::new();
    let mut at: HashMap<Option<&str>, usize> = HashMap::new();
    for e in ev {
        let k = e.awb.as_deref();
        let i = *at.entry(k).or_insert_with(|| {
            groups.push((k, Vec::new()));
            groups.len() - 1
        });
        groups[i].1.push(e);
    }
    let mut out = HashMap::new();
    for (awb, g) in groups {
        let Some(awb) = awb else { continue };
        let st = |e: &Event| e.status.clone().unwrap_or_else(|| "nan".into()).trim().to_string();
        let exact = |e: &Event| {
            let s = st(e);
            PICKUP_STATUSES.contains(&s.to_lowercase().as_str()) || PICKUP_SCAN.is_match(&s)
        };
        let attempt = |e: &Event| PICKUP_ATTEMPT.is_match(&st(e));
        let pre = |e: &Event| PRE_PICKUP.is_match(&st(e));
        let x_ts = g.iter().find(|e| exact(e)).and_then(|e| e.ts);
        let a_before = x_ts.and_then(|x| {
            g.iter()
                .find(|e| attempt(e) && e.ts.is_some_and(|t| t <= x))
                .and_then(|e| e.ts)
        });
        let a_any = g.iter().find(|e| attempt(e)).and_then(|e| e.ts);
        let starts_pre = g.first().is_some_and(|e| pre(e));
        let m_ts = g.iter().find(|e| !pre(e)).and_then(|e| e.ts);
        let time = if x_ts.is_some() {
            x_ts
        } else if starts_pre && m_ts.is_some() {
            m_ts
        } else {
            None
        };
        let attempt = if x_ts.is_some() { a_before } else { a_any };
        out.insert(awb.to_string(), Pickup { time, attempt });
    }
    out
}

/// AWB -> courier status, the first summary row of each AWB.
fn first_status(summ: &[Summary]) -> HashMap<String, Option<String>> {
    let mut out = HashMap::new();
    for s in summ {
        if let Some(a) = &s.awb {
            out.entry(a.clone()).or_insert_with(|| s.status.clone());
        }
    }
    out
}

// ------------------------------------------------------------------ OMSGuru -> new master rows

/// An OMSGuru order line (the columns the rules read), as Python's frame has it: a missing cell is None.
#[derive(Clone, Debug, Default)]
pub struct OmsLine {
    pub input_identifier: Option<String>,
    pub internal_order_id: Option<String>,
    pub channel_order_id: Option<String>,
    pub item_status: Option<String>,
    pub order_date: Option<String>,
    pub invoice_date: Option<String>,
    pub dispatch_log: Option<String>,
    pub awb_tracker: Option<String>,
    pub shipping_company: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct OmsHist {
    pub internal_order_id: Option<String>,
    pub status: Option<String>,
    pub timestamp: Option<String>,
}

/// One master row per order (invoice + AWB) from OMSGuru's lines, history and the tracking (Python `build_report`);
/// also the "as of" time: the last scan, or `now`.
pub fn build_report(o: &[OmsLine], hist: &[OmsHist], summ: &[Summary], ev: &[Event], now: Dt) -> (Vec<Row>, Dt) {
    struct Agg {
        id: Option<String>,
        awb: String,
        internal: Option<String>,
        channel: Option<String>,
        statuses: Vec<String>,
        order_date: Option<String>,
        invoice_date: Option<String>,
        dispatch_log: Option<String>,
        courier: Option<String>,
    }
    let mut groups: Vec<Agg> = Vec::new();
    let mut at: HashMap<(Option<String>, String), usize> = HashMap::new();
    for l in o {
        let awb = awb_of(l.awb_tracker.as_deref());
        let k = (l.input_identifier.clone(), awb.clone());
        let i = *at.entry(k).or_insert_with(|| {
            groups.push(Agg {
                id: l.input_identifier.clone(),
                awb,
                internal: None,
                channel: None,
                statuses: Vec::new(),
                order_date: None,
                invoice_date: None,
                dispatch_log: None,
                courier: None,
            });
            groups.len() - 1
        });
        let g = &mut groups[i];
        let first = |slot: &mut Option<String>, v: &Option<String>| {
            if slot.is_none() {
                slot.clone_from(v);
            }
        };
        first(&mut g.internal, &l.internal_order_id);
        first(&mut g.channel, &l.channel_order_id);
        first(&mut g.order_date, &l.order_date);
        first(&mut g.invoice_date, &l.invoice_date);
        first(&mut g.dispatch_log, &l.dispatch_log);
        first(&mut g.courier, &l.shipping_company);
        let s = l.item_status.clone().unwrap_or_else(|| "nan".into());
        if !g.statuses.contains(&s) {
            g.statuses.push(s);
        }
    }
    let first_ts = |status: &str| -> HashMap<String, Option<Dt>> {
        let mut m: HashMap<String, Option<Dt>> = HashMap::new();
        for h in hist {
            if h.status.as_deref() != Some(status) {
                continue;
            }
            let Some(id) = &h.internal_order_id else { continue };
            let t = parse_oms(h.timestamp.as_deref());
            let slot = m.entry(id.clone()).or_insert(None);
            if let Some(t) = t {
                *slot = Some(slot.map_or(t, |s| s.min(t)));
            }
        }
        m
    };
    let (proc_ts, rts_ts) = (first_ts("Processing"), first_ts("Ready to ship"));
    let picks = pickup_times(ev);
    let status = first_status(summ);
    let today = day_start(now.date());
    let rows = groups
        .into_iter()
        .map(|g| {
            let look = |m: &HashMap<String, Option<Dt>>| g.internal.as_ref().and_then(|i| m.get(i).copied().flatten());
            let (hist_proc, hist_rts) = (look(&proc_ts), look(&rts_ts));
            let order_time = parse_oms(g.order_date.as_deref());
            let invoice_time = parse_oms(g.invoice_date.as_deref());
            let dlog_text: String = g
                .dispatch_log
                .clone()
                .unwrap_or_else(|| "nan".into())
                .chars()
                .take(10)
                .collect();
            let dlog = parse_when(Some(&dlog_text));
            let rts = hist_rts.or(dlog).or(invoice_time);
            let from_dispatch_log = hist_rts.is_none() && dlog.is_some();
            let pick = picks.get(&g.awb).copied().unwrap_or_default();
            Row {
                invoice_no: g.id.clone(),
                order_id: g.channel.clone(),
                cust_order_no: None,
                awb: Some(g.awb.clone()),
                courier: g.courier.clone(),
                order_time,
                dispatch_deadline: deadline(order_time, g.courier.as_deref()),
                processed_time: hist_proc.or(invoice_time),
                rts_time: rts,
                rts_exact: rts.map(|_| !from_dispatch_log),
                pickup_attempt_time: pick.attempt,
                pickup_time: pick.time,
                oms_item_status: Some(g.statuses.join(", ")),
                courier_status: status.get(&g.awb).cloned().flatten(),
                erp_label_time: None,
                erp_label_by: None,
                pickup_ticket: None,
                last_updated: Some(today),
                ..Row::default()
            }
        })
        .collect();
    let as_of = ev.iter().filter_map(|e| e.ts).max().unwrap_or(now);
    (rows, as_of)
}

// ------------------------------------------------------------------ merge

#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub struct MergeStats {
    pub new: usize,
    pub updated: usize,
    pub kept: usize,
    pub pending_replaced: usize,
    pub duplicates_removed: usize,
}

/// `unique("Invoice No", keep="last", maintain_order=True)`: the last row of each invoice, in its own place.
fn unique_last(rows: Vec<Row>) -> Vec<Row> {
    let mut last: HashMap<Option<String>, usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        last.insert(r.invoice_no.clone(), i);
    }
    let keep: HashSet<usize> = last.into_values().collect();
    rows.into_iter()
        .enumerate()
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, r)| r)
        .collect()
}

fn coalesce_row(new: Option<&Row>, old: Option<&Row>, in_new: bool) -> Row {
    let e = Row::default();
    let (n, o) = (new.unwrap_or(&e), old.unwrap_or(&e));
    macro_rules! c {
        ($f:ident) => {
            n.$f.clone().or_else(|| o.$f.clone())
        };
    }
    let rts_from_old = n.rts_time.is_none() && o.rts_time.is_some() && in_new;
    Row {
        invoice_no: new.or(old).and_then(|r| r.invoice_no.clone()),
        order_id: c!(order_id),
        cust_order_no: c!(cust_order_no),
        awb: c!(awb),
        courier: c!(courier),
        order_time: c!(order_time),
        dispatch_deadline: c!(dispatch_deadline),
        processed_time: c!(processed_time),
        rts_time: c!(rts_time),
        rts_exact: if rts_from_old { o.rts_exact } else { c!(rts_exact) },
        pickup_attempt_time: c!(pickup_attempt_time),
        pickup_time: c!(pickup_time),
        oms_item_status: c!(oms_item_status),
        courier_status: c!(courier_status),
        erp_label_time: c!(erp_label_time),
        erp_label_by: c!(erp_label_by),
        pickup_ticket: c!(pickup_ticket),
        last_updated: c!(last_updated),
        ..Row::default()
    }
}

fn data_only(mut r: Row) -> Row {
    r.process_status = None;
    r.pickup_status = None;
    r.tat_result = None;
    r.label_printed = None;
    r
}

/// New data wins; a blank in the new data never erases an old value; orders not in today's input stay; a
/// PENDING-<order id> row goes once that order has an invoice; one row per AJIO order (Python `merge_master`).
pub fn merge_master(old: Vec<Row>, new: Vec<Row>) -> (Vec<Row>, MergeStats) {
    let old = unique_last(old.into_iter().map(data_only).collect());
    let new = unique_last(new.into_iter().map(data_only).collect());
    let old_keys: HashSet<Option<String>> = old.iter().map(|r| r.invoice_no.clone()).collect();
    let new_keys: HashSet<Option<String>> = new.iter().map(|r| r.invoice_no.clone()).collect();
    let old_by: HashMap<&str, &Row> = old
        .iter()
        .filter_map(|r| r.invoice_no.as_deref().map(|k| (k, r)))
        .collect();
    let new_by: HashMap<&str, &Row> = new
        .iter()
        .filter_map(|r| r.invoice_no.as_deref().map(|k| (k, r)))
        .collect();
    let mut merged: Vec<Row> = Vec::new();
    for r in &new {
        match r.invoice_no.as_deref() {
            Some(k) => merged.push(coalesce_row(Some(r), old_by.get(k).copied(), true)),
            None => merged.push(coalesce_row(Some(r), None, false)),
        }
    }
    for r in &old {
        match r.invoice_no.as_deref() {
            Some(k) if new_by.contains_key(k) => {}
            _ => merged.push(coalesce_row(None, Some(r), false)),
        }
    }
    merged.sort_by(|a, b| a.invoice_no.cmp(&b.invoice_no));
    let pending = |r: &Row| r.invoice_no.as_deref().is_some_and(|k| k.starts_with(PENDING_PREFIX));
    let invoiced: HashSet<String> = merged
        .iter()
        .filter(|r| r.invoice_no.is_some() && !pending(r))
        .filter_map(|r| r.order_id.clone())
        .collect();
    let stale: HashSet<String> = merged
        .iter()
        .filter(|r| pending(r))
        .filter_map(|r| r.invoice_no.clone())
        .filter(|k| invoiced.contains(&k[PENDING_PREFIX.len()..]))
        .collect();
    merged.retain(|r| !r.invoice_no.as_ref().is_some_and(|k| stale.contains(k)));
    let mut ranked: Vec<usize> = (0..merged.len())
        .filter(|&i| {
            merged[i]
                .order_id
                .as_deref()
                .is_some_and(|o| !["", "nan", "None"].contains(&o))
        })
        .collect();
    ranked.sort_by(|&a, &b| {
        let (ra, rb) = (&merged[a], &merged[b]);
        pending(ra)
            .cmp(&pending(rb))
            .then_with(|| match (ra.last_updated, rb.last_updated) {
                (Some(x), Some(y)) => y.cmp(&x),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
    });
    let mut seen = HashSet::new();
    let mut drop = HashSet::new();
    for i in ranked {
        if !seen.insert(merged[i].order_id.clone()) {
            drop.insert(i);
        }
    }
    let out: Vec<Row> = merged
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !drop.contains(i))
        .map(|(_, r)| r)
        .collect();
    let stats = MergeStats {
        new: new_keys.difference(&old_keys).count(),
        updated: new_keys.intersection(&old_keys).count(),
        kept: old_keys.difference(&new_keys).count(),
        pending_replaced: stale.len(),
        duplicates_removed: drop.len(),
    };
    (out, stats)
}

/// This run's pickup scans and courier status into master rows; a known pickup time is never changed.
pub fn apply_tracking(rows: &mut [Row], summ: &[Summary], ev: &[Event]) {
    if rows.is_empty() || summ.is_empty() {
        return;
    }
    let picks = pickup_times(ev);
    let status = first_status(summ);
    for r in rows {
        let a = r.awb.clone().unwrap_or_else(|| "nan".into());
        if let Some(p) = picks.get(&a) {
            r.pickup_time = r.pickup_time.or(p.time);
            r.pickup_attempt_time = r.pickup_attempt_time.or(p.attempt);
        }
        if let Some(Some(st)) = status.get(&a)
            && !["UNKNOWN", "NOT_FOUND", "", "nan"].contains(&st.as_str())
        {
            r.courier_status = Some(st.clone());
        }
    }
}

/// ERP label prints (AWB -> print time, printed by) into the master; a label time already there is kept.
pub fn apply_erp_labels(rows: &mut [Row], labels: &HashMap<String, (Option<String>, Option<String>)>) -> usize {
    let mut n = 0;
    for r in rows {
        let a = r.awb.clone().unwrap_or_else(|| "nan".into()).trim().to_uppercase();
        if let Some((when, by)) = labels.get(&a)
            && r.erp_label_time.is_none()
            && by.is_some()
        {
            r.erp_label_time = parse_when(when.as_deref());
            r.erp_label_by.clone_from(by);
            n += 1;
        }
    }
    n
}

/// The AJIO order report's columns the rules read.
#[derive(Clone, Debug, Default)]
pub struct AjioLine {
    pub cust_order_no: Option<String>,
    pub seller_order_no: Option<String>,
    pub awb: Option<String>,
    pub seller_invoice_no: Option<String>,
    pub pickup_timestamp: Option<String>,
}

/// Is any row one the AJIO order report is read for (Python `ajio_report`'s `want`).
pub fn ajio_wanted(r: &Row, since: Option<Dt>) -> bool {
    let no_pick = r.pickup_time.is_none() && r.awb.is_some();
    let no_cust = r.cust_order_no.is_none();
    let recent = since.is_some_and(|s| r.order_time.is_some_and(|t| t >= s));
    (no_pick || no_cust || (recent && r.awb.is_some())) && r.order_time.is_some()
}

/// Cust Order No where missing, and AJIO's pickup time wherever the report has one (Python `ajio_report`).
pub fn apply_ajio_report(rows: &mut [Row], rep: &[AjioLine], since: Option<Dt>) {
    if !rows.iter().any(|r| ajio_wanted(r, since)) || rep.is_empty() {
        return;
    }
    let mut c1: HashMap<String, String> = HashMap::new();
    let mut c2: HashMap<String, String> = HashMap::new();
    let mut p1: HashMap<String, Dt> = HashMap::new();
    let mut p2: HashMap<String, Dt> = HashMap::new();
    for l in rep {
        if let Some(c) = &l.cust_order_no {
            c1.entry(key(l.seller_order_no.as_deref())).or_insert_with(|| c.clone());
            c2.entry(key(l.awb.as_deref())).or_insert_with(|| c.clone());
        }
        if let Some(t) = parse_ajio_pickup(l.pickup_timestamp.as_deref()) {
            for (m, k) in [
                (&mut p1, key(l.awb.as_deref())),
                (&mut p2, key(l.seller_invoice_no.as_deref())),
            ] {
                let slot = m.entry(k).or_insert(t);
                *slot = (*slot).min(t);
            }
        }
    }
    for r in rows {
        let want = ajio_wanted(r, since);
        let (ko, ka, ki) = (
            key(r.order_id.as_deref()),
            key(r.awb.as_deref()),
            key(r.invoice_no.as_deref()),
        );
        let got = c1.get(&ko).or_else(|| c2.get(&ka)).cloned();
        let found = p1.get(&ka).or_else(|| p2.get(&ki)).copied();
        if want && r.cust_order_no.is_none() && got.is_some() {
            r.cust_order_no = got;
        }
        r.pickup_time = found.or(r.pickup_time);
    }
}

// ------------------------------------------------------------------ statuses

fn ready_time(r: &Row) -> Option<Dt> {
    if r.rts_time.is_some() && r.rts_exact.unwrap_or(false) {
        r.rts_time
    } else {
        r.processed_time
    }
}

fn on_time(cond: Option<bool>) -> &'static str {
    if cond.unwrap_or(false) { "On Time" } else { "Late" }
}

fn le(a: Option<Dt>, b: Option<Dt>) -> Option<bool> {
    Some(a? <= b?)
}

/// Process / pickup status and the TAT result as of `as_of`, rows sorted by order time (Python `apply_status`).
pub fn apply_status(rows: &mut [Row], as_of: Dt) {
    let today = day_start(as_of.date());
    for r in rows.iter_mut() {
        let dl = r.dispatch_deadline;
        let due = dl.map(|d| trunc_day(d) + TimeDelta::seconds(23 * 3600 + 59 * 60 + 59));
        let (rts, pick) = (r.rts_time, r.pickup_time);
        let process = if rts.is_none() && pick.is_none() {
            "Not Processed"
        } else if rts.is_none() {
            on_time(le(pick, due))
        } else {
            on_time(le(rts, due))
        };
        let item = r.oms_item_status.clone().unwrap_or_default();
        let courier = r.courier_status.as_deref();
        let ready = ready_time(r);
        let pickup = if pick.is_some() {
            on_time(le(pick, dl))
        } else if CANCEL.is_match(&item) || courier == Some("CANCELLED") {
            "Cancelled"
        } else if !NOT_PICKED_COURIER_STATUSES.contains(&courier.unwrap_or("None")) || PICKED_ITEM.is_match(&item) {
            "Picked (Time N/A)"
        } else if ready.is_some_and(|t| trunc_day(t) == today && t.time() >= next_day_after()) {
            NEXT_DAY_PICKUP
        } else {
            "Pending Pickup"
        };
        let open = OPEN_PICKUP.contains(&pickup);
        let result = if pickup == "Cancelled" {
            "CANCELLED"
        } else if open && dl.is_some_and(|d| as_of <= d) {
            "PENDING"
        } else if process != "On Time" || pickup == "Late" || open {
            "NOT CORRECT"
        } else if pickup == "Picked (Time N/A)" {
            "CHECK"
        } else {
            "CORRECT"
        };
        r.process_status = Some(process.into());
        r.pickup_status = Some(pickup.into());
        r.tat_result = Some(result.into());
        r.label_printed = Some(if r.erp_label_time.is_some() { "YES" } else { "NO" }.into());
    }
    sort_nulls_last(rows, |r| r.order_time);
}

/// A stable sort on one time, empty ones last.
pub fn sort_nulls_last<K: Ord>(rows: &mut [Row], k: impl Fn(&Row) -> Option<K>) {
    rows.sort_by(|a, b| match (k(a), k(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

/// True for orders whose OMSGuru data can still change: not invoiced, not processed, or not picked up.
pub fn needs_oms_refresh(r: &Row) -> bool {
    r.invoice_no.as_deref().unwrap_or("nan").starts_with(PENDING_PREFIX)
        || r.rts_time.is_none()
        || r.pickup_status_is(&OPEN_PICKUP)
}

/// Processed, not picked up, not cancelled.
pub fn awaiting_pickup(r: &Row) -> bool {
    let done: Vec<&str> = PICKED.iter().copied().chain(["Cancelled"]).collect();
    !r.pickup_status_is(&done) && r.process_status.as_deref() != Some("Not Processed")
}

/// Awaiting pickup and the deadline has passed.
pub fn pickup_pending(r: &Row, now: Dt) -> bool {
    awaiting_pickup(r) && r.dispatch_deadline.is_some_and(|d| d < now)
}

/// Cancelled after it was processed, never picked up.
pub fn cancelled_unpicked(r: &Row) -> bool {
    r.pickup_status.as_deref() == Some("Cancelled")
        && r.pickup_time.is_none()
        && (r.rts_time.is_some() || r.processed_time.is_some())
}

// ------------------------------------------------------------------ what the run reads from OMSGuru

/// Channel order ids the master already has complete (their order pages are not opened again).
pub fn complete_orders(old_status: &[Row]) -> HashSet<String> {
    old_status
        .iter()
        .filter(|r| !needs_oms_refresh(r))
        .filter_map(|r| r.order_id.clone())
        .collect()
}

/// The master's open pickups from the last `track_days` days but before the window: read from OMSGuru again
/// (Python `open_before`), newest first, at most `cap`.
pub fn open_before(old_status: &[Row], start: Dt, today: Dt, track_days: i64, cap: usize) -> Vec<String> {
    let since = today - TimeDelta::days(track_days);
    let mut picked: Vec<&Row> = old_status
        .iter()
        .filter(|r| awaiting_pickup(r) && r.order_time.is_some_and(|t| t >= since && t < start) && r.order_id.is_some())
        .collect();
    picked.sort_by_key(|r| std::cmp::Reverse(r.order_time));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in picked {
        let id = r.order_id.as_deref().unwrap_or("").trim().to_string();
        if id.is_empty() || ["nan", "none"].contains(&id.to_lowercase().as_str()) || !seen.insert(id.clone()) {
            continue;
        }
        out.push(id);
    }
    out.truncate(cap);
    out
}

/// AWBs to track: this run's OMSGuru lines (not cancelled) and the master's open pickups of the last
/// `track_days` days; picked or cancelled ones are skipped (Python `awbs_to_track`). (AWB, courier) pairs.
pub fn awbs_to_track(o: &[OmsLine], old_status: &[Row], today: Dt, track_days: i64) -> Vec<(String, Option<String>)> {
    let since = today - TimeDelta::days(track_days);
    let mut pairs: Vec<(Option<String>, Option<String>)> = o
        .iter()
        .filter(|l| !CANCEL.is_match(l.item_status.as_deref().unwrap_or("nan")))
        .map(|l| {
            let awb = AWB_HEAD
                .captures(l.awb_tracker.as_deref().unwrap_or("nan"))
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string());
            (awb, l.shipping_company.clone())
        })
        .collect();
    let is_open = |r: &Row| r.pickup_status_is(&OPEN_PICKUP);
    pairs.extend(
        old_status
            .iter()
            .filter(|r| is_open(r) && r.order_time.is_some_and(|t| t >= since))
            .map(|r| (r.awb.clone(), r.courier.clone())),
    );
    let picked: HashSet<String> = old_status
        .iter()
        .filter(|r| !is_open(r))
        .map(|r| r.awb.clone().unwrap_or_else(|| "nan".into()))
        .collect();
    let mut seen = HashSet::new();
    pairs
        .into_iter()
        .filter_map(|(a, c)| {
            let a = a?;
            (a.chars().count() > 3 && !picked.contains(&a) && seen.insert(a.clone())).then_some((a, c))
        })
        .collect()
}

/// `datetime.combine(d, time())` of a day as Polars would print it (used by the reports).
pub fn month_start(d: Dt) -> Dt {
    day_start(d.date().with_day(1).unwrap_or(d.date()))
}
