//! `ultron run ajio-ads` (workings/ajio_ads/pipeline.py, the 3rd at 9 AM and the 5th with --if-missing): the SRM
//! statement of accounts from STATEMENT_FROM to yesterday, engine.py's report (G4 per month against the TOT marketing
//! charge), the workbook put on Drive AJIO/Ajio Ads Gap Working/output/AJIO_Simple_Monthly_G4_Charges.xlsx (replaced
//! in place), the Telegram table and the workbook, and the dashboard's month lines.
//!
//! The rules are the shadow's (`ultron_workings::ajio_ads`); this file reads, writes and sends. The workbook is read
//! back as openpyxl reads it, and the text and the dashboard come from what was read back, as in Python.
//!
//! A rehearsal compares with the Python run's bundle: the statement as the engine read it (`ledger`), the window
//! (`period`), the saved sheet (`table`), the Telegram text (`text`) and the dashboard lines (`months`). It takes the
//! Python run's window, so a run that crosses midnight reads the same days.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::env;
use ultron_core::drive::{Drive, DriveFolder, XLSX};
use ultron_portals::srm::{Srm, payment_rows};
use ultron_workings::ajio_ads;
use ultron_workings::shadow_kit::parse_date;

use crate::run::{Ctx, python_bundle};

pub const REPORT_NAME: &str = "AJIO_Simple_Monthly_G4_Charges.xlsx";
const SHOWN: &str = "AJIO / Ajio Ads Gap Working / output";

/// `done_this_month`: the report on Drive was saved this month on or after the 3rd.
fn done_this_month(out: Option<&DriveFolder<'_>>, today: NaiveDate) -> Result<bool> {
    let Some(out) = out else { return Ok(false) };
    let Some(f) = out.children()?.remove(REPORT_NAME) else {
        return Ok(false);
    };
    let when = f["modifiedTime"].as_str().context("modifiedTime")?;
    let saved = DateTime::parse_from_rfc3339(when)
        .with_context(|| format!("modifiedTime {when}"))?
        .with_timezone(&Local)
        .date_naive();
    Ok(saved.year() == today.year() && saved.month() == today.month() && saved.day() >= 3)
}

/// `fetch_statement`: the SRM ledger lines in the PAYMENT layout.
fn fetch_statement(start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>> {
    let (user, password) = (env("SRM_USERNAME", ""), env("SRM_PASSWORD", ""));
    if user.is_empty() || password.is_empty() {
        bail!("SRM_USERNAME / SRM_PASSWORD not set");
    }
    let mut srm = Srm::live(&user, &password)?;
    srm.login()?;
    // the statement of a year can take minutes; a read that timed out is asked once more (it changes nothing)
    let items = match srm.statement(start, end) {
        Err(e) if format!("{e:#}").to_ascii_lowercase().contains("timed out") => {
            eprintln!("WARNING SRM statement timed out; asking once more");
            srm.statement(start, end)?
        }
        other => other?,
    };
    let rows = payment_rows(&items);
    if rows.is_empty() {
        bail!("SRM statement {start}..{end} has no lines");
    }
    Ok(rows)
}

/// workings/ajio_ads/pipeline.py `_run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let folder_id = env("AJIO_ADS_FOLDER_ID", "");
    if folder_id.is_empty() {
        bail!("AJIO_ADS_FOLDER_ID (Drive folder AJIO/Ajio Ads Gap Working) not set");
    }
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let theirs = bundle.as_ref().map(|b| &b["period"]).filter(|p| p.is_object());
    let day = |k: &str| theirs.and_then(|p| p[k].as_str()).and_then(parse_date);
    // a rehearsal reads the Python run's window
    let today = day("end").map_or_else(|| Local::now().date_naive(), |e| e + TimeDelta::days(1));

    let drive = Drive::connect().context("Drive")?;
    let root = DriveFolder::new(&drive, &folder_id);
    // a rehearsal makes no folder on Drive
    let out = root.subfolder("output", !ctx.no_upload && !ctx.rehearse)?;
    // a rehearsal after a Python run that built the report builds it too (its own upload is already on Drive)
    if ctx.if_missing && theirs.is_none() && done_this_month(out.as_ref(), today)? {
        println!("Report already saved this month: nothing to do");
        return Ok(0);
    }
    let start = match day("start") {
        Some(d) => d,
        None => NaiveDate::parse_from_str(&env("STATEMENT_FROM", "2026-01-01"), "%Y-%m-%d")
            .context("STATEMENT_FROM YYYY-MM-DD")?,
    };
    let end = today - TimeDelta::days(1);
    let rows = fetch_statement(start, end)?;
    let n = i64::try_from(rows.len())?;
    let ledger = ajio_ads::ledger_of(&rows);
    ctx.fact("ledger", Value::Array(ledger.clone()));
    ctx.fact(
        "period",
        json!({"start": start.format("%Y-%m-%d").to_string(), "end": end.format("%Y-%m-%d").to_string(), "lines": n}),
    );

    // engine.py build_report
    let entries = ajio_ads::entries(&ledger)?;
    let made = ajio_ads::table(&entries)?;
    let work: PathBuf = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;
    let report = work.join(REPORT_NAME);
    ajio_ads::write_report(&report, &made)?;
    let table = ajio_ads::read_back(&report)?;
    // the engine's own check: the charges shown add up to the charges of the months shown
    let sum = |t: &[Value]| -> f64 {
        t.iter()
            .filter(|r| r[0].as_str().is_some_and(|s| s.len() > 10 && parse_date(s).is_some()))
            .filter_map(|r| r[4].as_f64())
            .sum()
    };
    if (sum(&table) - sum(&made)).abs() >= 0.01 {
        bail!("AssertionError: the saved report's charges do not add up");
    }
    let unshown = ajio_ads::unshown(&entries)?;
    if !unshown.is_empty() {
        println!(
            "WARNING: marketing charges for months without G4 rows are not shown: [{}]",
            unshown.iter().map(|m| format!("'{m}'")).collect::<Vec<_>>().join(", ")
        );
    }
    println!("Saved: {}", report.display());
    if !ctx.rehearse {
        let out_dir = std::env::var("ULTRON_OUTPUT")
            .map_or_else(|_| PathBuf::from("output"), PathBuf::from)
            .join("ajio_ads");
        std::fs::create_dir_all(&out_dir)?;
        std::fs::copy(&report, out_dir.join(REPORT_NAME))?;
    }
    if !ctx.no_upload {
        match &out {
            Some(o) => {
                ctx.put_drive(o, &report, XLSX, SHOWN)?;
            }
            None if ctx.rehearse => println!("Not uploaded: {} (Drive: {SHOWN})", report.display()),
            None => bail!("Drive folder {SHOWN} not found"),
        }
    }

    let text = ajio_ads::summary(&table, start, end, n);
    let months = ajio_ads::months(&table);
    ctx.fact("table", Value::Array(table));
    ctx.fact("text", json!(text));
    ctx.fact("months", Value::Array(months.clone()));
    if ctx.no_telegram {
        println!("{text}");
    } else {
        ctx.send(&text)?;
        ctx.send_file(&report, &format!("<b>{REPORT_NAME}</b>"))?;
    }
    ctx.publish(
        "ajio_ads",
        &json!({"from": start.format("%Y-%m-%d").to_string(), "to": end.format("%Y-%m-%d").to_string(),
                "lines": n, "months": months}),
    );
    Ok(0)
}
