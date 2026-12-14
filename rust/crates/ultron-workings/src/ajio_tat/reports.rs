//! The Telegram texts and the run summary (Python `telegram_report`, `pickup_pending_report`, `summarize`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, TimeDelta};
use serde::Serialize;
use ultron_core::telegram::esc;

use super::rules::{
    Dt, PICKED, Row, awaiting_pickup, day_start, month_start, pickup_pending, sort_nulls_last, trunc_day,
};

const SHORT_COURIER: [(&str, &str); 8] = [
    ("BLUEDART", "BluDart"),
    ("DELHIVERY", "Delhvry"),
    ("SHADOWFAX", "Shdwfax"),
    ("XPRESSBEES", "XpresBz"),
    ("EKART", "Ekart"),
    ("E-KART", "Ekart"),
    ("VALMO", "Valmo"),
    ("UNKNOWN", "?"),
];

/// Python `str.title()`: a letter after a non-letter upper case, the others lower case.
fn title(s: &str) -> String {
    let mut out = String::new();
    let mut prev = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if prev {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev = true;
        } else {
            out.push(c);
            prev = false;
        }
    }
    out
}

/// A courier in at most 7 characters (Telegram's narrow tables).
pub fn short_courier(name: Option<&str>) -> String {
    let shown = name.filter(|n| !n.is_empty()).unwrap_or("UNKNOWN");
    let key = shown.to_uppercase().replace(' ', "");
    for (k, v) in SHORT_COURIER {
        if key.contains(k) {
            return v.into();
        }
    }
    title(name.unwrap_or("None")).chars().take(7).collect()
}

fn count(rows: &[&Row], f: impl Fn(&Row) -> bool) -> usize {
    rows.iter().filter(|r| f(r)).count()
}

fn summary_block(part: &[&Row], title: &str, now: Dt) -> Vec<String> {
    let proc = |s: &str| count(part, |r| r.process_status.as_deref() == Some(s));
    let mut lines = vec![
        String::new(),
        format!("<b>{title} \u{b7} {} orders</b>", part.len()),
        format!(
            "\u{2705} {} on time \u{b7} \u{23f0} {} late \u{b7} \u{23f3} {} pending",
            proc("On Time"),
            proc("Late"),
            proc("Not Processed")
        ),
    ];
    if part.is_empty() {
        return lines;
    }
    let mut g: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    for r in part {
        let c = r.courier.clone().unwrap_or_else(|| "UNKNOWN".into());
        let picked = r.pickup_status.as_deref().is_some_and(|s| PICKED.contains(&s));
        let not_proc = r.process_status.as_deref() == Some("Not Processed");
        let over = pickup_pending(r, now);
        let e = g.entry(c).or_default();
        e[0] += usize::from(picked);
        e[1] += usize::from(over);
        e[2] += usize::from(!picked && !not_proc && !over);
        e[3] += usize::from(not_proc);
    }
    let rows: Vec<(String, [usize; 4])> = g.into_iter().map(|(c, n)| (short_courier(Some(&c)), n)).collect();
    let mut table = vec![format!(
        "{:<8}{:>5}{:>5}{:>5}{:>5}",
        "Courier", "Done", "Pend", "Due", "Proc"
    )];
    for (c, n) in &rows {
        table.push(format!("{c:<8}{:>5}{:>5}{:>5}{:>5}", n[0], n[1], n[2], n[3]));
    }
    let total: String = (0..4)
        .map(|i| format!("{:>5}", rows.iter().map(|(_, n)| n[i]).sum::<usize>()))
        .collect();
    table.push(format!("{:<8}{total}", "Total"));
    lines.push(format!("<pre>{}</pre>", esc(&table.join("\n"))));
    lines
}

/// Yesterday, today and the month to date (by order day, cancelled orders left out).
pub fn telegram_report(rows: &[Row], now: Dt) -> String {
    let today = day_start(now.date());
    let live: Vec<&Row> = rows
        .iter()
        .filter(|r| r.pickup_status.as_deref() != Some("Cancelled"))
        .collect();
    let on = |day: Dt| -> Vec<&Row> {
        live.iter()
            .copied()
            .filter(|r| r.order_time.is_some_and(|t| trunc_day(t) == day))
            .collect()
    };
    let mut lines = vec![format!(
        "\u{1f4e6} <b>AJIO Dispatch \u{b7} {}</b>",
        today.format("%d %b %Y")
    )];
    for day in [today - TimeDelta::days(1), today] {
        lines.extend(summary_block(
            &on(day),
            &format!("\u{1f4c5} {}", day.format("%d %b")),
            now,
        ));
    }
    let first = month_start(today);
    let month: Vec<&Row> = live
        .iter()
        .copied()
        .filter(|r| {
            r.order_time
                .is_some_and(|t| trunc_day(t) >= first && trunc_day(t) <= today)
        })
        .collect();
    lines.extend(summary_block(
        &month,
        &format!("\u{1f5d3} {} 1-{}", today.format("%B"), today.day()),
        now,
    ));
    lines.extend(
        [
            "",
            "<i>Done = picked up",
            "Pend = not picked up, TAT passed",
            "Due = not picked up, still within TAT",
            "Proc = processing pending</i>",
        ]
        .map(String::from),
    );
    lines.join("\n")
}

fn py_text(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "None".into())
}

