//! `ultron run myntra-spf` (workings/myntra_spf/pipeline.py, 10 AM daily): the Myntra SPF master. The hand inputs
//! from Drive SPF/MYNTRA/input, the courier POD sheet, each account's returns / delivery / order / SJIT returns
//! reports the 9 AM batch asked for, its SPF tickets (the recent and open claims read in full, the claims waiting on
//! us answered), its SJIT claims and its payouts with their line rows, the ERP's GRN and dispatch; the master built
//! (`ultron_workings::myntra_spf::engine`, a port of engine.py checked cell by cell on a whole Python build), the
//! OMSGuru statuses of the open returns, the claims due raised, the rejected claims disputed (a "not picked by
//! Myntra" rejection by the courier's tracking), the SJIT / FBM claims, the master built again, the SJIT master, the
//! files put back on Drive, the Telegram summary and the dashboard's numbers.
//!
//! What may be posted on the portal is decided once, as Python's `Posting`: nothing on a test run (--no-upload) or a
//! rehearsal, else the repo switches MYNTRA_SPF_TICKETS / _SJIT_TICKETS / _DISPUTE / _REPLY.
//!
//! A rehearsal runs after the Python run has raised its claims and replaced the master on Drive, so it builds on
//! exactly what the Python run read (its snapshot in output/shadow/myntra-spf/work: the master and data file as
//! downloaded, input/ as fetched, the SJIT reports, the previous SJIT master, the ticket files of the claims it
//! raised). It still reads the portal, Drive and the ERP itself (GET only) and compares what it fetched with the
//! snapshot (`fetched`: file names and rows). It compares the claims due (`due`), the disputes due (`disputes`), the
//! open returns looked up (`wanted`) and the SJIT reasons; it replays the Python run's OMSGuru statuses, claim and
//! dispute lines and TICKETS rows (raising again would find them raised) and compares the master's rows and SUMMARY
//! (`rows`, `summary`, `before`), every cell of the master, the data file and the SJIT master against the files the
//! Python run wrote (output/myntra_spf), the notes, the text and the dashboard's numbers. Nothing is posted,
//! uploaded, saved on the worker or sent.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, Local, NaiveDate, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::{env, flag, num};
use ultron_core::drive::{Drive, DriveFile, DriveFolder, FOLDER, XLSX, agent_folder};
use ultron_core::telegram::esc;
use ultron_core::wire::{Session, Wire};
use ultron_core::xlsx::{Cell, Options, Sheet, write_sheets};
use ultron_portals::myntra_portal::{self as mp, MyntraPortal, PortalError};
use ultron_portals::services::{self, Worker};
use ultron_workings::myntra_spf::engine::{self, Built, DATA_NAME, Detail, Engine, Key, MASTER_NAME, Opts};
use ultron_workings::myntra_spf::payments::{self, PayPortal};
use ultron_workings::myntra_spf::tickets::{self as tk, Portal, Row};
use ultron_workings::myntra_spf::{V, book, norm, or_text, sjit};
use ultron_workings::shadow_kit::commas;

use crate::run::{Ctx, python_bundle};

const ACCOUNTS: [&str; 4] = ["MAIN", "DBCC", "FMCC", "EXIM"];
const DELIVERY_REPORT_ID: i64 = 84;
const POD_FOLDER: &str = "RETURN PODS";
const POD_FILE: &str = "MYNTRA RETURN PICKUP POD.xlsx";
const SPF_CLAIMS: &str = "SPF CLAIMS";

/// What this run may post on the portal (pipeline `Posting`).
#[derive(Debug, Clone, Copy, Default)]
struct Posting {
    claims: bool,
    sjit: bool,
    disputes: bool,
    replies: bool,
}

impl Posting {
    fn decide(test_run: bool) -> Self {
        if test_run {
            return Self::default();
        }
        Self {
            claims: flag("MYNTRA_SPF_TICKETS", false),
            sjit: flag("MYNTRA_SPF_SJIT_TICKETS", false),
            disputes: flag("MYNTRA_SPF_DISPUTE", false),
            replies: flag("MYNTRA_SPF_REPLY", false),
        }
    }
}

fn cut(e: &anyhow::Error, n: usize) -> String {
    format!("{e:#}").chars().take(n).collect()
}

// ------------------------------------------------------------------------------------------------ the portal

/// The partner portal of one account, with every write marked outward (a failure after it is told, not handed to
/// Python).
struct Live<'a> {
    p: MyntraPortal,
    ctx: &'a Ctx,
}

fn any(e: PortalError) -> anyhow::Error {
    anyhow::Error::new(e)
}

impl Portal for Live<'_> {
    fn tickets(&self, model: &str, since: Option<chrono::NaiveDateTime>, page_size: usize) -> Result<Vec<Value>> {
        self.p.spf_tickets(model, page_size, 3, since).map_err(any)
    }
    fn claim(&self, id: &str) -> Result<Value> {
        self.p.spf_claim(id).map_err(any)
    }
    fn comments(&self, fw: &str) -> Result<Vec<Value>> {
        self.p.spf_comments(fw).map_err(any)
    }
    fn reply(&self, claim: &Value, text: &str) -> Result<()> {
        self.ctx.outward();
        self.p.spf_reply(claim, text).map_err(any)
    }
    fn dispute(&self, claim: &Value, text: &str) -> Result<()> {
        self.ctx.outward();
        self.p.spf_dispute(claim, text, "Others").map_err(any)
    }
    fn sjit_item(&self, core: &str) -> Result<Value> {
        self.p.spf_sjit_item(core).map_err(any)
    }
    fn bulk_claim(&self, ids: &[Value], cat: &str, desc: &str, model: &str, seller: Option<i64>) -> Result<i64> {
        self.ctx.outward();
        self.p.spf_bulk_claim(ids, cat, desc, model, seller).map_err(any)
    }
    fn unsure(&self, e: &anyhow::Error) -> bool {
        matches!(e.downcast_ref::<PortalError>(), Some(PortalError::PortalUnsure(_)))
    }
    fn pause(&self, secs: f64) {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    }
}

impl PayPortal for Live<'_> {
    fn payment_history(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>> {
        self.p.payment_history(start, end, "TOTAL", 100).map_err(any)
    }
    fn payment_advices(&self) -> Result<Vec<(String, Vec<Value>)>> {
        self.p.payment_advices().map_err(any)
    }
    fn payment_breakup(&self, advice: &Value) -> Result<Vec<Value>> {
        self.p.payment_breakup(advice, 500).map_err(any)
    }
}

fn plain() -> Result<Arc<dyn Wire>> {
    Ok(Arc::new(ultron_core::wire::Live::new()?))
}

/// core/clients `myntra`: the account's portal from its login saved on the worker, checked.
fn portal<'a>(ctx: &'a Ctx, account: &str) -> Result<Live<'a>> {
    let text = services::myntra_session_read(&plain()?, &Worker::from_env(), account);
    if text.trim().is_empty() {
        return Err(any(PortalError::SessionExpired(format!(
            "no {account} session saved (python scripts/myntra/myntra_session.py {account})"
        ))));
    }
    let session = mp::parse_session(&text, mp::ist()).map_err(any)?;
    let p = MyntraPortal::live(&session).map_err(any)?;
    p.check().map_err(any)?;
    Ok(Live { p, ctx })
}

