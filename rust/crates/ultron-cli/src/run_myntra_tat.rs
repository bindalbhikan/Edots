//! `ultron run myntra-tat` (workings/myntra_tat/pipeline.py, 6:30 PM): the Myntra accounts' pickups (the
//! Seller_Orders_Report's fmpu date) against the dispatch SLA, as one Telegram scorecard.
//!
//! Each account's orders report comes from the partner portal (through Chrome's TLS, `MyntraPortal::live`): the 9 AM
//! reports batch asked for it, so nothing is asked of Myntra here (`reports(.., ask = false)`); the renewed login is
//! saved back on the worker. The SLA is Myntra's own pack-by time from the Seller API (each account's PPMP orders,
//! token borrowed from OMSGuru's channel page) and OMSGuru's SLA Date (order list lines, matched on the AWB) where
//! the API has none. The rules are the shadow's (`ultron_myntra::tat`: the window, the score, the table); this file
//! reads the reports (`report_frame`, Python's) and sends. Python's run reads no courier site.
//!
//! A rehearsal takes the Python run's clock, keeps the renewed logins to itself, waits at most a minute for a report
//! (the Python run already waited) and compares with the Python run's bundle: the window (`first`, `last`), the
//! reports as read (`/rep/rows`), both SLAs (`sla`, `api_sla`), the notes, the orders counted (`total`), each order
//! scored (`/scored/rows`) and the Telegram text (`text`). Report rows, SLAs and scores name AWBs and orders: private.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use anyhow::{Result, bail};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta, Timelike};
use serde_json::{Value, json};
use ultron_core::config::{csv_list, env, num};
use ultron_core::telegram::esc;
use ultron_myntra::bundle::{Table, time_text};
use ultron_myntra::tat;
use ultron_portals::myntra_portal::{self as mp, PortalError};
use ultron_workings::listings::NA_WORDS;

use crate::run::{Ctx, csv_table, myntra_portal, omsguru, run_clock};

/// The columns of a report table as Python's `report_frame` selects them.
pub const COLUMNS: [&str; 10] = [
    "account",
    "awb",
    "courier",
    "status",
    "so",
    "po",
    "created",
    "packed",
    "pickup",
    "cancelled",
];

/// Python `_when`: a Myntra report date-time ("2026-10-28 16:37:23.000", "2026-10-28 16:37:23" or "2026-10-28"),
/// outer spaces out; empty or unreadable: none. Kept to the microsecond, as Polars' Datetime("us").
fn when(v: Option<&str>) -> Option<NaiveDateTime> {
    let s = v?.trim();
    let t = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S"))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })?;
    t.with_nanosecond(t.nanosecond() / 1000 * 1000)
}