/// The pickup pending message as Telegram gets it (lists inline); "" when nothing waits.
pub fn pickup_pending_report(rows: &[Row], now: Dt, track_days: i64, pob: &str) -> String {
    let since = day_start(now.date()) - TimeDelta::days(track_days);
    let mut pend: Vec<Row> = rows
        .iter()
        .filter(|r| awaiting_pickup(r) && r.order_time.is_some_and(|t| t >= since))
        .cloned()
        .collect();
    if pend.is_empty() {
        return String::new();
    }
    let over = |r: &Row| r.dispatch_deadline.is_some_and(|d| d < now);
    // sort by RTS, then courier, then over first: a stable sort per key, the last key first
    sort_nulls_last(&mut pend, |r| r.rts_time);
    sort_nulls_last(&mut pend, |r| r.courier.clone());
    pend.sort_by_key(|r| !over(r));
    let n_over = pend.iter().filter(|r| over(r)).count();
    let n_ticket = pend
        .iter()
        .filter(|r| r.pickup_ticket.as_deref().is_some_and(|t| !t.is_empty()))
        .count();
    let table: Vec<String> = pend
        .iter()
        .map(|r| {
            let awb: String = py_text(&r.awb).chars().take(15).collect();
            let c: String = short_courier(r.courier.as_deref()).chars().take(7).collect();
            format!("{awb:<15} {c:<7} {}", if over(r) { "Over" } else { "Due" })
        })
        .collect();
    let n = pend.len();
    [
        format!("\u{1f4ee} <b>Pickup Pending \u{b7} {n} AWB</b>"),
        format!(
            "\u{1f534} Over (TAT passed) {n_over} \u{b7} \u{1f7e1} Due {} \u{b7} \u{1f3ab} AJIO ticket {n_ticket}",
            n - n_over
        ),
        String::new(),
        format!("<b>Subject:</b> Pickup Pending - POB ID {pob} - {n} shipments"),
        String::new(),
        "Dear Team,".into(),
        "Below shipments are packed and ready, but pickup is still pending. Kindly arrange the pickup today on priority."
            .into(),
        format!("POB ID: {pob}"),
        String::new(),
        format!("<pre>{}</pre>", esc(&format!("{:<15} {:<7} TAT\n{}", "AWB", "Courier", table.join("\n")))),
        "Regards,".into(),
        "Bindal Exports".into(),
    ]
    .join("\n")
}

const TAT_RESULTS: [&str; 5] = ["CORRECT", "NOT CORRECT", "CHECK", "PENDING", "CANCELLED"];
const PROCESS_RESULTS: [&str; 3] = ["On Time", "Late", "Not Processed"];
const PICKUP_RESULTS: [&str; 6] = [
    "On Time",
    "Late",
    "Pending Pickup",
    "Next Day Pickup",
    "Picked (Time N/A)",
    "Cancelled",
];

#[derive(Debug, PartialEq, Serialize)]
pub struct CourierLine {
    #[serde(rename = "Courier")]
    pub courier: String,
    #[serde(rename = "Orders")]
    pub orders: usize,
    #[serde(rename = "Pickup On Time")]
    pub on_time: usize,
    #[serde(rename = "Pickup Late")]
    pub late: usize,
    #[serde(rename = "Pending Pickup")]
    pub pending: usize,
    #[serde(rename = "Picked (Time N/A)")]
    pub picked_na: usize,
    #[serde(rename = "On Time %")]
    pub on_time_pct: f64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Summary {
    pub total: usize,
    pub tat: BTreeMap<String, usize>,
    pub process: BTreeMap<String, usize>,
    pub pickup: BTreeMap<String, usize>,
    pub tat_pct: f64,
    pub pickup_pct: f64,
    pub couriers: Vec<CourierLine>,
}

fn pct(a: usize, b: usize) -> f64 {
    if b == 0 { 0.0 } else { a as f64 / b as f64 }
}

/// Counts for the summary tab and the dashboard (Python `summarize`).
pub fn summarize(rows: &[Row]) -> Summary {
    let all: Vec<&Row> = rows.iter().collect();
    let by = |list: &[&str], f: fn(&Row) -> &Option<String>| -> BTreeMap<String, usize> {
        list.iter()
            .map(|k| ((*k).to_string(), count(&all, |r| f(r).as_deref() == Some(*k))))
            .collect()
    };
    let tat = by(&TAT_RESULTS, |r| &r.tat_result);
    let process = by(&PROCESS_RESULTS, |r| &r.process_status);
    let pickup = by(&PICKUP_RESULTS, |r| &r.pickup_status);
    let names: BTreeSet<String> = rows
        .iter()
        .map(|r| r.courier.clone().unwrap_or_else(|| "UNKNOWN".into()))
        .collect();
    let couriers = names
        .into_iter()
        .map(|c| {
            let mine: Vec<&Row> = rows
                .iter()
                .filter(|r| r.courier.clone().unwrap_or_else(|| "UNKNOWN".into()) == c)
                .collect();
            let k = |s: &str| count(&mine, |r| r.pickup_status.as_deref() == Some(s));
            let (on, late, pend) = (k("On Time"), k("Late"), k("Pending Pickup"));
            CourierLine {
                courier: c,
                orders: mine.len(),
                on_time: on,
                late,
                pending: pend,
                picked_na: k("Picked (Time N/A)"),
                on_time_pct: pct(on, on + late + pend),
            }
        })
        .collect();
    let g = |m: &BTreeMap<String, usize>, k: &str| m.get(k).copied().unwrap_or(0);
    Summary {
        total: rows.len(),
        tat_pct: pct(g(&tat, "CORRECT"), g(&tat, "CORRECT") + g(&tat, "NOT CORRECT")),
        pickup_pct: pct(
            g(&pickup, "On Time"),
            g(&pickup, "On Time") + g(&pickup, "Late") + g(&pickup, "Pending Pickup"),
        ),
        tat,
        process,
        pickup,
        couriers,
    }
}