/// core/clients `myntra_done`: the renewed cookies saved on the worker (not in a rehearsal).
fn save_session(ctx: &Ctx, live: &Live<'_>, account: &str) {
    if ctx.rehearse {
        return;
    }
    if let Ok(w) = plain() {
        services::myntra_session_save(
            &w,
            &Worker::from_env(),
            &live.p.cookies(),
            account,
            Local::now().naive_local(),
        );
    }
}

// ------------------------------------------------------------------------------------------------ fetching

/// pipeline `_windows`: report id -> date ranges of at most 30 days ending yesterday (the SJIT returns report's
/// cover its claim window).
fn windows(today: NaiveDate) -> Vec<(i64, Vec<(NaiveDate, NaiveDate)>)> {
    let split = |days: i64, end: NaiveDate| {
        let mut out = Vec::new();
        let mut stop = end;
        while (out.len() as i64) * 30 < days {
            let start = (stop - TimeDelta::days(29)).max(end - TimeDelta::days(days - 1));
            out.push((start, stop));
            stop = start - TimeDelta::days(1);
        }
        out.reverse();
        out
    };
    let yesterday = today - TimeDelta::days(1);
    let returns = split(num("MYNTRA_SPF_RETURN_DAYS", 30), yesterday);
    let lo = num("MYNTRA_SPF_SJIT_AFTER_DAYS", num("MYNTRA_SPF_DELAY_AFTER_DAYS", 63));
    let hi = num("MYNTRA_SPF_SJIT_REPORT_MAX_DAYS", num("MYNTRA_SPF_DELAY_MAX_DAYS", 120));
    vec![
        (mp::RETURNS_REPORT_ID, returns.clone()),
        (DELIVERY_REPORT_ID, returns),
        (mp::REPORT_ID, split(num("MYNTRA_SPF_ORDER_DAYS", 60), yesterday)),
        (
            mp::SJIT_RETURNS_REPORT_ID,
            split(hi - lo + 1, today - TimeDelta::days(lo)),
        ),
    ]
}

/// What one account's fetch left.
#[derive(Default)]
struct Fetched {
    notes: Vec<String>,
    ticketed: Option<HashSet<String>>,
    details: Vec<Detail>,
    sjit: Option<Vec<Value>>,
    replies: Vec<String>,
}

/// pipeline `fetch_account`.
#[allow(clippy::too_many_arguments)]
fn fetch_account(
    ctx: &Ctx,
    account: &str,
    today: NaiveDate,
    input: &Path,
    old_orders: &[(NaiveDate, NaiveDate)],
    cached: &BTreeMap<String, Detail>,
    pay_from: Option<NaiveDate>,
    post: Posting,
) -> Result<Fetched> {
    let mut f = Fetched::default();
    let live = portal(ctx, account)?;
    let dest = input.join(account);
    std::fs::create_dir_all(&dest)?;
    let sjit_dir = input.parent().context("work")?.join("sjit").join(account);
    let tz = mp::ist();
    let listed = live.p.jobs(100, 0).map_err(any)?;
    let mut left = Vec::new();
    for (a, b) in old_orders {
        let job = mp::exact_job(&listed, mp::REPORT_ID, *a, *b, tz);
        let done = job
            .as_ref()
            .is_some_and(|j| tk::s(&j["status"]).to_uppercase() == "COMPLETED" && !tk::s(&j["successFile"]).is_empty());
        if let (Some(job), true) = (&job, done) {
            match live.p.download(job) {
                Ok((name, data)) => {
                    std::fs::write(dest.join(name), data)?;
                    continue;
                }
                Err(e) => eprintln!("WARNING {account} old order report {a}..{b} not downloaded: {e}"),
            }
        }
        left.push(a.format("%b %Y").to_string());
    }
    let mut jobs = Vec::new();
    for (rid, ranges) in windows(today) {
        for (a, b) in ranges {
            match mp::exact_job(&listed, rid, a, b, tz) {
                Some(job) => jobs.push(job),
                None if rid == mp::SJIT_RETURNS_REPORT_ID => f.notes.push(format!(
                    "{account} SJIT returns report {a}..{b}: not made by the 9 AM reports batch, no SJIT claim from it today"
                )),
                None => f.notes.push(format!(
                    "{account} report {rid} {}..{}: not made by the 9 AM reports batch, left out",
                    a.format("%d %b"),
                    b.format("%d %b")
                )),
            }
        }
    }
    let wait = num("MYNTRA_SPF_WAIT_MINUTES", 45) as f64;
    for job in &jobs {
        match live.p.collect(job, wait, 30.0) {
            Ok((name, data)) => {
                let folder = if job["reportId"].as_i64() == Some(mp::SJIT_RETURNS_REPORT_ID) {
                    &sjit_dir
                } else {
                    &dest
                };
                std::fs::create_dir_all(folder)?;
                std::fs::write(folder.join(name), data)?;
            }
            Err(e) => f.notes.push(format!(
                "{account} report job {}: {}",
                tk::pystr(&job["id"]),
                cut(&any(e), 80)
            )),
        }
    }
    if !left.is_empty() {
        f.notes.push(format!(
            "{account}: older order reports still to fetch (the 9 AM reports batch asks for them): {}",
            left.join(", ")
        ));
    }
    match tk::portal_tickets(
        &live,
        account,
        input,
        cached,
        &mut f.details,
        &mut f.replies,
        post.replies,
        today,
    ) {
        Ok(t) => f.ticketed = Some(t),
        Err(e) => f.notes.push(format!(
            "{account} SPF tickets not read, no claims raised: {}",
            cut(&e, 80)
        )),
    }
    match live.p.spf_tickets("SJIT", 500, 3, None) {
        Ok(t) => f.sjit = Some(t),
        Err(e) => f.notes.push(format!(
            "{account} SJIT SPF tickets not read, no SJIT claims raised: {}",
            cut(&any(e), 80)
        )),
    }
    let start = (today - TimeDelta::days(num("MYNTRA_SPF_PAY_DAYS", 150)))
        .min(pay_from.unwrap_or(today))
        .max(today - TimeDelta::days(num("MYNTRA_SPF_PAY_MAX_DAYS", 400)));
    let file = dest.join(format!("myntra-payments-TOTAL-{start}_to_{today}-{account}.csv"));
    let get = |url: &str| -> Result<(u16, Vec<u8>)> {
        let r = Session::new(plain()?, std::time::Duration::from_secs(120))
            .get(url)
            .send()?;
        Ok((r.status, r.body))
    };
    match payments::account_payments(&live, &get, start, today, &file) {
        Ok(got) if got.without_lines > 0 => f.notes.push(format!(
            "{account} payments: {} of {} payouts without line rows (Rs {}, Myntra link defect)",
            got.without_lines,
            got.payouts,
            commas(got.missing_amount)
        )),
        Ok(_) => {}
        Err(e) => f
            .notes
            .push(format!("{account} payments not downloaded: {}", cut(&e, 80))),
    }
    save_session(ctx, &live, account);
    Ok(f)
}

