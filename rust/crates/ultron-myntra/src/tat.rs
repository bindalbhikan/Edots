//! Myntra courier scorecard (Python `src/ultron/workings/myntra_tat/pipeline.py`): each account's pickups (the
//! orders report's fmpu date) against the dispatch SLA (Myntra's pack-by time, else OMSGuru's SLA), as one Telegram
//! message.

use std::collections::HashMap;

use anyhow::Result;
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle, Table, time_text};
use crate::compare::Report;
use crate::pyfmt::round_int;

/// One scored order line.
#[derive(Debug, Clone)]
pub struct Scored {
    pub account: String,
    pub awb: String,
    pub courier: String,
    pub sla: NaiveDateTime,
    pub on_time: bool,
    pub late: bool,
    pub ours: bool,
}

/// One order line of the reports (Python `report_frame`).
#[derive(Debug, Clone)]
pub struct Line {
    pub account: String,
    pub awb: String,
    pub courier: String,
    pub so: String,
    pub created: Option<NaiveDateTime>,
    pub packed: Option<NaiveDateTime>,
    pub pickup: Option<NaiveDateTime>,
    pub cancelled: Option<NaiveDateTime>,
}

pub fn lines(rep: &Table) -> Vec<Line> {
    let t = |r: &[Value], c: &str| bundle::text(rep.cell(r, c)).unwrap_or_default();
    let d = |r: &[Value], c: &str| bundle::time(rep.cell(r, c));
    rep.rows
        .iter()
        .map(|r| Line {
            account: t(r, "account"),
            awb: t(r, "awb"),
            courier: t(r, "courier"),
            so: t(r, "so"),
            created: d(r, "created"),
            packed: d(r, "packed"),
            pickup: d(r, "pickup"),
            cancelled: d(r, "cancelled"),
        })
        .collect()
}

fn in_window(l: &Line, first: NaiveDate, last: NaiveDate) -> bool {
    l.created.is_some_and(|c| first <= c.date() && c.date() <= last) && l.cancelled.is_none()
}

/// The report orders of first..last (not cancelled) that Python counts as the total.
pub fn total(rep: &[Line], first: NaiveDate, last: NaiveDate) -> usize {
    rep.iter().filter(|l| in_window(l, first, last)).count()
}

/// Python `score`.
pub fn score(
    rep: &[Line],
    sla: &HashMap<String, NaiveDateTime>,
    first: NaiveDate,
    last: NaiveDate,
    now: NaiveDateTime,
    api_sla: &HashMap<String, NaiveDateTime>,
) -> Vec<Scored> {
    let mut out: Vec<Scored> = vec![];
    let mut seen: std::collections::HashSet<(String, String)> = Default::default();
    for l in rep.iter().filter(|l| in_window(l, first, last) && !l.awb.is_empty()) {
        let Some(due) = api_sla.get(&l.so).or_else(|| sla.get(&l.awb)).copied() else {
            continue;
        };
        if !seen.insert((l.account.clone(), l.awb.clone())) {
            continue;
        }
        let on_time = l.pickup.is_some_and(|p| p <= due);
        let late = !on_time && (l.pickup.is_some() || due < now);
        let ours = late && l.packed.is_none_or(|p| p > due);
        out.push(Scored {
            account: l.account.clone(),
            awb: l.awb.clone(),
            courier: l.courier.clone(),
            sla: due,
            on_time,
            late,
            ours,
        });
    }
    out
}

fn pct(on: usize, n: usize) -> String {
    if n == 0 {
        "-".into()
    } else {
        format!("{}%", round_int(100.0 * on as f64 / n as f64))
    }
}

