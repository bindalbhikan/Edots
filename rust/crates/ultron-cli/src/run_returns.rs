//! `ultron run returns --request` (workings/return_analysis/pipeline.py `run_request`, 7 AM on the 10th and the
//! 15th): the slow reports of the report month are asked for, so that day's report run finds them ready: each Myntra
//! account's first returns report and orders report on the partner portal (its saved login from the worker, through
//! Chrome's TLS; the renewed cookies saved back), Flipkart's Sales Report and Returns in the report centre. Telegram
//! hears only about trouble: the Myntra sessions that ended and the requests that failed. The windows, the lines and
//! the messages are the shadow's (`ultron_workings::returns`).
//!
//! A rehearsal runs after the Python run has asked for the reports: it reads each account's report jobs and
//! Flipkart's requests and names the ones for the same dates (asking again would make new jobs with `--fresh`), and
//! compares the windows, the lines, the problems, the session alerts and the messages with the Python run's bundle.
//!
//! Not in Rust (exit 2, Python runs it): the report itself (no `--request`, `--saved-reports` / `--drive-input`,
//! `--backfill-year`, `--no-upload`): it builds every portal's lines with Business Reporting's builders
//! (business.build_myntra / build_flipkart / build_ajio, raw portal files into canonical order lines), which have no
//! Rust port; and `--no-telegram` (Python still asks the portals with it).

use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use serde_json::{Value, json};
use ultron_core::wire::{Live, Wire};
use ultron_portals::flipkart::FlipkartClient;
use ultron_portals::myntra_portal::{self as mp, MyntraPortal, PortalError};
use ultron_portals::services::{Worker, myntra_session_read, myntra_session_save};
use ultron_workings::returns::{REQUEST_ACCOUNTS, Span, report_month, request_messages, windows};
use ultron_workings::shadow_kit::parse_date;

use crate::run::{Ctx, python_bundle};

fn day(d: NaiveDate) -> Value {
    json!(d.format("%Y-%m-%d").to_string())
}

fn span(s: Span) -> Value {
    json!([day(s.0), day(s.1)])
}

/// Python's `str()` of a job's field: none is "None".
fn py(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// `_short_error`: the message (150 characters), or its kind when it has none.
fn short_error(e: &str) -> String {
    if e.trim().is_empty() {
        "RuntimeError: ".into()
    } else {
        e.chars().take(150).collect()
    }
}

/// Why one account's request failed: its session ended (an alert) or anything else (a problem).
enum Failed {
    Expired(String),
    Other(String),
}

impl From<anyhow::Error> for Failed {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast_ref::<PortalError>() {
            Some(PortalError::SessionExpired(m)) => Failed::Expired(m.clone()),
            _ => Failed::Other(e.to_string()),
        }
    }
}

impl From<PortalError> for Failed {
    fn from(e: PortalError) -> Self {
        match e {
            PortalError::SessionExpired(m) => Failed::Expired(m),
            other => Failed::Other(other.to_string()),
        }
    }
}

/// `request_myntra`: the first returns report and the orders report of one account (returns first: the SJIT run
/// asks MAIN for an orders report at the same minute). One line per report.
fn request_myntra(ctx: &Ctx, account: &str, sale: Span, parts: &[Span], fresh: bool) -> Result<Vec<String>, Failed> {
    let plain: Arc<dyn Wire> = Arc::new(Live::new()?);
    let worker = Worker::from_env();
    let text = myntra_session_read(&plain, &worker, account);
    if text.trim().is_empty() {
        return Err(Failed::Expired(format!(
            "no {account} session saved (python scripts/myntra/myntra_session.py {account})"
        )));
    }
    let tz = mp::ist();
    let session = mp::parse_session(&text, tz)?;
    let portal = MyntraPortal::live(&session)?;
    portal.check()?;
    let mut done = Vec::new();
    for (report, (start, end)) in [(mp::RETURNS_REPORT_ID, parts[0]), (mp::REPORT_ID, sale)] {
        let job = if ctx.holding() {
            match mp::exact_job(&portal.jobs(100, 0)?, report, start, end, tz) {
                Some(j) => j,
                None => {
                    ctx.hold(json!({"kind": "myntra report", "account": account, "report": report}));
                    json!({"id": null, "status": "not asked (rehearsal)"})
                }
            }
        } else {
            ctx.outward();
            portal.ensure(report, start, end, fresh)?
        };
        done.push(format!(
            "{account} report {report} {start}..{end}: job {} {}",
            py(job.get("id")),
            py(job.get("status"))
        ));
    }
    if !ctx.holding() {
        myntra_session_save(&plain, &worker, &portal.cookies(), account, Local::now().naive_local());
    }
    Ok(done)
}

