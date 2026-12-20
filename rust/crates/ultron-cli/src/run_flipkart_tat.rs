//! `ultron run flipkart-tat` (workings/flipkart_tat/pipeline.py, 6 PM daily): the AJIO TAT working on the Flipkart
//! channel, sheet only. The master (FLIPKART_TAT_MASTER.xlsx in Drive AGENT WORK/FLIPKART) is read; OMSGuru's
//! Flipkart orders of the last FK_TAT_DAYS days are read warehouse by warehouse (orders the master has complete left
//! unopened); the AWBs whose pickup is not confirmed are tracked on the couriers' sites (`ajio_tat::tracking`, Chrome's
//! TLS); the shadow's rules (`ultron_sales::flipkart_tat`: the AJIO TAT rules with Flipkart's SLA Date as the
//! deadline) build and merge the master; the master is written with Flipkart's Summary title and rule
//! (`ajio_tat::book::write_titled`) and put back on Drive; the Telegram summary goes out. No ticket, no form.
//!
//! A rehearsal runs after the Python run has put its master on Drive. It starts from the master as the Python run
//! read it (bundle `old`, `old_as_of`) with the Python run's clocks, reads OMSGuru and the couriers itself, and
//! compares the orders skipped, the order lines, the AWBs tracked and their tracking, the as-of time, the merge
//! counts, the master, the summary, the lookup failures and the Telegram text with the Python run's bundle
//! (`output/shadow/flipkart-tat/bundle.json`). Nothing is uploaded or sent.
//!
//! Not in Rust (exit 2, Python runs it): `--no-drive` (the master kept in output/ only) and `--no-telegram` (Python
//! still uploads the master with it).

use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::{csv_list, num};
use ultron_core::drive::{Drive, DriveFile, XLSX, agent_folder};
use ultron_portals::omsguru::Client;
use ultron_sales::flipkart_tat::{AREA, MASTER_NAME, report_text, sla_deadlines};
use ultron_workings::ajio_tat::book;
use ultron_workings::ajio_tat::bundle::{self, Table};
use ultron_workings::ajio_tat::reports::summarize;
use ultron_workings::ajio_tat::rules::{
    Dt, apply_status, apply_tracking, awbs_to_track, build_report, complete_orders, day_start, fmt_time, merge_master,
};
use ultron_workings::ajio_tat::tracking::{self, Job};

use crate::run::{Ctx, python_bundle};
use crate::run_ajio_tat::{fetch_window, hist_table, orders_table, read_master, row_json, warehouse_ids};

pub const TITLE: &str = "Flipkart Dispatch TAT Summary";
pub const RULE: &str = "Rule: dispatch by Flipkart's SLA (OMSGuru SLA Date, usually 4 PM): processing by the end of that \
                        day, Ekart pickup (first movement scan) by the SLA time.";

/// A clock the Python run recorded (a rehearsal uses it), else now.
fn clock(bundle: &Option<Value>, key: &str) -> Dt {
    bundle
        .as_ref()
        .and_then(|b| b.get(key))
        .and_then(bundle::time)
        .unwrap_or_else(|| Local::now().naive_local())
}

/// The OMSGuru window: `--from` (else today minus `--days` / FK_TAT_DAYS) to `--to` (else today), end exclusive.
fn window(ctx: &Ctx, today: Dt) -> Result<(Dt, Dt)> {
    let days = match ctx.opts.get("days") {
        Some(d) => d.parse::<i64>().context("--days needs a whole number")?,
        None => num("FK_TAT_DAYS", 4),
    };
    let day_of = |k: &str| -> Result<Option<Dt>> {
        ctx.opts
            .get(k)
            .map(|d| {
                NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .map(day_start)
                    .with_context(|| format!("--{k} YYYY-MM-DD"))
            })
            .transpose()
    };
    let end = day_of("to")?.unwrap_or(today) + TimeDelta::days(1);
    let start = day_of("from")?.unwrap_or(today - TimeDelta::days(days));
    Ok((start, end))
}