/// Python `message`.
pub fn message(df: &[Scored], first: NaiveDate, last: NaiveDate, matched: usize, total: usize) -> String {
    let mut lines = vec![
        format!(
            "🛍 <b>Myntra Courier Pickup · {} - {}</b>",
            first.format("%d %b"),
            last.format("%d %b")
        ),
        "<i>pickup (fmpu) against the OMSGuru SLA, by account and courier</i>".to_string(),
    ];
    let mut table = vec![format!(
        "{:<5}{:<8}{:>5}{:>5}{:>5}",
        "Acct", "Courier", "Ord", "Late", "OnT%"
    )];
    let mut groups: Vec<(String, String, usize, usize, usize)> = vec![];
    for s in df {
        match groups.iter_mut().find(|g| g.0 == s.account && g.1 == s.courier) {
            Some(g) => {
                g.2 += 1;
                g.3 += usize::from(s.on_time);
                g.4 += usize::from(s.late);
            }
            None => groups.push((
                s.account.clone(),
                s.courier.clone(),
                1,
                usize::from(s.on_time),
                usize::from(s.late),
            )),
        }
    }
    groups.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    groups.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.cmp(&a.2)));
    for (acct, courier, size, on, lt) in &groups {
        let short: String = courier.chars().take(7).collect();
        table.push(format!("{acct:<5}{short:<8}{size:>5}{lt:>5}{:>5}", pct(*on, on + lt)));
    }
    let on_all = df.iter().filter(|s| s.on_time).count();
    let late_all = df.iter().filter(|s| s.late).count();
    table.push(format!(
        "{:<13}{:>5}{:>5}{:>5}",
        "Total",
        df.len(),
        late_all,
        pct(on_all, on_all + late_all)
    ));
    let late = late_all;
    let ours = df.iter().filter(|s| s.late && s.ours).count();
    lines.push(format!("<pre>{}</pre>", esc(&table.join("\n"))));
    lines.push(format!(
        "Late: <b>{late}</b> · our side (packed after the SLA) {ours} · courier side {}",
        late - ours
    ));
    lines.push(format!(
        "<i>{matched} of {total} report orders with an SLA (Myntra's pack-by time, else OMSGuru's)</i>"
    ));
    lines.join("\n")
}

fn times(v: Option<&Value>) -> HashMap<String, NaiveDateTime> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((bundle::text(p.get(0)?)?, bundle::time(p.get(1)?)?)))
                .fold(HashMap::new(), |mut m, (k, t)| {
                    m.insert(k, t);
                    m
                })
        })
        .unwrap_or_default()
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-tat");
    let first = b.date("first")?;
    let last = b.date("last")?;
    let now = b.time("now")?;
    let orders = lines(&b.table("rep")?);
    let df = score(
        &orders,
        &times(b.get("sla")),
        first,
        last,
        now,
        &times(b.get("api_sla")),
    );
    let total = total(&orders, first, last);
    rep.value(
        "report orders in the window",
        &json!(total),
        b.get("total").unwrap_or(&Value::Null),
    );
    let py = b.table("scored")?;
    let py_rows: Vec<Value> = py
        .rows
        .iter()
        .map(|r| {
            json!([
                py.cell(r, "account"),
                py.cell(r, "awb"),
                py.cell(r, "sla"),
                py.cell(r, "on_time"),
                py.cell(r, "late"),
                py.cell(r, "ours")
            ])
        })
        .collect();
    let mine: Vec<Value> = df
        .iter()
        .map(|s| json!([s.account, s.awb, time_text(&s.sla), s.on_time, s.late, s.ours]))
        .collect();
    rep.value("scored orders", &Value::Array(mine), &Value::Array(py_rows));
    let notes: Vec<String> = b
        .get("notes")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(bundle::text).collect())
        .unwrap_or_default();
    let mut text = message(&df, first, last, df.len(), total);
    if !notes.is_empty() {
        let n: Vec<String> = notes.iter().map(|n| esc(n)).collect();
        text.push_str(&format!("\n\n⚠️ {}", n.join("\n⚠️ ")));
    }
    rep.text(
        "telegram",
        &text,
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
    );
    Ok(rep)
}