/// Python `report_frame`: one row per order line of the account's Seller_Orders_Report files (newest file first; a
/// zipped report gives its CSV), every cell text with pandas' missing words read as missing, the files joined by
/// column name, an order line id kept once (its first row), then the columns the scorecard reads. As the bundle
/// records a table: `{"columns", "dtypes", "rows"}`, times as "YYYY-MM-DD HH:MM:SS.ffffff".
pub fn report_frame(files: &[(String, Vec<u8>)], account: &str) -> Result<Value> {
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<HashMap<String, Option<String>>> = Vec::new();
    for (_, data) in files {
        let csv = mp::report_csv(data)?;
        let t = csv_table(&csv);
        let cols: Vec<String> = t["columns"]
            .as_array()
            .map(|c| c.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
            .unwrap_or_default();
        for c in &cols {
            if !columns.contains(c) {
                columns.push(c.clone());
            }
        }
        for r in t["rows"].as_array().map(Vec::as_slice).unwrap_or_default() {
            let cells = r.as_array().map(Vec::as_slice).unwrap_or_default();
            rows.push(
                cols.iter()
                    .zip(cells)
                    .map(|(c, v)| {
                        let v = v.as_str().filter(|s| !NA_WORDS.contains(s)).map(String::from);
                        (c.clone(), v)
                    })
                    .collect(),
            );
        }
    }
    let dtypes: Vec<&str> = COLUMNS
        .iter()
        .map(|c| {
            if ["created", "packed", "pickup", "cancelled"].contains(c) {
                "Datetime(time_unit='us', time_zone=None)"
            } else {
                "String"
            }
        })
        .collect();
    if files.is_empty() {
        return Ok(json!({"columns": [], "dtypes": [], "rows": []}));
    }
    for need in [
        "order line id",
        "order tracking number",
        "courier code",
        "order status",
        "seller order id",
        "po_type",
        "created on",
        "packed on",
        "fmpu date",
        "cancelled on",
    ] {
        if !columns.iter().any(|c| c == need) {
            bail!("unable to find column \"{need}\"; valid columns: {columns:?}");
        }
    }
    let mut seen: HashSet<Option<String>> = HashSet::new();
    let mut out = Vec::new();
    for r in rows {
        let cell = |c: &str| r.get(c).cloned().flatten();
        if !seen.insert(cell("order line id")) {
            continue;
        }
        let up = |c: &str, fill: &str| cell(c).unwrap_or_else(|| fill.into()).trim().to_uppercase();
        let t = |c: &str| when(cell(c).as_deref()).map_or(Value::Null, |t| json!(time_text(&t)));
        out.push(json!([
            account,
            up("order tracking number", ""),
            up("courier code", "?"),
            cell("order status").unwrap_or_default(),
            cell("seller order id").unwrap_or_default().trim(),
            up("po_type", ""),
            t("created on"),
            t("packed on"),
            t("fmpu date"),
            t("cancelled on"),
        ]));
    }
    Ok(json!({"columns": COLUMNS, "dtypes": dtypes, "rows": out}))
}

/// Reads the Seller API: the order lines of an account's seller order ids.
pub type LinesOf<'a> = dyn Fn(&str, &[String]) -> Result<Vec<Value>> + 'a;

/// Python `myntra_sla`: {seller order id: Myntra's pack-by time} of each account's PPMP orders of first..last, the
/// first answer kept, in the order Python records it. An account whose API fails keeps OMSGuru's SLA (named in
/// `notes`). `lines_of(account, seller order ids)` reads the Seller API.
pub fn myntra_sla(
    rep: &Table,
    first: NaiveDate,
    last: NaiveDate,
    lines_of: &LinesOf<'_>,
    notes: &mut Vec<String>,
) -> Vec<(String, NaiveDateTime)> {
    let mut out: Vec<(String, NaiveDateTime)> = Vec::new();
    let text = |r: &[Value], c: &str| rep.cell(r, c).as_str().unwrap_or_default().to_string();
    let window: Vec<&Vec<Value>> = rep
        .rows
        .iter()
        .filter(|r| {
            ultron_myntra::bundle::time(rep.cell(r, "created")).is_some_and(|c| first <= c.date() && c.date() <= last)
                && rep.cell(r, "cancelled").is_null()
                && text(r, "po") == "PPMP"
                && !text(r, "so").is_empty()
        })
        .collect();
    let accounts: BTreeSet<String> = window.iter().map(|r| text(r, "account")).collect();
    for account in accounts {
        let sos: Vec<String> = window
            .iter()
            .filter(|r| text(r, "account") == account)
            .map(|r| text(r, "so"))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let got = match lines_of(&account, &sos) {
            Ok(g) => g,
            Err(e) => {
                let e = format!("{e:#}");
                eprintln!("WARNING Myntra TAT: {account} Seller API failed, OMSGuru's SLA used: {e}");
                notes.push(format!(
                    "{account}: Seller API failed, OMSGuru's SLA used ({})",
                    e.chars().take(60).collect::<String>()
                ));
                continue;
            }
        };
        let so_of = |x: &Value| ultron_myntra::bundle::text(&x["sellerOrderId"]).unwrap_or_default();
        for x in &got {
            let Some(due) = x["packByTime"].as_str().and_then(|t| {
                NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S")
                    .ok()
                    .or_else(|| ultron_myntra::bundle::time(&x["packByTime"]))
            }) else {
                continue;
            };
            let so = so_of(x);
            if !out.iter().any(|(s, _)| *s == so) {
                out.push((so, due));
            }
        }
        let read: HashSet<String> = got.iter().map(so_of).collect();
        let missing = sos.len().saturating_sub(read.len());
        if missing > 0 {
            notes.push(format!(
                "{account}: {missing} of {} PPMP orders not read from the Seller API (OMSGuru's SLA used)",
                sos.len()
            ));
        }
    }
    out
}

/// What the run made of what it read (Python `_run` after the reads): the orders counted, each order scored and the
/// text with the notes.
pub struct Made {
    pub total: usize,
    pub scored: Vec<tat::Scored>,
    pub text: String,
}

pub fn make(
    rep: &Table,
    sla: &[(String, NaiveDateTime)],
    api_sla: &[(String, NaiveDateTime)],
    first: NaiveDate,
    last: NaiveDate,
    now: NaiveDateTime,
    notes: &[String],
) -> Made {
    let orders = tat::lines(rep);
    let sla: HashMap<String, NaiveDateTime> = sla.iter().cloned().collect();
    let api: HashMap<String, NaiveDateTime> = api_sla.iter().cloned().collect();
    let total = tat::total(&orders, first, last);
    let scored = tat::score(&orders, &sla, first, last, now, &api);
    let mut text = tat::message(&scored, first, last, scored.len(), total);
    if !notes.is_empty() {
        let n: Vec<String> = notes.iter().map(|n| esc(n)).collect();
        text.push_str(&format!("\n\n⚠️ {}", n.join("\n⚠️ ")));
    }
    Made { total, scored, text }
}

/// One account's reports (Python: the portal, made once more after 20 s when it fails other than logged out; the
/// reports the 9 AM batch asked for; the renewed login kept).
fn read_account(
    ctx: &Ctx,
    account: &str,
    days: &[NaiveDate],
    wait_minutes: f64,
) -> std::result::Result<(Vec<mp::Report>, BTreeSet<NaiveDate>), PortalError> {
    let portal = match myntra_portal(account) {
        Ok(p) => p,
        Err(e @ PortalError::SessionExpired(_)) => return Err(e),
        Err(e) => {
            // the portal answers 500 now and then: once more
            eprintln!("WARNING Myntra {account} portal check failed ({e}): trying again");
            std::thread::sleep(Duration::from_secs(20));
            myntra_portal(account)?
        }
    };
    let got = portal.reports(days, None, wait_minutes, 30.0, false)?;
    ctx.keep_myntra_session(&portal, account);
    Ok(got)
}

/// OMSGuru's SLA by AWB, as Python's dict makes it: the last line's SLA for an AWB, in the place of its first line.
fn sla_by_awb(lines: &[ultron_portals::omsguru::lines::Line]) -> Vec<(String, NaiveDateTime)> {
    let mut out: Vec<(String, NaiveDateTime)> = Vec::new();
    for l in lines {
        let Some(t) = l.sla.filter(|_| !l.awb.is_empty()) else {
            continue;
        };
        match out.iter_mut().find(|(a, _)| *a == l.awb) {
            Some(slot) => slot.1 = t,
            None => out.push((l.awb.clone(), t)),
        }
    }
    out
}

fn pairs(v: &[(String, NaiveDateTime)]) -> Value {
    Value::Array(v.iter().map(|(k, t)| json!([k, time_text(t)])).collect())
}

/// workings/myntra_tat/pipeline.py `_run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let now = run_clock(ctx);
    let last = now.date() - TimeDelta::days(2); // every SLA passed
    let first = last - TimeDelta::days(num("MYNTRA_TAT_DAYS", 7) - 1);
    let days: Vec<NaiveDate> = first.iter_days().take_while(|d| *d <= last).collect();
    let accounts = {
        let picked = csv_list("MYNTRA_TAT_ACCOUNTS", "");
        if picked.is_empty() {
            mp::SELLERS.iter().map(|(a, _)| (*a).to_string()).collect()
        } else {
            picked
        }
    };
    // a rehearsal waits at most a minute for a report: the Python run already waited for the batch's
    let wait = if ctx.rehearse {
        1.0
    } else {
        num("MYNTRA_TAT_WAIT_MINUTES", 15) as f64
    };
    let (mut frames, mut notes): (Vec<Vec<Value>>, Vec<String>) = (Vec::new(), Vec::new());
    for account in &accounts {
        let read = read_account(ctx, account, &days, wait)
            .map_err(anyhow::Error::from)
            .and_then(|(files, covered)| Ok((report_frame(&files, account)?, covered)));
        match read {
            Ok((frame, covered)) => {
                frames.push(frame["rows"].as_array().cloned().unwrap_or_default());
                let short = days.iter().filter(|d| !covered.contains(d)).count();
                if short > 0 {
                    notes.push(format!("{account}: report does not cover {short} of the days"));
                }
            }
            Err(e) => {
                let e = format!("{e:#}");
                eprintln!("WARNING Myntra {account} report not read: {e}");
                notes.push(format!(
                    "{account}: report not read ({})",
                    e.chars().take(80).collect::<String>()
                ));
            }
        }
    }
    let rows: Vec<Value> = frames.into_iter().flatten().collect();
    if rows.is_empty() {
        bail!("No Myntra order report could be read: {}", notes.join("; "));
    }
    let rep_value = json!({"columns": COLUMNS, "rows": rows});
    let rep = Table::from_value(&rep_value);

    let client = omsguru()?;
    let order_days: Vec<NaiveDate> = (0..days.len() + 2)
        .map(|i| first - TimeDelta::days(1) + TimeDelta::days(i as i64))
        .collect();
    let (lines, _) = client.order_lines(&order_days, 80)?;
    let sla = sla_by_awb(&lines);

    let extra = env("MYNTRA_OMSGURU_CHANNELS", "");
    let wire: std::sync::Arc<dyn ultron_core::wire::Wire> = std::sync::Arc::new(ultron_core::wire::Live::new()?);
    let store = {
        let s = env("MYNTRA_API_STORE", "");
        if s.is_empty() {
            ultron_portals::myntra_api::DEFAULT_STORE.to_string()
        } else {
            s
        }
    };
    let domain = env("MYNTRA_API_DOMAIN", ultron_portals::myntra_api::DEFAULT_DOMAIN);
    let lines_of = |account: &str, sos: &[String]| -> Result<Vec<Value>> {
        let token = ultron_portals::myntra_api::borrowed_token(account, &extra, now, |url| {
            client.get(url, &[], false).map(|p| p.text()).map_err(|e| e.to_string())
        })?;
        let api = ultron_portals::myntra_api::MyntraApi::new(wire.clone(), &token, &store, &domain)?;
        Ok(api.lines_of(sos, 6, true)?)
    };
    let api_sla = myntra_sla(&rep, first, last, &lines_of, &mut notes);

    let made = make(&rep, &sla, &api_sla, first, last, now, &notes);
    ctx.fact("first", json!(first.format("%Y-%m-%d").to_string()));
    ctx.fact("last", json!(last.format("%Y-%m-%d").to_string()));
    ctx.fact_private("/rep/rows", rep_value["rows"].clone());
    ctx.fact_private("sla", pairs(&sla));
    ctx.fact_private("api_sla", pairs(&api_sla));
    ctx.fact("notes", json!(notes));
    ctx.fact("total", json!(made.total));
    ctx.fact_private(
        "/scored/rows",
        Value::Array(
            made.scored
                .iter()
                .map(|s| json!([s.account, s.awb, time_text(&s.sla), s.on_time, s.late, s.ours]))
                .collect(),
        ),
    );
    ctx.fact("text", json!(made.text));
    println!(
        "Myntra TAT: {} orders scored of {}, {} late",
        made.scored.len(),
        made.total,
        made.scored.iter().filter(|s| s.late).count()
    );
    if ctx.no_telegram {
        println!("{}", made.text);
    } else {
        ctx.send(&made.text)?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(n: u8) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/golden/myntra")
            .join(format!("tat_{n}.json"));
        serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
    }

    const HEAD: &str = "order line id,order tracking number,courier code,order status,seller order id,po_type,\
                        created on,packed on,fmpu date,cancelled on";

    /// The made-up report files of rust/tools/golden_myntra.py `tat`.
    fn files(account: &str) -> Vec<(String, Vec<u8>)> {
        let main = [
            "1,awb1,ek,C,SO1,ppmp,2026-12-06 10:00:00.000,2026-12-07 09:00:00.000,2026-12-07 15:00:00.000,",
            "2,AWB2,EK,C,SO2,PPMP,2026-12-07 11:00:00.000,2026-12-08 18:00:00.000,2026-12-09 10:00:00.000,",
            "3,AWB3,EK,C,SO3,SJIT,2026-12-08 12:00:00,,,",
            "4,AWB4,DELHIVERY,C,SO4,PPMP,2026-12-09,2026-12-10 08:00:00.000,2026-12-10 20:00:00.000,",
            "5,AWB5,,C,SO5,PPMP,2026-12-12 23:59:59.000,,,",
            "6,AWB6,EK,F,SO6,PPMP,2026-12-10 10:00:00.000,,,2026-12-10 12:00:00.000",
            "7,,EK,C,SO7,PPMP,2026-12-10 10:00:00.000,,,",
            "8,AWB8,EK,C,SO8,PPMP,2026-12-05 10:00:00.000,,2026-12-06 10:00:00.000,",
            "9,AWB2,EK,C,SO9,PPMP,2026-12-07 11:00:00.000,,,",
            "10,AWB10,XPRESSBEES,C,SO10,PPMP,2026-12-11 10:00:00.000,2026-12-11 12:00:00.000,2026-12-12 09:00:00.000,",
            "11,AWB11,XPRESSBEES,C,SO11,PPMP,2026-12-11 10:00:00.000,,2026-12-11 09:00:00.000,",
            "12,AWB12,EK,C,SO12,PPMP,bad date,,,",
            "13,AWB13,EK,C,SO13,PPMP,2026-12-12 10:00:00.000,,,",
        ];
        let csv = |rows: &[String]| format!("{HEAD}\n{}\n", rows.join("\n")).into_bytes();
        let own = |r: &[&str]| r.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        if account == "MAIN" {
            return vec![
                ("old.csv".into(), csv(&own(&main[..3]))),
                ("new.csv".into(), csv(&own(&main))),
            ];
        }
        let mut dbcc: Vec<String> = (0..8)
            .map(|i| {
                format!(
                    "{},D{i},XB,C,DS{i},PPMP,2026-12-08 10:00:00.000,2026-12-08 11:00:00.000,2026-12-0{} 09:00:00.000,",
                    20 + i,
                    if i == 0 { 8 } else { 9 }
                )
            })
            .collect();
        dbcc.push("40,D40,MYE,C,DS40,PPMP,2026-12-10 10:00:00.000,,2026-12-10 11:00:00.000,".into());
        dbcc.push("41,D41,MYE,C,DS41,PPMP,2026-12-10 10:00:00.000,,2026-12-11 11:00:00.000,".into());
        vec![("dbcc.csv".into(), csv(&dbcc))]
    }

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").expect("time")
    }

    /// The golden runs' report files read as Python read them, then the whole scorecard: Python's report table,
    /// API SLAs, notes, count, scores and text.
    #[test]
    fn the_golden_runs_read_and_score_as_python() {
        for (n, accounts) in [(1u8, vec!["MAIN", "DBCC", "FMCC"]), (2, vec!["MAIN"])] {
            let b = golden(n);
            let first = NaiveDate::parse_from_str(b["first"].as_str().expect("first"), "%Y-%m-%d").expect("d");
            let last = NaiveDate::parse_from_str(b["last"].as_str().expect("last"), "%Y-%m-%d").expect("d");
            let now = ultron_myntra::bundle::time(&b["now"]).expect("now");
            let (mut rows, mut notes) = (Vec::new(), Vec::new());
            for account in &accounts {
                if *account == "FMCC" {
                    let e = format!("session <expired> {}", "z".repeat(100));
                    notes.push(format!(
                        "{account}: report not read ({})",
                        e.chars().take(80).collect::<String>()
                    ));
                    continue;
                }
                let frame = report_frame(&files(account), account).expect("frame");
                assert_eq!(frame["columns"], b["rep"]["columns"]);
                assert_eq!(frame["dtypes"], b["rep"]["dtypes"]);
                rows.extend(frame["rows"].as_array().cloned().expect("rows"));
                if *account == "DBCC" {
                    notes.push(format!("{account}: report does not cover 1 of the days"));
                }
            }
            assert_eq!(Value::Array(rows.clone()), b["rep"]["rows"], "tat_{n} report rows");
            let rep = Table::from_value(&json!({"columns": COLUMNS, "rows": rows}));
            let mut sla: Vec<(String, NaiveDateTime)> = (1..14)
                .map(|i| (format!("AWB{i}"), t(&format!("2026-12-{:02} 12:00:00", 6 + i % 7))))
                .collect();
            sla.extend((0..8).map(|i| (format!("D{i}"), t("2026-12-08 23:00:00"))));
            sla.push(("D40".into(), t("2026-12-10 23:00:00")));
            sla.iter_mut()
                .filter(|(a, _)| a == "AWB13")
                .for_each(|s| s.1 = t("2026-12-14 12:00:00"));
            assert_eq!(pairs(&sla), b["sla"], "tat_{n} sla");
            let api = |account: &str, sos: &[String]| -> Result<Vec<Value>> {
                if account == "DBCC" {
                    bail!("seller api 503");
                }
                let known = [("SO2", "2026-12-09T12:00:00"), ("SO10", "2026-12-11T23:00:00")];
                Ok(sos
                    .iter()
                    .filter(|s| *s != "SO13")
                    .map(|s| {
                        let due = known.iter().find(|(k, _)| k == s).map(|(_, v)| *v);
                        json!({"sellerOrderId": s, "packByTime": due})
                    })
                    .collect())
            };
            let api_sla = myntra_sla(&rep, first, last, &api, &mut notes);
            assert_eq!(pairs(&api_sla), b["api_sla"], "tat_{n} api sla");
            assert_eq!(json!(notes), b["notes"], "tat_{n} notes");
            let made = make(&rep, &sla, &api_sla, first, last, now, &notes);
            assert_eq!(json!(made.total), b["total"]);
            let scored: Vec<Value> = made
                .scored
                .iter()
                .map(|s| json!([s.account, s.awb, time_text(&s.sla), s.on_time, s.late, s.ours]))
                .collect();
            assert_eq!(Value::Array(scored), b["scored"]["rows"], "tat_{n} scores");
            assert_eq!(made.text, b["text"].as_str().expect("text"), "tat_{n} text");
        }
    }

    #[test]
    fn report_times_as_polars_reads_them() {
        assert_eq!(
            when(Some(" 2026-10-28 16:37:23.123456789 ")),
            Some(t("2026-10-28 16:37:23") + TimeDelta::microseconds(123_456))
        );
        assert_eq!(when(Some("2026-10-28")), Some(t("2026-10-28 00:00:00")));
        assert_eq!(when(Some("28-10-2026")), None);
        assert_eq!(when(None), None);
    }

    #[test]
    fn a_report_without_its_columns_is_named() {
        let e = report_frame(&[("x.csv".into(), b"a,b\n1,2\n".to_vec())], "MAIN").expect_err("columns");
        assert!(e.to_string().starts_with("unable to find column \"order line id\""));
        assert_eq!(report_frame(&[], "MAIN").expect("empty")["rows"], json!([]));
    }

    #[test]
    fn omsguru_sla_keeps_the_last_line_in_the_first_place() {
        let line = |awb: &str, sla: Option<&str>| ultron_portals::omsguru::lines::Line {
            day: NaiveDate::from_ymd_opt(2026, 12, 1).expect("d"),
            ordered: t("2026-12-01 10:00:00"),
            channel: String::new(),
            order: String::new(),
            qty: 1,
            status: String::new(),
            awb: awb.into(),
            skus: vec![],
            value: 0.0,
            sla: sla.map(t),
            packed: None,
        };
        let got = sla_by_awb(&[
            line("A", Some("2026-12-02 10:00:00")),
            line("", Some("2026-12-02 10:00:00")),
            line("B", None),
            line("C", Some("2026-12-03 10:00:00")),
            line("A", Some("2026-12-04 10:00:00")),
        ]);
        assert_eq!(
            got,
            vec![
                ("A".into(), t("2026-12-04 10:00:00")),
                ("C".into(), t("2026-12-03 10:00:00"))
            ]
        );
    }
}