/// `request_flipkart`: the Sales Report for the sale window and Returns for the returns window.
fn request_flipkart(ctx: &Ctx, sale: Span, ret: Span, fresh: bool) -> Result<Vec<String>> {
    let fk = FlipkartClient::live()?;
    let mut out = Vec::new();
    for (name, (a, b)) in [("Sales Report", sale), ("Returns", ret)] {
        let rid = if ctx.holding() {
            let want = json!([a.to_string(), b.to_string()]);
            let found = fk.report_requests(3, Some(name))?.into_iter().find(|q| {
                q.get("report_name").and_then(Value::as_str) == Some(name)
                    && q.get("filters")
                        .and_then(Value::as_array)
                        .and_then(|f| f.iter().find(|x| x.get("name").and_then(Value::as_str) == Some("date")))
                        .and_then(|f| f.get("value"))
                        == Some(&want)
                    && !matches!(q.get("status").and_then(Value::as_str), Some("FAILED" | "ERROR"))
            });
            match found {
                Some(q) => py(q.get("request_id")),
                None => {
                    ctx.hold(json!({"kind": "flipkart report", "name": name}));
                    "not asked (rehearsal)".into()
                }
            }
        } else {
            ctx.outward();
            fk.request_report(name, a, b, fresh, None)?
        };
        out.push(format!("Flipkart {name} {a}..{b}: {rid}"));
    }
    Ok(out)
}

/// workings/return_analysis/pipeline.py `run` (request mode only).
pub fn run(ctx: &Ctx) -> Result<u8> {
    if !ctx.opts.contains_key("request") {
        println!(
            "rust run returns: the report builds each portal's lines with Business Reporting's builders, which have no \
             Rust port: Python runs it"
        );
        return Ok(2);
    }
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let today = bundle
        .as_ref()
        .and_then(|b| b["today"].as_str().and_then(parse_date))
        .unwrap_or_else(|| Local::now().date_naive());
    let month_arg = ctx.opts.get("month").cloned().unwrap_or_default();
    let month = report_month(&month_arg, today)?;
    let (sale, ret, parts) = windows(month, today)?;
    let fresh = ctx.opts.contains_key("fresh");
    ctx.fact("today", day(today));
    ctx.fact("month_arg", json!(month_arg));
    ctx.fact("mode", json!("request"));
    ctx.fact("fresh", json!(fresh));
    ctx.fact(
        "windows",
        json!({"sale": span(sale), "returns": span(ret), "parts": parts.iter().map(|p| span(*p)).collect::<Vec<_>>()}),
    );
    println!(
        "Report month {}: sale {}..{}, returns {}..{} ({} returns job(s) per Myntra account)",
        month.format("%b %Y"),
        sale.0,
        sale.1,
        ret.0,
        ret.1,
        parts.len()
    );
    let (mut requested, mut problems, mut alerts) = (Vec::new(), Vec::new(), Vec::new());
    for account in REQUEST_ACCOUNTS {
        match request_myntra(ctx, account, sale, &parts, fresh) {
            Ok(lines) => {
                for l in lines {
                    println!("{l}");
                    requested.push(l);
                }
            }
            Err(Failed::Expired(m)) => alerts.push(format!("Myntra {account} session expired ({m})")),
            Err(Failed::Other(m)) => {
                eprintln!("WARNING Myntra {account} request failed: {m}");
                problems.push(format!("Myntra {account}: {}", short_error(&m)));
            }
        }
    }
    match request_flipkart(ctx, sale, ret, fresh) {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
                requested.push(l);
            }
        }
        Err(e) => {
            eprintln!("WARNING Flipkart request failed: {e:#}");
            problems.push(format!("Flipkart: {}", short_error(&e.to_string())));
        }
    }
    let msgs = request_messages(&problems, &alerts);
    ctx.fact("requested", json!(requested));
    ctx.fact("problems", json!(problems));
    ctx.fact("alerts", json!(alerts));
    ctx.fact("messages", json!(msgs));
    for m in &msgs {
        ctx.send(m).context("Telegram")?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_and_fields_as_python_words_them() {
        assert_eq!(short_error(""), "RuntimeError: ");
        assert_eq!(short_error(&"x".repeat(200)).len(), 150);
        assert_eq!(py(Some(&json!(123))), "123");
        assert_eq!(py(None), "None");
        assert_eq!(py(Some(&json!("COMPLETED"))), "COMPLETED");
    }

    #[test]
    fn report_mode_is_left_to_python() {
        let ctx = Ctx::for_test("returns", false);
        assert_eq!(run(&ctx).expect("run"), 2);
    }
}
