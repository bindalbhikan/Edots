//! The shadow run: the Rust rules on the inputs a Python run recorded, compared with what Python made of them.
//! Nothing is sent anywhere: no ticket, comment, Drive upload or Telegram message. The live part (opt-in) only
//! logs in to OMSGuru and reads (GET) the order searches and pages the Python run read one by one.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::TimeDelta;
use serde::Serialize;
use serde_json::{Value, json};

use super::bundle::{self, Bundle};
use super::reports::{pickup_pending_report, summarize, telegram_report};
use super::rules::{
    self, Row, apply_ajio_report, apply_erp_labels, apply_status, apply_tracking, awbs_to_track, build_report,
    complete_orders, day_start, dispatch_deadlines, merge_master, open_before, prepare_events,
};
use super::tickets::{self, TicketRules};

/// Cell differences listed in full (the count is always whole).
const LIST_CAP: usize = 200;

/// One comparison: `summary` holds counts only (it may go to a public log); `detail` names orders and goes only to
/// the encrypted output.
#[derive(Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub same: bool,
    pub summary: String,
    pub detail: Value,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
    pub live: Option<Value>,
}

impl Report {
    fn add(&mut self, name: &str, same: bool, summary: String, detail: Value) {
        self.checks.push(Check {
            name: name.into(),
            same,
            summary,
            detail,
        });
    }

    pub fn differences(&self) -> usize {
        self.checks.iter().filter(|c| !c.same).count()
    }

    /// One line per check, counts only: safe for a public log.
    pub fn public_lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .checks
            .iter()
            .map(|c| format!("{} {}: {}", if c.same { "same" } else { "DIFF" }, c.name, c.summary))
            .collect();
        if let Some(live) = &self.live {
            out.push(format!(
                "live: {}",
                live.get("summary").and_then(Value::as_str).unwrap_or("not run")
            ));
        }
        out
    }
}

fn list_same(name: &str, r: &mut Report, python: &[String], rust: &[String], ordered: bool) {
    let (p, q): (HashSet<&String>, HashSet<&String>) = (python.iter().collect(), rust.iter().collect());
    let only_py: Vec<&&String> = p.difference(&q).collect();
    let only_rs: Vec<&&String> = q.difference(&p).collect();
    let order = python == rust;
    let same = only_py.is_empty() && only_rs.is_empty() && python.len() == rust.len() && (order || !ordered);
    r.add(
        name,
        same,
        format!(
            "python {}, rust {}, only python {}, only rust {}{}",
            python.len(),
            rust.len(),
            only_py.len(),
            only_rs.len(),
            if order { "" } else { ", order differs" }
        ),
        json!({"only_python": only_py, "only_rust": only_rs}),
    );
}

fn text_same(name: &str, r: &mut Report, python: &str, rust: &str) {
    let (p, q): (Vec<&str>, Vec<&str>) = (python.lines().collect(), rust.lines().collect());
    let first = (0..p.len().max(q.len())).find(|&i| p.get(i) != q.get(i));
    r.add(
        name,
        first.is_none(),
        match first {
            None => format!("{} lines", p.len()),
            Some(i) => format!(
                "python {} lines, rust {} lines, first difference at line {}",
                p.len(),
                q.len(),
                i + 1
            ),
        },
        match first {
            None => Value::Null,
            Some(i) => json!({"line": i + 1, "python": p.get(i), "rust": q.get(i)}),
        },
    );
}

