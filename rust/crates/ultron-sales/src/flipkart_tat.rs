//! Flipkart dispatch TAT (Python `src/ultron/workings/flipkart_tat/pipeline.py`): the AJIO TAT rules
//! (`ultron_workings::ajio_tat`) on the Flipkart channel, with Flipkart's SLA Date as the deadline. The shadow reruns
//! the rules on what the Python run read (the master, OMSGuru, Ekart tracking) and compares the master cell for cell,
//! the merge counts, the summary and the Telegram text.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use serde_json::{Value, json};
use ultron_workings::ajio_tat::bundle::{self, Bundle, Table};
use ultron_workings::ajio_tat::reports::{summarize, telegram_report};
use ultron_workings::ajio_tat::rules::{
    self, Dt, Row, apply_status, apply_tracking, awbs_to_track, build_report, complete_orders, day_start, merge_master,
    parse_oms, prepare_events,
};

use crate::compare::{Grid, Report};

pub const AREA: &str = "FLIPKART";
pub const MASTER_NAME: &str = "FLIPKART_TAT_MASTER.xlsx";

/// Invoice No (OMSGuru's input identifier) -> the order's SLA Date, the first line of each invoice (Python
/// `sla_deadlines`).
pub fn sla_deadlines(o: &Table) -> HashMap<String, Dt> {
    let (inv, sla) = (o.text("Input Identifier"), o.text("SLA Date"));
    let mut seen = HashSet::new();
    let mut out = HashMap::new();
    for (i, s) in inv.into_iter().zip(sla) {
        let i = i.unwrap_or_default();
        if !seen.insert(i.clone()) {
            continue;
        }
        if let Some(t) = parse_oms(s.as_deref()) {
            out.insert(i, t);
        }
    }
    out
}

/// The run's master after the rules (Python's `df`), the as-of time, and the merge counts.
pub struct Outcome {
    pub rows: Vec<Row>,
    pub as_of: Dt,
    pub stats: Value,
}

pub fn rerun(b: &Bundle, r: &mut Report) -> Result<Outcome> {
    let track_days = b.num("TRACK_DAYS", 15);
    let old = bundle::rows(&b.table("old"));
    let status_now = b.time("status_now")?;
    let mut old_status = old.clone();
    if !old_status.is_empty() {
        apply_status(&mut old_status, status_now);
    }
    let today = day_start(status_now.date());
    let mut skip: Vec<String> = complete_orders(&old_status).into_iter().collect();
    skip.sort();
    r.list("orders skipped as complete", &b.strings("skip"), &skip, false);

    let ot = b.table("oms_orders");
    let o = bundle::oms_lines(&ot);
    let hist = bundle::oms_hist(&b.table("oms_hist"));
    let pairs: Vec<String> = awbs_to_track(&o, &old_status, today, track_days)
        .into_iter()
        .map(|(a, c)| format!("{a} | {}", c.unwrap_or_default()))
        .collect();
    let t = b.table("track_pairs");
    let py_pairs: Vec<String> = t
        .text("AWB")
        .into_iter()
        .zip(t.text("Courier"))
        .map(|(a, c)| format!("{} | {}", a.unwrap_or_default(), c.unwrap_or_default()))
        .collect();
    r.list("AWBs tracked", &py_pairs, &pairs, true);
    let summ = bundle::summaries(&b.table("track_summary"));
    let ev = prepare_events(bundle::events(&b.table("track_events")));

    let build_now = b.time("build_now")?;
    let (mut new, mut as_of) = if o.is_empty() {
        (Vec::new(), build_now)
    } else {
        build_report(&o, &hist, &summ, &ev, build_now)
    };
    let sla = sla_deadlines(&ot);
    for row in &mut new {
        row.dispatch_deadline = row.invoice_no.as_ref().and_then(|i| sla.get(i)).copied();
    }
    let (mut rows, stats) = merge_master(old, new);
    apply_tracking(&mut rows, &summ, &ev);
    if let Some(m) = ev.iter().filter_map(|e| e.ts).max() {
        as_of = as_of.max(m);
    }
    if let Some(t) = b.opt_time("old_as_of") {
        as_of = as_of.max(t);
    }
    apply_status(&mut rows, as_of);
    let stats = json!({"new": stats.new, "updated": stats.updated, "kept (not in input)": stats.kept,
                       "pending rows replaced by invoice": stats.pending_replaced,
                       "duplicates removed": stats.duplicates_removed});
    Ok(Outcome { rows, as_of, stats })
}