/// A report value as Python's ERP client gives it (an ISO text as a time).
pub(crate) fn erp_cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Empty,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => Cell::Int(i),
            _ => Cell::Float(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => {
            let b = s.as_bytes();
            let iso = s.len() >= 19
                && b[4] == b'-'
                && b[7] == b'-'
                && b[10] == b'T'
                && s[..19]
                    .chars()
                    .enumerate()
                    .all(|(i, c)| [4, 7, 10, 13, 16].contains(&i) || c.is_ascii_digit());
            match iso
                .then(|| chrono::NaiveDateTime::parse_from_str(&s[..19], "%Y-%m-%dT%H:%M:%S").ok())
                .flatten()
            {
                Some(t) => Cell::DateTime(t),
                None => Cell::Text(s.clone()),
            }
        }
        other => Cell::Text(other.to_string()),
    }
}

/// pipeline `fetch_erp`: the GRN and dispatch reports as the xlsx files the engine knows by their headers.
fn fetch_erp(input: &Path) -> Result<Vec<String>> {
    let mut erp = ultron_portals::erp::Erp::live()?;
    erp.login()?;
    std::fs::create_dir_all(input)?;
    let mut out = Vec::new();
    for (name, rows) in [("GR GRN Report.xlsx", erp.grn()?), ("Dispatch.xlsx", erp.dispatch()?)] {
        let mut headers: Vec<String> = Vec::new();
        for r in &rows {
            for k in r.keys() {
                if !headers.contains(k) {
                    headers.push(k.clone());
                }
            }
        }
        let cells = rows
            .iter()
            .map(|r| headers.iter().map(|h| r.get(h).map_or(Cell::Empty, erp_cell)).collect())
            .collect();
        let sheet = Sheet {
            name: "Sheet1".into(),
            headers,
            rows: cells,
        };
        write_sheets(
            &input.join(name),
            &[sheet],
            &Options {
                bold_header: true,
                ..Options::default()
            },
        )?;
        out.push(format!("{name}: {} rows", rows.len()));
    }
    Ok(out)
}

/// pipeline `hand_inputs`: the files still dropped by hand in Drive SPF/MYNTRA/input.
fn hand_inputs(drive: &Drive, folder: &DriveFolder<'_>, input: &Path) -> Result<Vec<String>> {
    let Some(src) = folder.subfolder("input", false)? else {
        return Ok(Vec::new());
    };
    let mut got = Vec::new();
    for (name, item) in src.children()? {
        if item["mimeType"] != FOLDER {
            continue;
        }
        let sub = DriveFolder::new(drive, item["id"].as_str().unwrap_or_default());
        let account = ACCOUNTS.contains(&name.as_str());
        if !account && name != "MANUAL RETURN" && name != "LEGACY MASTER" {
            continue;
        }
        for (fname, f) in sub.children()? {
            if f["mimeType"] == FOLDER {
                continue;
            }
            let lower = fname.to_lowercase();
            if account && !(lower.ends_with(".xlsx") || lower.ends_with(".csv")) {
                continue;
            }
            sub.download(&fname, &input.join(&name).join(&fname))?;
            got.push(format!("{name}/{fname}"));
        }
    }
    Ok(got)
}

// ------------------------------------------------------------------------------------------------ master rules

fn rows_of(path: &Path, account: &str) -> Vec<Row> {
    engine::master_rows(path, account, false).unwrap_or_default()
}

fn created(r: &Row) -> Option<NaiveDate> {
    r.get("return_created_date").and_then(V::dt).map(|t| t.date())
}

fn pnum(v: Option<&V>) -> Option<f64> {
    match v? {
        V::Int(n) => Some(*n as f64),
        V::Float(f) => Some(*f),
        V::Str(s) if !s.is_empty() => engine::py_float_parse(s),
        _ => None,
    }
}

fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

/// pipeline `missing_order_months`.
fn missing_order_months(path: &Path, today: NaiveDate) -> BTreeMap<String, Vec<(NaiveDate, NaiveDate)>> {
    let lookback = TimeDelta::days(num("MYNTRA_SPF_ORDER_LOOKBACK", 45));
    let daily_from = today - TimeDelta::days(num("MYNTRA_SPF_ORDER_DAYS", 60));
    let yesterday = today - TimeDelta::days(1);
    let mut out = BTreeMap::new();
    for name in ACCOUNTS {
        let mut months = std::collections::BTreeSet::new();
        for r in rows_of(path, name) {
            if tk::not_worked(&r) || pnum(r.get("ORDER AMOUNT")).is_some() {
                continue;
            }
            let Some(c) = created(&r) else { continue };
            let (mut m, last) = (first_of_month(c - lookback), first_of_month(c));
            while m <= last {
                months.insert(m);
                m = first_of_month(m + TimeDelta::days(32));
            }
        }
        let ranges: Vec<(NaiveDate, NaiveDate)> = months
            .into_iter()
            .filter(|m| *m < daily_from)
            .map(|m| {
                (
                    m,
                    (first_of_month(m + TimeDelta::days(32)) - TimeDelta::days(1)).min(yesterday),
                )
            })
            .collect();
        if !ranges.is_empty() {
            out.insert(name.to_string(), ranges);
        }
    }
    out
}

/// pipeline `oldest_open`.
fn oldest_open(path: &Path) -> HashMap<String, NaiveDate> {
    let mut out = HashMap::new();
    for name in ACCOUNTS {
        for r in rows_of(path, name) {
            if !tk::final_status(&r).is_empty() || tk::not_worked(&r) {
                continue;
            }
            if let Some(c) = created(&r) {
                let e = out.entry(name.to_string()).or_insert(c);
                if c < *e {
                    *e = c;
                }
            }
        }
    }
    out
}

/// pipeline `open_returns`: lookup terms of every return not resolved yet, created since `since`.
fn open_returns(path: &Path, since: NaiveDate) -> Vec<(Key, Value)> {
    let mut out: engine::Ordered<Key, Value> = engine::Ordered::new();
    for name in ACCOUNTS {
        for r in rows_of(path, name) {
            if tk::resolved(&r) || tk::not_worked(&r) {
                continue;
            }
            let Some(c) = created(&r) else { continue };
            if c < since {
                continue;
            }
            let t = |k: &str| or_text(r.get(k)).trim().to_string();
            out.insert(
                (norm(r.get("order_line_id")), norm(r.get("return_id"))),
                json!({"forward_awb": t("forward_tracking_number"), "return_awb": t("return_tracking_number"),
                       "order_id": t("STORE ORDER ID"), "sku": ""}),
            );
        }
    }
    out.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

fn key_text(k: &Key) -> String {
    format!("{}\u{1f}{}", k.0, k.1)
}

/// pipeline `claim_status` (SPF POLICY v5).
fn claim_status(r: &Row, age: Option<i64>) -> &'static str {
    if !or_text(r.get("TICKET ID")).trim().is_empty() {
        return "CLAIM DONE";
    }
    let Some(age) = age.filter(|_| !tk::not_worked(r) && !tk::resolved(r)) else {
        return "NON ELIGIBLE";
    };
    if ultron_workings::myntra_spf::truthy(r.get("deliver_to_seller_date")) {
        return if age <= 7 { "ELIGIBLE" } else { "EXPIRED" };
    }
    if age < 60 {
        "UPCOMING CLAIM"
    } else if age <= 120 {
        "ELIGIBLE"
    } else {
        "EXPIRED"
    }
}