/// The run's master written and checked: the file read back must hold every row (Python `save_master_xlsx`).
fn save_master(rows: &[ultron_workings::ajio_tat::rules::Row], path: &Path, note: &str, as_of: Dt) -> Result<()> {
    let tmp = path.with_file_name("FLIPKART_TAT_MASTER_tmp.xlsx");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    book::write_titled(rows, &tmp, note, Some(as_of), &summarize(rows), TITLE, RULE)?;
    if read_master(&tmp)?.0.len() != rows.len() {
        bail!(
            "New master failed verification; old master left unchanged ({})",
            tmp.display()
        );
    }
    std::fs::rename(&tmp, path)?;
    println!("Master xlsx saved: {}", path.display());
    Ok(())
}

/// workings/flipkart_tat/pipeline.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    if ctx.opts.contains_key("no-drive") {
        println!("rust run flipkart-tat: --no-drive keeps the master in output/ only: Python runs it");
        return Ok(2);
    }
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    if ctx.rehearse && bundle.is_none() {
        println!(
            "rehearsal {}: no Python bundle (the master the Python run read is needed): nothing done",
            ctx.bot
        );
        return Ok(0);
    }
    let track_days = num("TRACK_DAYS", 15);
    let work = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;
    let drive = Drive::connect().context("Drive")?;
    let shown = format!("AGENT WORK/{AREA}");
    let folder = agent_folder(&drive, &[AREA], !ctx.holding())?;
    let found = match &folder {
        Some(f) => f.children()?.remove(MASTER_NAME),
        None if ctx.holding() => None,
        None => bail!("Drive folder {shown} not found"),
    };
    let mut master_file = found
        .as_ref()
        .and_then(|f| f["id"].as_str())
        .map(|id| DriveFile::new(&drive, id));
    if master_file.is_none() {
        println!("No {MASTER_NAME} in {shown} yet: it will be created");
    }

    // 1) the master
    let path = work.join("drive").join(MASTER_NAME);
    let (old, old_as_of) = match &bundle {
        Some(b) => {
            if let Some(f) = master_file.as_mut() {
                // the file the Python run put on Drive: its invoices read back as it wrote them
                let read = f.download(&path, false).and_then(|p| read_master(&p));
                let theirs = Table::from_value(&b["final"]).text("Invoice No");
                let same = read
                    .as_ref()
                    .is_ok_and(|(rows, _)| rows.iter().map(|r| r.invoice_no.clone()).collect::<Vec<_>>() == theirs);
                println!(
                    "rehearsal {} master read back: {}",
                    ctx.bot,
                    if same { "same" } else { "differs" }
                );
            }
            (
                bundle::rows(&Table::from_value(&b["old"])),
                b.get("old_as_of").and_then(bundle::time),
            )
        }
        None => match master_file.as_mut() {
            Some(f) => {
                f.download(&path, true)?;
                read_master(&path)?
            }
            None => (Vec::new(), None),
        },
    };
    println!("Master loaded: {} orders", old.len());

    // 2) OMSGuru: order pages only for orders that are new or still open
    let status_now = clock(&bundle, "status_now");
    let mut old_status = old.clone();
    if !old_status.is_empty() {
        apply_status(&mut old_status, status_now);
    }
    let complete = complete_orders(&old_status);
    let today = day_start(status_now.date());
    let (start, end) = window(ctx, today)?;
    let mut skip: Vec<&String> = complete.iter().collect();
    skip.sort();
    ctx.fact_private("skip", json!(skip));
    let mut client = Client::from_env().context("OMSGuru")?;
    client.workers = usize::try_from(num("OMSGURU_WORKERS", 6)).unwrap_or(6).max(1);
    client.login().context("OMSGuru login")?;
    let channels = csv_list("FLIPKART_CHANNEL_IDS", "37863");
    println!(
        "Listing Flipkart orders {start} -> {end} (channels {})",
        channels.join(", ")
    );
    let whs = warehouse_ids(&client)?;
    let (o_rows, h_rows, mut errors) = fetch_window(&client, start, end, &channels, &whs, &complete)?;
    println!("{} Flipkart order lines fetched", o_rows.len());
    let o_table = orders_table(&o_rows);
    ctx.fact_private("/oms_orders/rows", json!(o_table.rows));
    let o = bundle::oms_lines(&o_table);
    let hist = bundle::oms_hist(&hist_table(&h_rows));

    // 3) Ekart tracking where the pickup is not confirmed yet
    let pairs = awbs_to_track(&o, &old_status, today, track_days);
    ctx.fact_private(
        "/track_pairs/rows",
        json!(pairs.iter().map(|(a, c)| json!([a, c])).collect::<Vec<_>>()),
    );
    let results = if pairs.is_empty() {
        Vec::new()
    } else {
        println!("Tracking {} AWBs (pickup not confirmed yet)", pairs.len());
        let jobs: Vec<Job> = pairs.iter().map(|(a, c)| Job::new(a, c.as_deref())).collect();
        tracking::track_all(&jobs, &ultron_core::wire::chrome()?, tracking::project_config())
    };
    let n_awbs = results.len();
    let (summ, ev, track_errors) = tracking::tracking(&results);
    let (summ_table, _) = tracking::tables(&results);
    ctx.fact_private("/track_summary/rows", summ_table["rows"].clone());
    errors.extend(track_errors);
    let build_now = clock(&bundle, "build_now");
    let (mut new, mut as_of) = if o.is_empty() {
        (Vec::new(), build_now)
    } else {
        build_report(&o, &hist, &summ, &ev, build_now)
    };

    // 4) merge; the deadline is Flipkart's SLA, not AJIO's 10:10 rule
    let sla = sla_deadlines(&o_table);
    for row in &mut new {
        row.dispatch_deadline = row.invoice_no.as_ref().and_then(|i| sla.get(i)).copied();
    }
    let (mut rows, stats) = merge_master(old, new);
    apply_tracking(&mut rows, &summ, &ev);
    let no_sla = rows.iter().filter(|r| r.dispatch_deadline.is_none()).count();
    if no_sla > 0 {
        eprintln!("WARNING {no_sla} orders without an SLA Date in OMSGuru");
    }
    if let Some(m) = ev.iter().filter_map(|e| e.ts).max() {
        as_of = as_of.max(m);
    }
    if let Some(t) = old_as_of {
        as_of = as_of.max(t);
    }
    apply_status(&mut rows, as_of);
    ctx.fact("as_of", json!(fmt_time(as_of)));
    ctx.fact(
        "stats",
        json!({"new": stats.new, "updated": stats.updated, "kept (not in input)": stats.kept,
               "pending rows replaced by invoice": stats.pending_replaced,
               "duplicates removed": stats.duplicates_removed}),
    );
    ctx.fact_private("/final/rows", json!(rows.iter().map(row_json).collect::<Vec<_>>()));
    let note = format!(
        "OMSGuru Flipkart {} to {} ({} lines read) + Ekart tracking ({n_awbs} open AWBs)",
        start.format("%d-%b"),
        (end - TimeDelta::days(1)).format("%d-%b"),
        o.len()
    );
    println!(
        "Master after merge: {} (new {}, updated {}, kept {})",
        rows.len(),
        stats.new,
        stats.updated,
        stats.kept
    );

    // 5) the sheet
    let mine = if ctx.rehearse {
        work.join(MASTER_NAME)
    } else {
        path.clone()
    };
    save_master(&rows, &mine, &note, as_of)?;
    match (master_file.as_mut(), &folder) {
        (Some(f), _) if !ctx.holding() => {
            ctx.outward();
            f.upload(&mine)?;
        }
        (None, Some(folder)) => {
            ctx.put_drive(folder, &mine, XLSX, &shown)?;
        }
        _ => {
            println!("Not uploaded: {} (Drive: {shown})", mine.display());
            ctx.hold(json!({"kind": "drive", "name": MASTER_NAME, "folder": shown}));
        }
    }
    std::fs::write(ctx.dir.join("errors.log"), errors.join("\n"))?;

    let s = summarize(&rows);
    let report = report_text(&rows, clock(&bundle, "report_now"), errors.len() as i64);
    ctx.fact("summary", serde_json::to_value(&s)?);
    ctx.fact("errors", json!(errors.len()));
    ctx.fact("telegram_report", json!(report));
    ctx.send(&report)?;
    let mut counts: Vec<(String, usize)> = Vec::new();
    for r in &rows {
        let k = r.tat_result.clone().unwrap_or_else(|| "None".into());
        match counts.iter_mut().find(|(x, _)| *x == k) {
            Some((_, n)) => *n += 1,
            None => counts.push((k, 1)),
        }
    }
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (k, n) in counts {
        println!("{k}  {n}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_workings::ajio_tat::bundle::Bundle;

    fn golden() -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/flipkart_tat.json"),
            )
            .expect("golden"),
        )
        .expect("json")
    }

    /// The facts a rehearsal compares are in the shapes the Python run's bundle records, and the rules on the
    /// Python run's reads give the master and text it recorded.
    #[test]
    fn facts_in_the_bundles_shapes() {
        let b = golden();
        let rows = bundle::rows(&Table::from_value(&b["final"]));
        assert_eq!(json!(rows.iter().map(row_json).collect::<Vec<_>>()), b["final"]["rows"]);
        let status_now = clock(&Some(b.clone()), "status_now");
        let mut old = bundle::rows(&Table::from_value(&b["old"]));
        apply_status(&mut old, status_now);
        let complete = complete_orders(&old);
        let mut skip: Vec<&String> = complete.iter().collect();
        skip.sort();
        assert_eq!(json!(skip), b["skip"]);
        let as_of = bundle::time(&b["as_of"]).expect("as_of");
        assert_eq!(json!(fmt_time(as_of)), b["as_of"]);
        let bun = Bundle {
            raw: b.as_object().cloned().expect("object"),
        };
        let mut r = ultron_sales::compare::Report::new("flipkart-tat");
        let out = ultron_sales::flipkart_tat::rerun(&bun, &mut r).expect("rerun");
        let errors = b["errors"].as_i64().expect("errors");
        assert_eq!(
            json!(report_text(&out.rows, clock(&Some(b.clone()), "report_now"), errors)),
            b["telegram_report"]
        );
        assert_eq!(
            serde_json::to_value(summarize(&out.rows)).expect("summary"),
            b["summary"]
        );
    }

    /// The master as written: Flipkart's title and rule on the Summary tab, every row read back.
    #[test]
    fn master_written_with_flipkarts_summary() {
        let b = golden();
        let rows = bundle::rows(&Table::from_value(&b["final"]));
        let dir = std::env::temp_dir().join(format!("ultron-fk-tat-{}", std::process::id()));
        let path = dir.join(MASTER_NAME);
        let as_of = bundle::time(&b["as_of"]).expect("as_of");
        save_master(&rows, &path, "note", as_of).expect("save");
        let summary = ultron_core::xlsx::read_rows(&path, Some("Summary")).expect("summary");
        assert_eq!(summary[0][0], ultron_core::xlsx::Cell::Text(TITLE.into()));
        assert_eq!(summary[1][0], ultron_core::xlsx::Cell::Text(RULE.into()));
        assert_eq!(read_master(&path).expect("read").0.len(), rows.len());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rule_as_python_words_it() {
        assert_eq!(
            RULE,
            "Rule: dispatch by Flipkart's SLA (OMSGuru SLA Date, usually 4 PM): processing by the end of that day, \
             Ekart pickup (first movement scan) by the SLA time."
        );
        assert!(book::AJIO_RULE.starts_with("Rule (10:10): order before 10 AM"));
        assert!(book::AJIO_RULE.ends_with("from 29 Jul 2026, 11:59 PM before."));
        assert_eq!(book::AJIO_RULE.len(), 201);
    }
}