/// The master rows as a grid keyed by invoice (cells as the bundle writes them).
pub fn master_grid(rows: &[Row]) -> Grid {
    let mut g = Grid::new();
    for (i, x) in rows.iter().enumerate() {
        let k = x.invoice_no.clone().unwrap_or_else(|| format!("(row {})", i + 1));
        let cells: BTreeMap<String, Value> = x
            .cells()
            .into_iter()
            .map(|(c, v)| (c.to_string(), v.show().map_or(Value::Null, Value::String)))
            .collect();
        g.insert(k, cells);
    }
    g
}

/// A recorded master as the same grid (only the master's columns, every cell as text).
pub fn python_master_grid(t: &Table) -> (Grid, Vec<String>) {
    let inv = t.text("Invoice No");
    let cols: Vec<&str> = rules::DATA_COLS
        .iter()
        .chain(rules::STATUS_COLS.iter())
        .copied()
        .collect();
    let by_col: Vec<Vec<Option<String>>> = cols.iter().map(|c| t.text(c)).collect();
    let mut g = Grid::new();
    let mut keys = Vec::new();
    for i in 0..t.len() {
        let k = inv[i].clone().unwrap_or_else(|| format!("(row {})", i + 1));
        let cells = cols
            .iter()
            .zip(&by_col)
            .map(|(c, v)| ((*c).to_string(), v[i].clone().map_or(Value::Null, Value::String)))
            .collect();
        keys.push(k.clone());
        g.insert(k, cells);
    }
    (g, keys)
}

pub fn report_text(rows: &[Row], now: Dt, errors: i64) -> String {
    let s = summarize(rows);
    let mut report = telegram_report(rows, now).replacen("AJIO Dispatch", "Flipkart Dispatch", 1);
    report.push_str(&format!(
        "\n\nTAT {:.1}% \u{b7} sheet: AGENT WORK/{AREA}/{MASTER_NAME}",
        s.tat_pct * 100.0
    ));
    if errors > 0 {
        report.push_str(&format!(
            "\n\u{26a0}\u{fe0f} {errors} order page / tracking lookups failed (they keep their last status)"
        ));
    }
    report
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("flipkart-tat");
    let out = rerun(b, &mut r)?;
    let py_as_of = b.time("as_of")?;
    r.add(
        "as of",
        py_as_of == out.as_of,
        if py_as_of == out.as_of {
            "same time".into()
        } else {
            "times differ".into()
        },
        json!({"python": rules::fmt_time(py_as_of), "rust": rules::fmt_time(out.as_of)}),
    );
    let (py_grid, py_keys) = python_master_grid(&b.table("final"));
    r.grid("master", &py_grid, &master_grid(&out.rows));
    let rs_keys: Vec<String> = out
        .rows
        .iter()
        .enumerate()
        .map(|(i, x)| x.invoice_no.clone().unwrap_or_else(|| format!("(row {})", i + 1)))
        .collect();
    r.list("master row order", &py_keys, &rs_keys, true);
    r.value(
        "merge counts",
        &b.get("stats").cloned().unwrap_or(Value::Null),
        &out.stats,
    );
    r.value(
        "summary counts",
        &b.get("summary").cloned().unwrap_or(Value::Null),
        &serde_json::to_value(summarize(&out.rows))?,
    );
    let errors = b.get("errors").and_then(Value::as_i64).unwrap_or(0);
    r.text(
        "Telegram report",
        b.get("telegram_report").and_then(Value::as_str).unwrap_or_default(),
        &report_text(&out.rows, b.time("report_now")?, errors),
    );
    Ok(r)
}