/// The master after the run, cell by cell and in row order.
fn master_same(r: &mut Report, python: &bundle::Table, rust: &[Row]) {
    let inv_col = python.text("Invoice No");
    let key = |inv: &Option<String>, i: usize| inv.clone().unwrap_or_else(|| format!("(row {})", i + 1));
    let py_rows: HashMap<String, usize> = inv_col.iter().enumerate().map(|(i, v)| (key(v, i), i)).collect();
    let rs_keys: Vec<String> = rust.iter().enumerate().map(|(i, x)| key(&x.invoice_no, i)).collect();
    let py_keys: Vec<String> = inv_col.iter().enumerate().map(|(i, v)| key(v, i)).collect();
    let rs_set: HashSet<&String> = rs_keys.iter().collect();
    let missing: Vec<&String> = py_keys.iter().filter(|k| !rs_set.contains(k)).collect();
    let extra: Vec<&String> = rs_keys.iter().filter(|k| !py_rows.contains_key(*k)).collect();
    let mut cells = Vec::new();
    let mut n_cells = 0usize;
    let mut by_col: HashMap<&'static str, usize> = HashMap::new();
    for (k, x) in rs_keys.iter().zip(rust) {
        let Some(&i) = py_rows.get(k) else { continue };
        for (col, cell) in x.cells() {
            let want = python
                .columns
                .iter()
                .position(|c| c == col)
                .and_then(|j| python.rows[i].get(j))
                .and_then(bundle::text);
            let got = cell.show();
            if want != got {
                n_cells += 1;
                *by_col.entry(col).or_default() += 1;
                if cells.len() < LIST_CAP {
                    cells.push(json!({"invoice": k, "column": col, "python": want, "rust": got}));
                }
            }
        }
    }
    let order = py_keys == rs_keys;
    let mut cols: Vec<String> = by_col.iter().map(|(c, n)| format!("{c} {n}")).collect();
    cols.sort();
    r.add(
        "master",
        n_cells == 0 && missing.is_empty() && extra.is_empty() && order,
        format!(
            "python {} rows, rust {} rows, {} cells differ{}{}{}",
            py_keys.len(),
            rs_keys.len(),
            n_cells,
            if cols.is_empty() {
                String::new()
            } else {
                format!(" ({})", cols.join(", "))
            },
            if missing.is_empty() && extra.is_empty() {
                String::new()
            } else {
                format!(", rows only in python {}, only in rust {}", missing.len(), extra.len())
            },
            if order { "" } else { ", row order differs" }
        ),
        json!({"cells": cells, "rows_only_python": missing, "rows_only_rust": extra}),
    );
}