/// pipeline `master_stats`: the dashboard's numbers per account.
fn master_stats(path: &Path, today: NaiveDate) -> Value {
    let first_month = (first_of_month(today) - TimeDelta::days(31 * 5))
        .format("%Y-%m")
        .to_string();
    let buckets = [
        (Some(30), "0-30"),
        (Some(60), "31-60"),
        (Some(120), "61-120"),
        (None, "120+"),
    ];
    let mut out = serde_json::Map::new();
    for name in ACCOUNTS {
        let (mut rows, mut not_worked) = (0, 0);
        let mut fin: BTreeMap<String, i64> = BTreeMap::new();
        let mut by: BTreeMap<&str, i64> = BTreeMap::from([("ERP", 0), ("OMSGuru", 0), ("Manual", 0)]);
        let mut claims: BTreeMap<String, (i64, f64, i64)> = BTreeMap::new();
        let mut open: BTreeMap<&str, (i64, f64)> = buckets.iter().map(|(_, l)| (*l, (0, 0.0))).collect();
        let mut months: BTreeMap<String, (i64, i64, i64)> = BTreeMap::new();
        for r in rows_of(path, name) {
            if tk::not_worked(&r) {
                not_worked += 1;
                continue;
            }
            rows += 1;
            let f = match tk::final_status(&r) {
                "" => "Open",
                x => x,
            };
            *fin.entry(f.into()).or_insert(0) += 1;
            if f == "Return Received" {
                let oms = or_text(r.get("OMSGURU STATUS")).to_uppercase();
                *by.entry(if oms.contains("ERP") {
                    "ERP"
                } else if oms.contains("RECEIVED") {
                    "OMSGuru"
                } else {
                    "Manual"
                })
                .or_insert(0) += 1;
            }
            let start = if ultron_workings::myntra_spf::truthy(r.get("deliver_to_seller_date")) {
                r.get("deliver_to_seller_date")
            } else {
                r.get("return_created_date")
            };
            let age = start.and_then(V::dt).map(|t| (today - t.date()).num_days().max(0));
            let value = pnum(r.get("ORDER AMOUNT")).filter(|v| *v != 0.0).unwrap_or(0.0);
            let c = claims.entry(claim_status(&r, age).into()).or_insert((0, 0.0, 0));
            c.0 += 1;
            c.1 += value;
            c.2 += i64::from(value > 0.0);
            if f == "Open"
                && let Some(age) = age
            {
                let label = buckets
                    .iter()
                    .find(|(lim, _)| lim.is_none_or(|l| age <= l))
                    .map_or("120+", |b| b.1);
                let b = open.entry(label).or_insert((0, 0.0));
                b.0 += 1;
                b.1 += value;
            }
            if let Some(c) = r.get("return_created_date").and_then(V::dt) {
                let m = c.format("%Y-%m").to_string();
                if m >= first_month {
                    let e = months.entry(m).or_insert((0, 0, 0));
                    e.0 += 1;
                    e.1 += i64::from(f == "Open");
                    e.2 += i64::from(f == "Return Received");
                }
            }
        }
        let round = |v: f64| ultron_workings::evening::py_round0(v);
        let mut a = json!({
            "rows": rows, "final": fin, "received_by": by,
            "claims": claims.iter().map(|(k, (n, v, k2))| (k.clone(), json!({"count": n, "value": round(*v), "valued": k2}))).collect::<serde_json::Map<_, _>>(),
            "open_age": open.iter().map(|(k, (n, v))| (k.to_string(), json!({"count": n, "value": round(*v)}))).collect::<serde_json::Map<_, _>>(),
            "months": months.iter().map(|(m, (n, o, r))| json!({"month": m, "returns": n, "open": o, "received": r})).collect::<Vec<_>>(),
        });
        if not_worked > 0 {
            a["not_worked"] = json!(not_worked);
        }
        out.insert(name.into(), a);
    }
    Value::Object(out)
}

/// pipeline `summary_text`.
fn summary_text(path: &Path, notes: &[String]) -> String {
    let names = book::sheet_names(path);
    let mut lines = vec![format!("{:<8}{:>8}", "Account", "Rows")];
    for name in ACCOUNTS {
        if names.iter().any(|n| n == name) {
            let n = book::rows(path, Some(name), false).map(|r| r.len()).unwrap_or(0);
            lines.push(format!("{name:<8}{:>8}", n.saturating_sub(2)));
        }
    }
    let mut out = vec![
        "🧾 <b>Myntra SPF master updated</b>".to_string(),
        "<i>returns, tickets, payouts, ERP receipts</i>".into(),
        String::new(),
        format!("<pre>{}</pre>", esc(&lines.join("\n"))),
        String::new(),
        "📁 Drive: AGENT WORK / SPF CLAIMS / MYNTRA SPF MASTER.xlsx".into(),
    ];
    if !notes.is_empty() {
        out.push(String::new());
        out.push("⚠️ <b>Notes</b>".into());
        out.extend(notes.iter().map(|n| format!("• {}", esc(n))));
    }
    out.join("\n")
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    if !from.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        let dest = to.join(e.file_name());
        if p.is_dir() {
            copy_tree(&p, &dest)?;
        } else {
            std::fs::copy(&p, &dest)?;
            if let Ok(t) = std::fs::metadata(&p).and_then(|m| m.modified()) {
                let _ = std::fs::File::options()
                    .write(true)
                    .open(&dest)
                    .and_then(|f| f.set_modified(t));
            }
        }
    }
    Ok(())
}

fn files(root: &Path) -> Vec<PathBuf> {
    fn go(d: &Path, root: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                go(&p, root, out);
            } else if let Ok(r) = p.strip_prefix(root) {
                out.push(r.to_path_buf());
            }
        }
    }
    let mut out = Vec::new();
    go(root, root, &mut out);
    out.sort();
    out
}

fn build(
    work: &Path,
    today: NaiveDate,
    oms: &HashMap<Key, String>,
    details: &BTreeMap<String, Vec<Detail>>,
) -> Result<Built> {
    let flat: Vec<Detail> = ACCOUNTS
        .iter()
        .flat_map(|a| details.get(*a).cloned().unwrap_or_default())
        .collect();
    Engine::new(
        work,
        Opts {
            today,
            oms: oms.clone(),
            details: flat,
        },
    )
    .build()
}