/// The Rust rules on the bundle's inputs, compared with Python's results.
pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::default();
    let track_days = b.num("TRACK_DAYS", 15);

    // 1) the master as loaded, and what the run read again from OMSGuru
    let old = bundle::rows(&b.table("old"));
    let status_now = b.time("status_now")?;
    let mut old_status = old.clone();
    if !old_status.is_empty() {
        apply_status(&mut old_status, status_now);
    }
    let today = day_start(status_now.date());
    let mut skip: Vec<String> = complete_orders(&old_status).into_iter().collect();
    skip.sort();
    list_same("orders skipped as complete", &mut r, &b.strings("skip"), &skip, false);
    let window = b.need("window")?.as_array().context("window is not a list")?;
    let start = window.first().and_then(bundle::time).context("window start")?;
    let mut extra = b.strings("orders_arg");
    let cap = usize::try_from(b.num("TAT_OPEN_RECHECK_CAP", 300)).unwrap_or(300);
    extra.extend(open_before(&old_status, start, today, track_days, cap));
    list_same("open pickups read again", &mut r, &b.strings("extra"), &extra, false);

    // 2) OMSGuru and courier tracking as Python read them
    let o = bundle::oms_lines(&b.table("oms_orders"));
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
    list_same("AWBs tracked", &mut r, &py_pairs, &pairs, true);
    let summ = bundle::summaries(&b.table("track_summary"));
    let ev = prepare_events(bundle::events(&b.table("track_events")));

    // 3) merge and rules
    let build_now = b.time("build_now")?;
    let (new, mut as_of) = if o.is_empty() {
        (Vec::new(), build_now)
    } else {
        build_report(&o, &hist, &summ, &ev, build_now)
    };
    let (mut rows, stats) = merge_master(old, new);
    dispatch_deadlines(&mut rows);
    apply_tracking(&mut rows, &summ, &ev);
    if let Some(m) = ev.iter().filter_map(|e| e.ts).max() {
        as_of = as_of.max(m);
    }
    if let Some(t) = b.opt_time("old_as_of") {
        as_of = as_of.max(t);
    }
    if b.has("erp_labels") {
        apply_erp_labels(&mut rows, &bundle::labels(b.get("erp_labels")));
    }
    if b.has("ajio_report") {
        let since = b.time("ajio_now")? - TimeDelta::days(b.num("AJIO_PICKUP_DAYS", 30));
        apply_ajio_report(&mut rows, &bundle::ajio_lines(&b.table("ajio_report")), Some(since));
    }
    let py_as_of = b.time("as_of")?;
    r.add(
        "as of",
        py_as_of == as_of,
        if py_as_of == as_of {
            "same time".into()
        } else {
            "times differ".into()
        },
        json!({"python": rules::fmt_time(py_as_of), "rust": rules::fmt_time(as_of)}),
    );
    apply_status(&mut rows, as_of);

    // 4) pickup tickets: the decisions only
    if b.has("tickets") && b.has("ticket_ids") {
        let tr = TicketRules {
            track_days,
            only_over: ["1", "true", "yes"].contains(&b.setting("TICKET_ONLY_OVER").to_lowercase().as_str()),
            grace_hours: b.num("TICKET_GRACE_HOURS", 24),
            cap: b.num("TICKET_CAP", 200),
            follow_cap: b.num("TICKET_FOLLOWUP_CAP", 40),
        };
        let mut ids: HashMap<String, Vec<String>> = bundle::ticket_ids(b.get("ticket_ids")).into_iter().collect();
        let now = b.time("tickets_now")?;
        let cands = tickets::candidates(&rows, now, &tr);
        let done = b
            .get("ticket_done")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !cands.is_empty() {
            let decided = tickets::decide(
                &cands,
                &ids,
                &bundle::string_map(b.get("courier_check")),
                &bundle::flag_map(b.get("followup_due")),
                &tr,
            );
            tickets_same(&mut r, &done, &decided, b.has("ticket_done"));
        } else {
            r.add(
                "ticket decisions",
                done.is_empty(),
                format!("python {}, rust 0 candidates", done.len()),
                Value::Null,
            );
        }
        if b.has("ticket_done") || cands.is_empty() {
            for d in &done {
                if let (Some(oid), Some(tid)) = (
                    d.get("Order ID").and_then(bundle::text),
                    d.get("New").and_then(bundle::text),
                ) {
                    let v = ids.entry(oid).or_default();
                    if !v.contains(&tid) {
                        v.push(tid);
                    }
                }
            }
            tickets::add_ticket_ids(&mut rows, &ids);
        }
    }

    // 5) results
    master_same(&mut r, &b.table("final"), &rows);
    let py_stats = b.get("stats").cloned().unwrap_or(Value::Null);
    let rs_stats = json!({"new": stats.new, "updated": stats.updated, "kept (not in input)": stats.kept,
                          "pending rows replaced by invoice": stats.pending_replaced,
                          "duplicates removed": stats.duplicates_removed});
    r.add(
        "merge counts",
        py_stats == rs_stats,
        format!("python {py_stats}, rust {rs_stats}"),
        Value::Null,
    );
    let report_now = b.time("report_now")?;
    text_same(
        "Telegram report",
        &mut r,
        b.get("telegram_report").and_then(Value::as_str).unwrap_or_default(),
        &telegram_report(&rows, report_now),
    );
    let pob = b.get("pob").and_then(bundle::text).unwrap_or_default();
    text_same(
        "pickup pending message",
        &mut r,
        b.get("pending_report").and_then(Value::as_str).unwrap_or_default(),
        &pickup_pending_report(&rows, report_now, track_days, &pob),
    );
    let s = serde_json::to_value(summarize(&rows))?;
    let py_s = b.get("summary").cloned().unwrap_or(Value::Null);
    r.add(
        "summary counts",
        s == py_s,
        if s == py_s {
            "same".into()
        } else {
            "counts differ".into()
        },
        if s == py_s {
            Value::Null
        } else {
            json!({"python": py_s, "rust": s})
        },
    );
    Ok(r)
}

fn tickets_same(r: &mut Report, python: &[Value], rust: &[tickets::Decision], python_done: bool) {
    let field = |v: &Value, k: &str| v.get(k).and_then(bundle::text).unwrap_or_default();
    let py: HashMap<String, &Value> = python.iter().map(|v| (field(v, "Order ID"), v)).collect();
    let mut diffs = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for d in rust {
        *counts.entry(d.decision.clone()).or_default() += 1;
        let Some(p) = py.get(&d.order_id) else {
            diffs.push(json!({"order": d.order_id, "python": null, "rust": d.decision}));
            continue;
        };
        let want = tickets::python_decision(&field(p, "Result"));
        let same = want == d.decision
            && field(p, "AWB") == d.awb
            && field(p, "Courier") == d.courier
            && (d.decision == "raise" || field(p, "Ticket") == d.ticket)
            && field(p, "Courier Site") == d.courier_site
            && p.get("Cancelled").and_then(Value::as_bool).unwrap_or(false) == d.cancelled;
        if !same {
            diffs.push(json!({"order": d.order_id, "python": p, "rust": d}));
        }
    }
    let rs_ids: HashSet<&String> = rust.iter().map(|d| &d.order_id).collect();
    for k in py.keys().filter(|k| !rs_ids.contains(k)) {
        diffs.push(json!({"order": k, "python": py[k], "rust": null}));
    }
    let mut c: Vec<String> = counts.iter().map(|(k, n)| format!("{k} {n}")).collect();
    c.sort();
    let n = diffs.len();
    r.add(
        "ticket decisions",
        n == 0 && python_done,
        format!(
            "python {} orders, rust {} ({}), {} differ{}",
            python.len(),
            rust.len(),
            c.join(", "),
            n,
            if python_done {
                ""
            } else {
                "; the Python run stopped before deciding"
            }
        ),
        json!({"differences": diffs.into_iter().take(LIST_CAP).collect::<Vec<_>>(), "rust": rust}),
    );
}

/// Live and read-only: the open pickups' OMSGuru searches side by side (GET only, a timed-out read tried again),
/// then their order pages, compared with what the Python run found reading them one by one.
pub fn live(b: &Bundle, workers: usize) -> Result<Value> {
    use ultron_portals::omsguru::Client;
    let extra = b.strings("extra");
    if extra.is_empty() {
        return Ok(json!({"summary": "no open pickups to read again"}));
    }
    let mut client = Client::from_env().context("OMSGuru")?;
    client.workers = workers.max(1);
    client.login()?;
    let mut whs: Vec<String> = b
        .setting("OMSGURU_WAREHOUSE_IDS")
        .split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    if whs.is_empty() {
        whs = client.warehouses()?.into_keys().collect();
    }
    let t0 = Instant::now();
    let mut ids: Vec<String> = Vec::new();
    let mut errors = Vec::new();
    for wh in if whs.is_empty() { vec![String::new()] } else { whs } {
        if !wh.is_empty() {
            client.set_warehouse(&wh)?;
        }
        let (found, errs) = client.search_many(&extra, "order");
        errors.extend(errs);
        for i in found {
            if !ids.contains(&i) {
                ids.push(i);
            }
        }
    }
    let search_s = t0.elapsed().as_secs_f64();
    let t1 = Instant::now();
    let (lines, _hist, page_errors) = client.fetch_orders(&ids);
    let pages_s = t1.elapsed().as_secs_f64();
    let py_ids = b.strings("extra_ids");
    let (p, q): (HashSet<&String>, HashSet<&String>) = (py_ids.iter().collect(), ids.iter().collect());
    let want: HashSet<String> = extra.iter().cloned().collect();
    let py_orders: HashSet<String> = bundle::oms_lines(&b.table("oms_orders"))
        .into_iter()
        .filter_map(|l| l.channel_order_id)
        .filter(|c| want.contains(c))
        .collect();
    let rs_orders: HashSet<String> = lines
        .iter()
        .map(|l| l.channel_order_id.clone())
        .filter(|c| want.contains(c))
        .collect();
    let py_s = b.get("extra_search_seconds").and_then(Value::as_f64);
    Ok(json!({
        "summary": format!(
            "{} open pickups searched on {} workers in {:.1} s (python {}), {} order pages in {:.1} s; \
             orders found python {}, rust {}, only python {}, only rust {}; {} search and {} page errors",
            extra.len(), client.workers, search_s,
            py_s.map_or("not recorded".into(), |s| format!("{s:.1} s")),
            ids.len(), pages_s, p.len(), q.len(), p.difference(&q).count(), q.difference(&p).count(),
            errors.len(), page_errors.len()),
        "search_seconds": search_s,
        "pages_seconds": pages_s,
        "python_search_seconds": py_s,
        "orders_with_lines": {"python": py_orders.len(), "rust": rs_orders.len(),
                              "only_python": py_orders.difference(&rs_orders).collect::<Vec<_>>(),
                              "only_rust": rs_orders.difference(&py_orders).collect::<Vec<_>>()},
        "only_python_ids": p.difference(&q).collect::<Vec<_>>(),
        "only_rust_ids": q.difference(&p).collect::<Vec<_>>(),
        "errors": errors.iter().chain(&page_errors).take(LIST_CAP).collect::<Vec<_>>(),
    }))
}