fn details_of(v: &Value) -> BTreeMap<String, Vec<Detail>> {
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(a, rows)| {
                    (
                        a.clone(),
                        rows.as_array()
                            .map(|r| r.iter().map(engine::detail_of).collect())
                            .unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
        .unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------ the run

pub fn run(ctx: &Ctx) -> Result<u8> {
    if env("MYNTRA_SPF_FOLDER_ID", "").is_empty() {
        bail!("MYNTRA_SPF_FOLDER_ID (Drive folder SPF/MYNTRA) not set");
    }
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    if ctx.rehearse && bundle.is_none() {
        bail!("no Python bundle (output/shadow/myntra-spf/bundle.json) to rehearse against");
    }
    let snap = ctx
        .dir
        .parent()
        .and_then(Path::parent)
        .map(|o| o.join("shadow").join("myntra-spf").join("work"))
        .context("output")?;
    let post = Posting::decide(ctx.no_upload || ctx.rehearse);
    println!("Posting on the portal: {post:?}");
    let drive = Drive::connect()?;
    let folder = DriveFolder::new(&drive, &env("MYNTRA_SPF_FOLDER_ID", ""));
    let claims_folder = agent_folder(&drive, &[SPF_CLAIMS], false)?;
    let master_id = claims_folder
        .as_ref()
        .map(|f| f.children())
        .transpose()?
        .and_then(|c| c.get(MASTER_NAME).and_then(|x| x["id"].as_str().map(str::to_string)))
        .ok_or_else(|| anyhow!("{MASTER_NAME} not found in Drive AGENT WORK/{SPF_CLAIMS}"))?;
    let mut master = DriveFile::new(&drive, &master_id);
    let tmp = std::env::temp_dir().join(format!("myntra_spf_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let work = tmp.join("work");
    let input = work.join("input");
    std::fs::create_dir_all(&input)?;
    let today = match &bundle {
        Some(b) => b["today"]
            .as_str()
            .and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok())
            .unwrap_or_else(|| Local::now().date_naive()),
        None => Local::now().date_naive(),
    };
    // the inputs: in a rehearsal the Python run's own (its master and data file as downloaded), fetched again beside
    let fetch_into = if ctx.rehearse {
        tmp.join("fetched")
    } else {
        work.clone()
    };
    let fin = fetch_into.join("input");
    std::fs::create_dir_all(&fin)?;
    master.download(&fetch_into.join(MASTER_NAME), !ctx.no_upload && !ctx.rehearse)?;
    if let Some(f) = &claims_folder
        && f.download(DATA_NAME, &fetch_into.join(DATA_NAME))?.is_none()
    {
        println!("{DATA_NAME} not on Drive yet: TICKETS / INPUT LOG read from the master once");
    }
    if ctx.rehearse {
        for name in [MASTER_NAME, DATA_NAME] {
            if snap.join(name).exists() {
                std::fs::copy(snap.join(name), work.join(name))?;
            }
        }
    }
    let mut notes: Vec<String> = Vec::new();
    println!("Hand inputs from Drive: {:?}", hand_inputs(&drive, &folder, &fin)?);
    let pod_ok = agent_folder(&drive, &[POD_FOLDER], false)
        .ok()
        .flatten()
        .and_then(|f| f.download(POD_FILE, &fin.join(POD_FILE)).ok().flatten())
        .is_some();
    if !pod_ok {
        notes.push(format!("POD sheet AGENT WORK/{POD_FOLDER}/{POD_FILE} not read"));
    }
    // the run's own inputs (in a rehearsal the Python run's master and data file)
    let base = work.join(MASTER_NAME);
    let old_orders = missing_order_months(&base, today);
    let cached = tk::read_details(&work)?;
    let pay_from = oldest_open(&base);
    // the accounts side by side, with the ERP
    let results: Mutex<Vec<(String, Result<Fetched>)>> = Mutex::new(Vec::new());
    let erp: Mutex<Option<Result<Vec<String>>>> = Mutex::new(None);
    std::thread::scope(|s| {
        for account in ACCOUNTS {
            let (results, cached, old_orders, pay_from, fin) = (&results, &cached, &old_orders, &pay_from, &fin);
            s.spawn(move || {
                let got = fetch_account(
                    ctx,
                    account,
                    today,
                    fin,
                    old_orders.get(account).map_or(&[][..], Vec::as_slice),
                    cached,
                    pay_from.get(account).copied(),
                    post,
                );
                results.lock().expect("results").push((account.to_string(), got));
            });
        }
        let (erp, fin) = (&erp, &fin);
        s.spawn(move || *erp.lock().expect("erp") = Some(fetch_erp(fin)));
    });
    let mut ticketed: HashMap<String, HashSet<String>> = HashMap::new();
    let mut sjit_tickets: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut details: BTreeMap<String, Vec<Detail>> = BTreeMap::new();
    let mut fetched = results.into_inner().expect("results");
    fetched.sort_by_key(|(a, _)| ACCOUNTS.iter().position(|x| x == a));
    let mut replies = Vec::new();
    for (account, got) in fetched {
        match got {
            Ok(f) => {
                notes.extend(f.notes);
                replies.extend(f.replies);
                if let Some(t) = f.ticketed {
                    ticketed.insert(account.clone(), t);
                    details.insert(account.clone(), f.details);
                }
                if let Some(t) = f.sjit {
                    sjit_tickets.insert(account, t);
                }
            }
            Err(e) => notes.push(format!(
                "Myntra {account} reports not fetched, no SPF claim for it today: {}",
                cut(&e, 100)
            )),
        }
    }
    let _ = replies;
    let mut paused: Vec<String> = if pod_ok { Vec::new() } else { vec!["POD sheet".into()] };
    match erp.into_inner().expect("erp") {
        Some(Ok(lines)) => println!("ERP: {lines:?}"),
        Some(Err(e)) => {
            notes.push(format!("ERP GRN / dispatch not read: {}", cut(&e, 100)));
            paused.push("ERP".into());
        }
        None => {}
    }
    if let Some(b) = &bundle {
        // the rehearsal builds on what the Python run fetched; what it fetched itself is only compared
        let mine: Vec<String> = files(&fin).iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let theirs: Vec<String> = files(&snap.join("input"))
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        println!(
            "rehearsal myntra-spf fetched: {} files (Python {}), names {}",
            mine.len(),
            theirs.len(),
            if mine == theirs { "same" } else { "differ" }
        );
        ctx.fact_private("fetched", json!({"files": mine}));
        ctx.fact("fetch_notes", json!(notes));
        ctx.fact_private(
            "ticketed",
            json!(
                ticketed
                    .iter()
                    .map(|(a, v)| {
                        let mut v: Vec<&String> = v.iter().collect();
                        v.sort();
                        (a.clone(), json!(v))
                    })
                    .collect::<BTreeMap<_, _>>()
            ),
        );
        copy_tree(&snap.join("input"), &input)?;
        copy_tree(&snap.join("sjit"), &work.join("sjit"))?;
        notes = strings(&b["fetch_notes"]);
        paused = strings(&b["paused"]);
        ticketed = b["ticketed"]
            .as_object()
            .map(|o| {
                o.iter()
                    .map(|(a, v)| (a.clone(), strings(v).into_iter().collect()))
                    .collect()
            })
            .unwrap_or_default();
        sjit_tickets = serde_json::from_value(b["sjit_tickets"].clone()).unwrap_or_default();
        details = details_of(&b["details_read"]);
    } else {
        // the work folder is the fetch folder
    }
    // the engine deletes the inputs it has used: kept as fetched, for a rebuild on a newer master
    copy_tree(&input, &work.join("input_fetched"))?;
    let first = build(&work, today, &HashMap::new(), &details)?;
    let after_engine: HashSet<PathBuf> = files(&input).into_iter().collect();
    // OMSGuru for the rows still without a final status
    let mut unread: HashSet<Key> = HashSet::new();
    let mut oms: HashMap<Key, String> = HashMap::new();
    let since = today - TimeDelta::days(num("MYNTRA_SPF_OMS_DAYS", 180));
    let wanted = open_returns(&work.join(MASTER_NAME), since);
    match &bundle {
        Some(b) => {
            let mut keys: Vec<Value> = wanted.iter().map(|(k, _)| json!([k.0, k.1])).collect();
            keys.sort_by_key(|k| (tk::s(&k[0]), tk::s(&k[1])));
            ctx.fact_private("wanted", Value::Array(keys));
            for r in b["oms"].as_array().into_iter().flatten() {
                oms.insert((tk::s(&r[0]), tk::s(&r[1])), tk::s(&r[2]));
            }
            for r in b["unread"].as_array().into_iter().flatten() {
                unread.insert((tk::s(&r[0]), tk::s(&r[1])));
            }
            let received = oms.values().filter(|v| v.to_uppercase().contains("RECEIVED")).count();
            notes.insert(
                0,
                format!("OMSGuru checked {} open returns: {received} received", wanted.len()),
            );
            if !unread.is_empty() {
                notes.push(format!(
                    "OMSGuru: {} of {} lookups failed: no SPF claim on those returns today",
                    unread.len(),
                    wanted.len()
                ));
            }
        }
        None if wanted.is_empty() => notes.insert(0, "OMSGuru checked 0 open returns: 0 received".into()),
        None => match crate::run::omsguru() {
            Ok(client) => {
                let lookup = ultron_portals::omsguru::returns::ReturnLookup::new(&client);
                let keyed: Vec<(String, Value)> = wanted.iter().map(|(k, v)| (key_text(k), v.clone())).collect();
                let (found, failed, more) = ultron_portals::omsguru::returns::myntra_statuses(&lookup, &keyed);
                let back = |t: &str| -> Key {
                    let (a, b) = t.split_once('\u{1f}').unwrap_or((t, ""));
                    (a.to_string(), b.to_string())
                };
                oms = found.iter().map(|(k, v)| (back(k), v.clone())).collect();
                unread = failed.iter().map(|k| back(k)).collect();
                notes.extend(more);
                let received = oms.values().filter(|v| v.to_uppercase().contains("RECEIVED")).count();
                notes.insert(
                    0,
                    format!("OMSGuru checked {} open returns: {received} received", wanted.len()),
                );
            }
            Err(e) => {
                notes.push(format!("OMSGuru not checked: {}", cut(&e, 100)));
                paused.push("OMSGuru".into());
            }
        },
    }
    // the claims due today, raised; the SJIT / FBM claims
    let received: HashSet<Key> = oms
        .iter()
        .filter(|(_, v)| v.to_uppercase().contains("RECEIVED"))
        .map(|(k, _)| k.clone())
        .collect();
    let skip: HashSet<Key> = received.union(&unread).cloned().collect();
    let mut sjit_out: BTreeMap<String, sjit::Out> = BTreeMap::new();
    let mut claim_lines: Vec<String> = Vec::new();
    let mut marked = false;
    let portals: HashMap<String, Live<'_>> = if !ctx.rehearse && paused.is_empty() {
        ACCOUNTS
            .iter()
            .filter_map(|a| portal(ctx, a).ok().map(|p| (a.to_string(), p)))
            .collect()
    } else {
        HashMap::new()
    };
    if !paused.is_empty() {
        let line = format!("SPF claims not raised today: {} not read", paused.join(", "));
        notes.insert(0, line);
    } else {
        let due = tk::candidates(&work, today, &ticketed, &skip)?;
        let prev_sjit = work.join("previous_sjit").join(sjit::SJIT_MASTER);
        if ctx.rehearse {
            copy_tree(&snap.join("previous_sjit"), &work.join("previous_sjit"))?;
        } else if let Some(f) = &claims_folder
            && !prev_sjit.exists()
        {
            f.download(sjit::SJIT_MASTER, &prev_sjit)?;
        }
        let seen = sjit::previous_items(&prev_sjit).unwrap_or_default();
        let mut sjit_reasons: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (account, tickets) in &sjit_tickets {
            let claimed = tk::sjit_ticketed(tickets);
            let empty = HashSet::new();
            let master: HashSet<String> = due
                .blocked
                .get(account)
                .unwrap_or(&empty)
                .union(ticketed.get(account).unwrap_or(&empty))
                .cloned()
                .collect();
            let mut items = tk::sjit_returns(&work.join("sjit").join(account))?;
            let known: HashSet<String> = items.iter().map(|i| i.core.clone()).collect();
            items.extend(
                seen.get(account)
                    .into_iter()
                    .flatten()
                    .filter(|i| !known.contains(&i.core))
                    .cloned(),
            );
            let moving = due.transit.get(account).unwrap_or(&empty);
            let out = sjit_out.entry(account.clone()).or_default();
            for i in &items {
                out.reasons.insert(
                    i.core.clone(),
                    tk::sjit_reason(i, today, &claimed, &master, moving).to_string(),
                );
            }
            sjit_reasons.insert(account.clone(), out.reasons.clone());
            if ctx.rehearse {
                continue;
            }
            let Some(p) = portals.get(account.as_str()) else {
                continue;
            };
            claim_lines.extend(tk::sjit_tat_disputes(p, account, tickets, post.disputes, today));
            let rows: Vec<tk::Item> = items
                .iter()
                .filter(|i| out.reasons.get(&i.core).is_some_and(String::is_empty))
                .cloned()
                .collect();
            if !rows.is_empty() {
                let mut res = BTreeMap::new();
                claim_lines.extend(tk::raise_sjit_claims(p, account, &rows, post.sjit, today, &mut res));
                out.results = res;
            }
        }
        match &bundle {
            Some(b) => {
                ctx.fact_private("due", json!(due.claims));
                for (account, reasons) in &sjit_reasons {
                    ctx.fact_private(&format!("/sjit_out/{account}/reasons"), json!(reasons));
                }
                claim_lines = strings(&b["claim_lines"]);
                for (a, o) in b["sjit_out"].as_object().into_iter().flatten() {
                    let x = sjit_out.entry(a.clone()).or_default();
                    for (k, v) in o["results"].as_object().into_iter().flatten() {
                        x.results.insert(k.clone(), tk::ItemResult::from_json(v));
                    }
                }
                copy_tree(&snap.join("claim_files"), &input)?;
            }
            None => {
                let mut lines = Vec::new();
                for account in ACCOUNTS {
                    let Some(wanted) = due.claims.get(account).filter(|w| w.values().any(|v| !v.is_empty())) else {
                        continue;
                    };
                    if !ticketed.contains_key(account) {
                        continue;
                    }
                    let seller = mp::SELLERS.iter().find(|(a, _)| *a == account).map(|(_, s)| *s);
                    let p = portals.get(account).map(|p| p as &dyn Portal);
                    let d = details.entry(account.to_string()).or_default();
                    match tk::raise_claims(p, account, wanted, &input, post.claims, seller, d) {
                        Ok(l) => lines.extend(l),
                        Err(e) => lines.push(format!("{account} SPF claims failed: {}", cut(&e, 80))),
                    }
                }
                lines.extend(std::mem::take(&mut claim_lines));
                claim_lines = if lines.is_empty() {
                    vec!["SPF claims: none due today".into()]
                } else {
                    lines
                };
            }
        }
        for l in claim_lines.iter().rev() {
            notes.insert(0, l.clone());
        }
        // disputes on rejected claims, pickups by the courier's tracking
        let (due_d, pick) = tk::disputes(&work, today, &details, &skip)?;
        if let Some(b) = &bundle {
            let picks: BTreeMap<&String, Vec<String>> = pick
                .iter()
                .map(|(a, idx)| {
                    (
                        a,
                        idx.iter().map(|i| or_text(details[a][*i].get("TICKET ID"))).collect(),
                    )
                })
                .collect();
            ctx.fact_private("disputes", json!({"due": due_d, "pick": picks}));
            details = details_of(&b["details_after"]);
            marked = b["marked"].as_bool().unwrap_or(false);
            for l in strings(&b["dispute_lines"]).into_iter().rev() {
                notes.insert(0, l);
            }
        } else {
            let registry = ultron_workings::couriers::Registry::new(
                &ultron_core::wire::chrome()?,
                &std::rc::Rc::new(ultron_workings::couriers::Clock::new(0.0, true)),
                tracking_config(),
            );
            let track = |awb: &str| -> tk::Tracked {
                let Some(c) = registry.get("", awb) else {
                    return (
                        false,
                        Vec::new(),
                        format!("unknown partner '' for {awb}"),
                        String::new(),
                    );
                };
                match c.fetch(awb) {
                    Ok(t) => (t.ok, t.events.clone(), t.error.clone(), t.status_raw.clone()),
                    Err(e) => (false, Vec::new(), format!("{e:#}"), String::new()),
                }
            };
            let mut order: Vec<&str> = ACCOUNTS.iter().copied().filter(|a| due_d.contains_key(*a)).collect();
            order.extend(
                ACCOUNTS
                    .iter()
                    .copied()
                    .filter(|a| pick.contains_key(*a) && !due_d.contains_key(*a)),
            );
            for account in order {
                let due_a = due_d.get(account);
                let pick_a = pick.get(account);
                if due_a.is_none() && pick_a.is_none() {
                    continue;
                }
                let p = portals.get(account).map(|p| p as &dyn Portal);
                if let Some(ids) = due_a {
                    for l in tk::open_disputes(p, account, ids, post.disputes).into_iter().rev() {
                        notes.insert(0, l);
                    }
                }
                if let (Some(idx), Some(p)) = (pick_a, p) {
                    let rows = details.entry(account.to_string()).or_default();
                    let mut refs: Vec<&mut Detail> = rows
                        .iter_mut()
                        .enumerate()
                        .filter(|(i, _)| idx.contains(i))
                        .map(|(_, d)| d)
                        .collect();
                    let lines = tk::check_pickups(p, account, &mut refs, post.disputes, &track);
                    marked = marked || refs.iter().any(|d| d.contains_key(engine::PICKUP_CHECK));
                    for l in lines.into_iter().rev() {
                        notes.insert(0, l);
                    }
                }
            }
        }
    }
    for (account, p) in &portals {
        save_session(ctx, p, account);
    }
    for p in files(&input).into_iter().filter(|p| !after_engine.contains(p)) {
        let dest = work.join("claim_files").join(&p);
        std::fs::create_dir_all(dest.parent().context("claim file")?)?;
        std::fs::copy(input.join(&p), dest)?;
    }
    let claims_raised = claim_lines.iter().any(|l| l.contains(" raised ("));
    let mut built = None;
    if !oms.is_empty() || claims_raised || marked {
        built = Some(build(&work, today, &oms, &details)?);
    }
    // the SJIT / FBM master
    let why_not = if paused.is_empty() {
        String::new()
    } else {
        format!("{} not read", paused.join(", "))
    };
    let sjit_dest = work.join(sjit::SJIT_MASTER);
    let prev_sjit = work.join("previous_sjit").join(sjit::SJIT_MASTER);
    if ctx.rehearse {
        copy_tree(&snap.join("previous_sjit"), &work.join("previous_sjit"))?;
    } else if let Some(f) = &claims_folder
        && !ctx.no_upload
    {
        if !prev_sjit.exists() {
            f.download(sjit::SJIT_MASTER, &prev_sjit)?;
        }
        f.download(sjit::SJIT_DATA, &prev_sjit.with_file_name(sjit::SJIT_DATA))?;
    }
    match sjit::build(
        &work.join(MASTER_NAME),
        &work,
        today,
        &sjit_tickets,
        &sjit_out,
        Some(&prev_sjit),
        &sjit_dest,
        &why_not,
    ) {
        Ok(stats) => {
            let out = ctx
                .dir
                .parent()
                .and_then(Path::parent)
                .map(|o| o.join("myntra_spf"))
                .unwrap_or_default();
            let _ = std::fs::create_dir_all(&out);
            if !ctx.rehearse {
                let _ = std::fs::copy(&sjit_dest, out.join(sjit::SJIT_MASTER));
                let _ = std::fs::copy(sjit_dest.with_file_name(sjit::SJIT_DATA), out.join(sjit::SJIT_DATA));
            }
            if let Some(f) = claims_folder.as_ref().filter(|_| !ctx.no_upload) {
                for p in [sjit_dest.clone(), sjit_dest.with_file_name(sjit::SJIT_DATA)] {
                    if let Err(e) = ctx.put_drive(f, &p, XLSX, "AGENT WORK/SPF CLAIMS") {
                        notes.push(format!("SJIT SPF master not uploaded: {}", cut(&e, 100)));
                        break;
                    }
                }
            }
            notes.push(sjit::note(&stats));
        }
        Err(e) => notes.push(format!("SJIT SPF master not built: {}", cut(&e, 100))),
    }
    let waiting: Vec<(String, usize)> = ACCOUNTS
        .iter()
        .filter_map(|a| {
            details.get(*a).map(|rows| {
                (
                    a.to_string(),
                    rows.iter()
                        .filter(|d| or_text(d.get("NEEDS OUR REPLY")) == "YES")
                        .count(),
                )
            })
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    if !waiting.is_empty() {
        notes.insert(
            0,
            format!(
                "SPF claims awaiting our response (TICKETS in MYNTRA SPF BOT DATA): {}",
                waiting
                    .iter()
                    .map(|(a, n)| format!("{a} {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    let out_dir = ctx
        .dir
        .parent()
        .and_then(Path::parent)
        .map(|o| o.join("myntra_spf"))
        .context("output")?;
    if ctx.no_upload {
        notes.push("not uploaded to Drive (test run): output/myntra_spf; nothing posted on the portal".into());
    }
    if let Some(b) = &bundle {
        // compared with what the Python run wrote and recorded
        let last = built.unwrap_or(first);
        ctx.fact("today", json!(today.format("%Y-%m-%d").to_string()));
        ctx.fact_private("before", last.before.clone());
        ctx.fact_private("rows", engine::shadow_rows(&last));
        ctx.fact("summary", last.summary.clone());
        for (label, theirs, mine) in [
            ("master", out_dir.join(MASTER_NAME), work.join(MASTER_NAME)),
            ("data file", out_dir.join(DATA_NAME), work.join(DATA_NAME)),
            ("SJIT master", out_dir.join(sjit::SJIT_MASTER), sjit_dest.clone()),
            (
                "SJIT data file",
                out_dir.join(sjit::SJIT_DATA),
                sjit_dest.with_file_name(sjit::SJIT_DATA),
            ),
        ] {
            match book::compare(&theirs, &mine) {
                Ok(c) => {
                    let differ: u64 = c["sheets"]
                        .as_object()
                        .map(|s| s.values().filter_map(|x| x["differ"].as_u64()).sum())
                        .unwrap_or(0);
                    println!(
                        "rehearsal myntra-spf {label} cells: {} ({differ} cells differ{})",
                        if c["same"] == true { "same" } else { "differs" },
                        book::where_differ(&c)
                    );
                    if let Ok(d) = book::differences(&theirs, &mine, 50) {
                        let _ = std::fs::create_dir_all(&ctx.dir);
                        let _ = std::fs::write(
                            ctx.dir.join(format!("{}.diff.json", label.replace(' ', "_"))),
                            serde_json::to_string_pretty(&d).unwrap_or_default(),
                        );
                    }
                }
                Err(e) => println!("rehearsal myntra-spf {label} cells: not compared ({e:#})"),
            }
        }
        let text = summary_text(&work.join(MASTER_NAME), &notes);
        ctx.fact("notes", json!(notes));
        ctx.fact("text", json!(text));
        ctx.fact("dashboard", master_stats(&work.join(MASTER_NAME), today));
        let _ = b;
        ctx.send(&text)?;
        ctx.publish("myntra_spf", &json!({"day": today.format("%Y-%m-%d").to_string(), "notes": notes, "accounts": master_stats(&work.join(MASTER_NAME), today)}));
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(0);
    }
    std::fs::create_dir_all(&out_dir)?;
    std::fs::copy(work.join(MASTER_NAME), out_dir.join(MASTER_NAME))?;
    if work.join(DATA_NAME).exists() {
        std::fs::copy(work.join(DATA_NAME), out_dir.join(DATA_NAME))?;
    }
    if !ctx.no_upload {
        upload_master(ctx, &mut master, &work, today, &oms, &details, &mut notes)?;
        if let Some(f) = &claims_folder
            && work.join(DATA_NAME).exists()
            && let Err(e) = ctx.put_drive(f, &work.join(DATA_NAME), XLSX, "AGENT WORK/SPF CLAIMS")
        {
            notes.push(format!("{DATA_NAME} not uploaded: {}", cut(&e, 100)));
        }
    }
    let text = summary_text(&work.join(MASTER_NAME), &notes);
    ctx.send(&text)?;
    let accounts = master_stats(&work.join(MASTER_NAME), today);
    ctx.publish(
        "myntra_spf",
        &json!({"day": today.format("%Y-%m-%d").to_string(), "notes": notes, "accounts": accounts}),
    );
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(0)
}

/// pipeline `upload_master`: the new master onto Drive; when someone saved it during the run, their version is
/// downloaded and built again on the inputs as fetched (plus this run's claim ticket files), at most 3 tries.
#[allow(clippy::too_many_arguments)]
fn upload_master(
    ctx: &Ctx,
    master: &mut DriveFile<'_>,
    work: &Path,
    today: NaiveDate,
    oms: &HashMap<Key, String>,
    details: &BTreeMap<String, Vec<Detail>>,
    notes: &mut Vec<String>,
) -> Result<()> {
    if ctx.holding() {
        ctx.hold(json!({"kind": "drive", "name": MASTER_NAME, "folder": "AGENT WORK/SPF CLAIMS"}));
        return Ok(());
    }
    for attempt in 1..=3 {
        ctx.outward();
        match master.upload(&work.join(MASTER_NAME)) {
            Ok(()) => return Ok(()),
            Err(e)
                if attempt < 3
                    && e.downcast_ref::<ultron_core::drive::DriveError>()
                        .is_some_and(|d| matches!(d, ultron_core::drive::DriveError::Conflict(_))) =>
            {
                eprintln!("WARNING {e:#} Rebuilding on the newer master (try {}).", attempt + 1);
            }
            Err(e) => return Err(e),
        }
        if attempt == 1 {
            notes.push("Master saved on Drive during the run: rebuilt on that version, edits kept".into());
        }
        master.download(&work.join(MASTER_NAME), true)?;
        let input = work.join("input");
        let _ = std::fs::remove_dir_all(&input);
        copy_tree(&work.join("input_fetched"), &input)?;
        copy_tree(&work.join("claim_files"), &input)?;
        build(work, today, oms, details)?;
    }
    Ok(())
}

/// The courier registry's config (tracking_config.json and the SHADOWFAX_TOKEN secret, as registry.project_registry).
fn tracking_config() -> Value {
    let path = ultron_core::config::project_root().join("tracking_config.json");
    let mut cfg: Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}));
    let token = env("SHADOWFAX_TOKEN", "");
    if !token.is_empty() {
        cfg["couriers"]["SHADOWFAX"]["token"] = json!(token);
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_like_python() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).expect("a day");
        let w = windows(today);
        let d = |m, dd| NaiveDate::from_ymd_opt(2026, m, dd).expect("a day");
        assert_eq!(w[0], (12, vec![(d(11, 20), d(12, 19))]));
        assert_eq!(w[2].1, vec![(d(10, 21), d(11, 19)), (d(11, 20), d(12, 19))]);
        assert_eq!(w[3].1, vec![(d(8, 22), d(9, 18)), (d(9, 19), d(10, 18))]);
    }

    #[test]
    fn text_like_python() {
        let t = summary_text(Path::new("/nonexistent.xlsx"), &["a < b".into()]);
        assert!(t.ends_with("⚠️ <b>Notes</b>\n• a &lt; b"));
        assert!(t.contains("<pre>Account     Rows</pre>"));
    }
}
