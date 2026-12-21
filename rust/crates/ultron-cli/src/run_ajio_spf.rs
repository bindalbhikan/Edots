//! `ultron run ajio-spf` (workings/ajio_spf/pipeline.py, 10 AM daily; transit tickets and replies on Wednesday and
//! Saturday): the AJIO SPF claims. The master (AGENT WORK/SPF CLAIMS/AJIO MASTER.xlsx) and its data file from Drive
//! with the manual and old OMS registers; the returns and credit note reports the 9 AM batch saved in AJIO/DAILY
//! REPORTS; the SPF tickets read in full (Tickets.xlsx); the ERP's GRN and AJIO dispatch; the SRM ledger
//! (PAYMENT.xlsx); the returns POD register (Google Sheet); the master built (`ajio_engine`, a port of
//! master_engine.py), OMSGuru's lookups of the open returns written in and the master built again; each open
//! return's courier pickup tracked (`ajio_tat::tracking` over `wire::chrome()`) and written in; the claim rules
//! (`ajio_spf`), the SPF tickets due raised, the replies on the tickets waiting for us (the model drafts them, else
//! the fixed rules); the SPF BOT LOG, the master and data file back on Drive, the actions file, the Telegram summary
//! and the dashboard's numbers.
//!
//! Nothing is posted to AJIO on a dry run (SPF_DRY_RUN, `--dry-run 0|1`) or on a run where a source failed.
//!
//! A rehearsal runs after the Python run has raised its tickets and replaced the master on Drive. It fetches every
//! source again (reads only) and compares what it fetched (`inputs`, `fetch_errors`, `spf_tickets`), then builds on
//! exactly what the Python run fetched (the ajio-master shadow's copy of the work folder before the first build).
//! It compares the returns looked up in OMSGuru (`/oms/wanted`) and replays OMSGuru's answers, compares the AWBs
//! tracked (`/pickup_plan/...`) and replays the couriers' answers, compares the claim rules' results, replays the
//! tickets and replies the Python run made, and compares the master and data file as uploaded cell by cell, the
//! summary text and the dashboard. Nothing is posted, uploaded or sent.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, Local, NaiveDate, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::{env, flag, num};
use ultron_core::drive::{Drive, DriveFile, DriveFolder, XLSX, agent_folder};
use ultron_core::xlsx::{Options, Sheet, write_sheets};
use ultron_portals::ajio::{AjioClient, AjioError, AjioIds, spf_payload};
use ultron_workings::ajio_spf::{self, Row, Rules, SummaryInput};
use ultron_workings::ajio_spf_steps::{self as steps, DATA_NAME, MASTER_NAME, SpfPortal, Tracked};

use crate::run::{Ctx, python_bundle};

const SPF_CLAIMS: &str = "SPF CLAIMS";
const SHOWN: &str = "AGENT WORK/SPF CLAIMS";
const POD_TAB: &str = "PODS";
const SHEETS_SCOPE: &str = "https://www.googleapis.com/auth/spreadsheets";
const LOOKUP_FILES: [(&str, &str); 2] = [
    ("SPF_MANUAL_DRIVE_FILE_ID", "AJIO RETURN SHEET MANUAL - DRIVE.xlsx"),
    ("SPF_OMS_DRIVE_FILE_ID", "AJIO RETURN SHEET OMS GURU - DRIVE.xlsx"),
];
/// The master columns the claim rules, the ticket text, the summary and the dashboard read (pipeline
/// `SHADOW_COLUMNS`).
const SHADOW_COLUMNS: [&str; 19] = [
    "RETURN ORDER NUMBER",
    "POB ID",
    "OMSGURU STATUS",
    "MANUAL RETURN STATUS",
    "TICKET ID",
    "COURIER PICKUP",
    "Credit Note Acceptance date",
    "Credit Note Posting Status",
    "Return Delivered Date",
    "3PL Delivery Status",
    "Return Status",
    "Delivery Challan Date",
    "Return Created Date",
    "G4 PAYMENT",
    "IC REVERSE",
    "Return AWB No",
    "Return Carrier Name",
    "FWD B2B Invoice Amt",
    "STATUS",
];

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

// ------------------------------------------------------------------------------------------------ AJIO

/// The AJIO client for raising, every ticket marked outward.
struct Live<'a> {
    c: &'a AjioClient,
    ctx: &'a Ctx,
}

impl SpfPortal for Live<'_> {
    fn return_tickets(&self, return_order: &str) -> Result<Vec<Value>> {
        Ok(self.c.return_tickets(return_order)?)
    }
    fn return_order(&self, return_order: &str, pob_id: &str) -> Result<Option<Value>> {
        Ok(self.c.return_order(return_order, pob_id)?)
    }
    fn create_spf(&self, payload: &Value) -> Result<String> {
        self.ctx.outward();
        Ok(self.c.create_spf(payload)?)
    }
    fn unsure(&self, e: &anyhow::Error) -> bool {
        matches!(e.downcast_ref::<AjioError>(), Some(AjioError::Unsure(_)))
    }
    fn pause(&self, secs: f64) {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    }
}

/// pipeline `dry_run`: posting only when switched on explicitly (`--dry-run 0` or SPF_DRY_RUN=0/false/no/off).
fn dry_run(ctx: &Ctx) -> bool {
    match ctx.opts.get("dry-run") {
        Some(v) => v != "0",
        None => flag("SPF_DRY_RUN", true),
    }
}

/// pipeline `run_mode`: "master", "disputes" or "full" (only on a Wednesday or Saturday in India).
fn run_mode(master_only: bool, disputes: bool, day: NaiveDate) -> &'static str {
    if master_only {
        "master"
    } else if !disputes && [2, 5].contains(&day.weekday().num_days_from_monday()) {
        "full"
    } else {
        "disputes"
    }
}

/// core/clients `_login`.
fn login_pair(a: &str, b: &str) -> Result<(String, String)> {
    let (x, y) = (env(a, ""), env(b, ""));
    if x.is_empty() || y.is_empty() {
        bail!("{a} / {b} not set");
    }
    Ok((x, y))
}

// ------------------------------------------------------------------------------------------------ fetching

/// What the fetch got besides the files in input/.
#[derive(Default)]
struct Fetched {
    client: Option<AjioClient>,
    tickets: Option<Vec<Value>>,
    errors: Vec<String>,
}

/// pipeline `saved_reports`: the 9 AM batch's AJIO files of a kind for first..last into `dest`; days it does not
/// hold fail the step.
fn saved_reports(
    drive: &Drive,
    kind: &str,
    first: NaiveDate,
    last: NaiveDate,
    dest: &Path,
    wait_minutes: i64,
    name: &dyn Fn(NaiveDate, NaiveDate) -> String,
) -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs((wait_minutes.max(0) * 60) as u64);
    let (folder, picked) = loop {
        let folder = agent_folder(drive, &["AJIO", "DAILY REPORTS"], false)?;
        let found: Vec<(String, NaiveDate, NaiveDate)> = match &folder {
            Some(f) => f
                .children()?
                .keys()
                .filter_map(|n| {
                    ultron_workings::reports_batch::days_of("AJIO", kind, n).map(|(a, b)| (n.clone(), a, b))
                })
                .collect(),
            None => Vec::new(),
        };
        let picked = steps::pick_reports(&found, first, last);
        let reach = picked.iter().map(|x| x.2).max();
        if reach.is_some_and(|r| r >= last) || std::time::Instant::now() >= deadline {
            break (folder, picked);
        }
        println!("AJIO {kind}: waiting for the batch's file up to {last}");
        std::thread::sleep(std::time::Duration::from_secs(60));
    };
    std::fs::create_dir_all(dest)?;
    let mut held: HashSet<NaiveDate> = HashSet::new();
    for (n, a, b) in &picked {
        let Some(f) = &folder else { break };
        if f.download(n, &dest.join(name((*a).max(first), *b)))?.is_none() {
            continue;
        }
        let mut d = *a;
        while d <= *b {
            held.insert(d);
            d += TimeDelta::days(1);
        }
    }
    let mut missing = Vec::new();
    let mut d = first;
    while d <= last {
        if !held.contains(&d) {
            missing.push(d);
        }
        d += TimeDelta::days(1);
    }
    if !missing.is_empty() {
        bail!(
            "the 9 AM reports batch has no AJIO {kind} report for {}",
            steps::missing_text(&missing)
        );
    }
    Ok(())
}

/// Rows of JSON objects as one sheet, the first row's keys as headers (pipeline `write_xlsx(..., {name: (keys of
/// the first row, rows)})`).
fn json_sheet(name: &str, rows: &[Value], cell: &dyn Fn(&Value) -> ultron_core::xlsx::Cell) -> Sheet {
    let headers: Vec<String> = rows
        .first()
        .and_then(Value::as_object)
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    Sheet {
        name: name.into(),
        rows: rows
            .iter()
            .map(|r| headers.iter().map(|h| cell(&r[h])).collect())
            .collect(),
        headers,
    }
}

/// The returns POD register (Google Sheet POD_MASTER_SHEET_ID, tab PODS): its rows, DATE as a day where it reads as
/// one.
fn pod_sheet() -> Result<Sheet> {
    let id = ultron_core::config::required("POD_MASTER_SHEET_ID")?;
    let token = ultron_core::gauth::TokenSource::service(SHEETS_SCOPE)?.token()?;
    let wire: std::sync::Arc<dyn ultron_core::wire::Wire> = std::sync::Arc::new(ultron_core::wire::Live::new()?);
    let s = ultron_core::wire::Session::new(wire, std::time::Duration::from_secs(120));
    let r = s
        .get(&format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{id}/values/{POD_TAB}"
        ))
        .header("authorization", &format!("Bearer {token}"))
        .send()?;
    if !r.ok() {
        bail!(
            "Sheets API: HTTP {} {}",
            r.status,
            cut(&String::from_utf8_lossy(&r.body), 200)
        );
    }
    let body: Value = serde_json::from_slice(&r.body).context("Sheets API answer")?;
    let values: Vec<Vec<String>> = body["values"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            row.as_array()
                .into_iter()
                .flatten()
                .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_string))
                .collect()
        })
        .collect();
    let head: Vec<String> = values
        .first()
        .map(|h| h.iter().map(|x| x.trim().to_string()).collect())
        .unwrap_or_default();
    let date_col = head.iter().rposition(|h| h == "DATE");
    let rows: Vec<Vec<ultron_core::xlsx::Cell>> = values
        .iter()
        .skip(1)
        .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
        .map(|r| {
            head.iter()
                .enumerate()
                .map(|(i, _)| match r.get(i) {
                    None => ultron_core::xlsx::Cell::Empty,
                    Some(v) if Some(i) == date_col => match ajio_spf::as_date(&json!(v)) {
                        Some(d) => ultron_core::xlsx::Cell::Date(d),
                        None => ultron_core::xlsx::Cell::Text(v.clone()),
                    },
                    Some(v) => ultron_core::xlsx::Cell::Text(v.clone()),
                })
                .collect()
        })
        .collect();
    println!("Return PODs: {} rows", rows.len());
    Ok(Sheet {
        name: POD_TAB.into(),
        headers: head,
        rows,
    })
}

/// pipeline `fetch_all`: AJIO (reports from the 9 AM batch, the SPF tickets), the ERP, SRM and the POD register into
/// `work`/input; a source that fails is named in `errors` and the others still go.
fn fetch_all(drive: &Drive, today: NaiveDate, work: &Path, wait_minutes: i64) -> Fetched {
    let inp = work.join("input");
    let _ = std::fs::create_dir_all(inp.join("Manual Sheet"));
    let mut out = Fetched::default();
    let master = work.join(MASTER_NAME);
    let oldest = || steps::open_days(&master).and_then(|d| d.into_iter().min());
    let step = |name: &str, out_errors: &mut Vec<String>, f: &mut dyn FnMut() -> Result<()>| {
        let t0 = std::time::Instant::now();
        match f() {
            Ok(()) => println!("{name} done in {:.0}s", t0.elapsed().as_secs_f64()),
            Err(e) => {
                eprintln!("ERROR {name} failed: {e:#}");
                out_errors.push(format!("{name}: {e:#}"));
            }
        }
    };
    let mut errors = Vec::new();
    let (mut client, mut tickets, mut unread) = (None::<AjioClient>, None::<Vec<Value>>, None::<String>);
    step("AJIO", &mut errors, &mut || {
        let (user, password) = login_pair("AJIO_USERNAME", "AJIO_PASSWORD")?;
        let mut c = AjioClient::live(&user, &password)?;
        c.login()?;
        let client = client.insert(c);
        let spans = steps::input_log_spans(&work.join(DATA_NAME), &master).unwrap_or_default();
        let start = steps::rtv_start(today, &spans, num("RTV_REFRESH_DAYS", 90));
        saved_reports(drive, "returns", start, today, &inp, wait_minutes, &|a, b| {
            format!("{} to {}.xlsx", a.format("%Y-%m-%d"), b.format("%Y-%m-%d"))
        })?;
        let cn_from = steps::cn_start(today, oldest(), num("CN_DAYS", 120), num("CN_MAX_DAYS", 400));
        saved_reports(drive, "credit notes", cn_from, today, &inp, wait_minutes, &|a, b| {
            format!(
                "CreditNoteReports {} to {}.xlsx",
                a.format("%Y-%m-%d"),
                b.format("%Y-%m-%d")
            )
        })?;
        println!("AJIO: returns report from {start}, credit note report from {cn_from} (9 AM reports batch)");
        let listed = client.ticket_list(today - TimeDelta::days(num("TICKET_DAYS", 240)), today, 200)?;
        let ids = steps::spf_ids(&listed);
        let details = client.ticket_details(&ids)?;
        unread = steps::unread_error(&ids, &details);
        write_sheets(
            &inp.join("Tickets.xlsx"),
            &steps::ticket_sheets(&details, &client.seller_id),
            &Options::default(),
        )?;
        println!(
            "AJIO: {} tickets listed, {} SPF tickets read",
            listed.len(),
            details.len()
        );
        tickets = Some(details);
        Ok(())
    });
    if let Some(e) = unread.take() {
        // pipeline appends it inside the step, after the reports: a failure later in the step comes after it
        let at = errors
            .iter()
            .position(|x| x.starts_with("AJIO: "))
            .unwrap_or(errors.len());
        errors.insert(at, e);
    }
    step("ERP", &mut errors, &mut || {
        let mut erp = ultron_portals::erp::Erp::live()?;
        erp.login()?;
        let grn: Vec<Value> = erp.grn()?.into_iter().map(Value::Object).collect();
        let dispatch: Vec<Value> = erp
            .dispatch()?
            .into_iter()
            .filter(|r| {
                r.get("Order Portal Name")
                    .map(|v| match v {
                        Value::Null => String::new(),
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default()
                    .to_uppercase()
                    .contains("AJIO")
            })
            .map(Value::Object)
            .collect();
        let cell = |v: &Value| crate::run_myntra_spf::erp_cell(v);
        write_sheets(
            &inp.join("GR GRN Report.xlsx"),
            &[json_sheet("Sheet", &grn, &cell)],
            &Options::default(),
        )?;
        write_sheets(
            &inp.join("Dispatch.xlsx"),
            &[json_sheet("Sheet", &dispatch, &cell)],
            &Options::default(),
        )?;
        Ok(())
    });
    step("SRM", &mut errors, &mut || {
        let (user, password) = login_pair("SRM_USERNAME", "SRM_PASSWORD")?;
        let mut srm = ultron_portals::srm::Srm::live(&user, &password)?;
        srm.login()?;
        let start = steps::srm_start(today, oldest(), num("SRM_DAYS", 365), num("SRM_MAX_DAYS", 540));
        println!("SRM ledger from {start}");
        let rows = ultron_portals::srm::payment_rows(&srm.statement(start, today)?);
        write_sheets(
            &inp.join("PAYMENT.xlsx"),
            &[json_sheet("data", &rows, &steps::json_cell)],
            &Options::default(),
        )?;
        Ok(())
    });
    step("Return PODs", &mut errors, &mut || {
        let sheet = pod_sheet()?;
        write_sheets(&inp.join("RETURN PODS.xlsx"), &[sheet], &Options::default())?;
        Ok(())
    });
    out.client = client;
    out.tickets = tickets;
    out.errors = errors;
    out
}

/// pipeline `fetch_drive`: the master (editable unless `read_only`), its data file and the two registers kept on
/// Drive by id; the master's Drive file and the SPF CLAIMS folder.
fn fetch_drive<'a>(
    drive: &'a Drive,
    work: &Path,
    read_only: bool,
    errors: &mut Vec<String>,
) -> Result<(DriveFile<'a>, Option<DriveFolder<'a>>)> {
    let folder = agent_folder(drive, &[SPF_CLAIMS], false)?;
    let id = folder
        .as_ref()
        .map(DriveFolder::children)
        .transpose()?
        .and_then(|c| c.get(MASTER_NAME).and_then(|x| x["id"].as_str().map(str::to_string)))
        .ok_or_else(|| anyhow!("{MASTER_NAME} not found in Drive AGENT WORK/{SPF_CLAIMS}"))?;
    let mut master = DriveFile::new(drive, &id);
    master.download(&work.join(MASTER_NAME), !read_only)?;
    if let Some(f) = &folder
        && f.download(DATA_NAME, &work.join(DATA_NAME))?.is_none()
    {
        println!("{DATA_NAME} not on Drive yet: INPUT LOG / SPF BOT LOG read from the master once");
    }
    for (var, name) in LOOKUP_FILES {
        let fid = env(var, "");
        if fid.is_empty() {
            continue;
        }
        let dest = work.join("input").join("Manual Sheet").join(name);
        if let Err(e) = DriveFile::new(drive, &fid).download(&dest, false) {
            errors.push(format!("Drive {name}: {e:#}"));
        }
    }
    Ok((master, folder))
}

/// awb_tracker `track_all` on each courier's AWBs side by side (Python tracks on 8 threads; each courier keeps its
/// own spacing): one thread per courier, each with its own courier clients over Chrome's TLS.
fn track_by_courier(jobs: &[ultron_workings::ajio_tat::tracking::Job]) -> Result<Vec<ultron_workings::awb::Track>> {
    use ultron_workings::ajio_tat::tracking;
    let wire = ultron_core::wire::chrome()?;
    let config = tracking::project_config();
    let names = ultron_workings::couriers::Registry::new(
        &wire,
        &std::rc::Rc::new(ultron_workings::couriers::Clock::new(0.0, true)),
        config.clone(),
    );
    let mut groups: Vec<(&'static str, Vec<tracking::Job>)> = Vec::new();
    for j in jobs {
        let name = names.resolve_name(&j.partner, &j.awb).map_or("", |k| k.name());
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, g)) => g.push(j.clone()),
            None => groups.push((name, vec![j.clone()])),
        }
    }
    let out: std::sync::Mutex<Vec<ultron_workings::awb::Track>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for (_, group) in &groups {
            let (wire, config, out) = (wire.clone(), config.clone(), &out);
            scope.spawn(move || {
                let got = tracking::track_all(group, &wire, config);
                if let Ok(mut o) = out.lock() {
                    o.extend(got);
                }
            });
        }
    });
    Ok(out.into_inner().unwrap_or_default())
}

// ------------------------------------------------------------------------------------------------ build

fn build(work: &Path, today: NaiveDate) -> Result<String> {
    let mut engine = ultron_workings::ajio_engine::Engine::new(work, today);
    let done = engine.run();
    print!("{}", engine.log);
    done.map_err(|e| anyhow!("Master build stopped: {e:#}"))?;
    Ok(engine.log)
}

/// Copy a folder, each file's modified time kept (the master build orders reports by it).
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let e = e?;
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

fn files(root: &Path) -> Vec<String> {
    fn go(d: &Path, root: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                go(&p, root, out);
            } else if let Ok(r) = p.strip_prefix(root) {
                out.push(
                    r.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    go(root, root, &mut out);
    out.sort();
    out
}

// ------------------------------------------------------------------------------------------------ the run

/// What was posted so far (a failure afterwards still sends their list).
#[derive(Default)]
struct Done {
    raised: Vec<Value>,
    replies: Vec<Value>,
    actions: Option<PathBuf>,
    today: Option<NaiveDate>,
}

pub fn run(ctx: &Ctx) -> Result<u8> {
    if !env("SPF_MASTER_XLSX_PATH", "").is_empty() {
        println!("rust run ajio-spf: a local master (SPF_MASTER_XLSX_PATH) has no Rust run (Python runs it)");
        return Ok(2);
    }
    let mut done = Done::default();
    match body(ctx, &mut done) {
        Ok(code) => Ok(code),
        Err(e) => {
            // tickets or replies already posted are never lost: their list still goes out
            let posted = done
                .raised
                .iter()
                .chain(&done.replies)
                .any(|r| steps::posted(r) || r["result"].as_str() == Some("sent"));
            if posted
                && let (Some(path), Some(today)) = (&done.actions, done.today)
                && write_sheets(
                    path,
                    &steps::actions_sheets(&done.raised, &done.replies),
                    &Options::default(),
                )
                .is_ok()
                && let Err(inner) = ctx.send_file(
                    path,
                    &format!("AJIO SPF actions {} (run failed afterwards)", today.format("%d-%m-%Y")),
                )
            {
                eprintln!("ERROR Could not send the actions file: {inner:#}");
            }
            Err(e)
        }
    }
}

fn shadow_dir(ctx: &Ctx, bot: &str) -> Result<PathBuf> {
    Ok(ctx
        .dir
        .parent()
        .and_then(Path::parent)
        .context("output folder")?
        .join("shadow")
        .join(bot))
}

#[allow(clippy::too_many_lines)]
fn body(ctx: &Ctx, done: &mut Done) -> Result<u8> {
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    if ctx.rehearse && bundle.is_none() {
        bail!("no Python bundle (output/shadow/ajio-spf/bundle.json) to rehearse against");
    }
    let builds: Value = match &bundle {
        Some(_) => std::fs::read_to_string(shadow_dir(ctx, "ajio-master")?.join("bundle.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|b| b["builds"].clone())
            .context("no ajio-master bundle (output/shadow/ajio-master) to build on")?,
        None => Value::Null,
    };
    let dry = dry_run(ctx);
    let now = Local::now().naive_local();
    let today = match &bundle {
        Some(b) => b["today"]
            .as_str()
            .and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok())
            .context("the Python run recorded no day (it stopped before the claim rules)")?,
        None => now.date(),
    };
    done.today = Some(today);
    let out_dir = ctx
        .dir
        .parent()
        .and_then(Path::parent)
        .map(|o| o.join("ajio_spf"))
        .context("output")?;
    let tmp = std::env::temp_dir().join(format!("ajio_spf_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let work = tmp.join("work");
    std::fs::create_dir_all(work.join("input").join("Manual Sheet"))?;
    // a rehearsal fetches beside the work folder and builds on what the Python run fetched
    let fetch_into = if ctx.rehearse {
        tmp.join("fetched")
    } else {
        work.clone()
    };
    std::fs::create_dir_all(fetch_into.join("input").join("Manual Sheet"))?;

    // the folder the Python run's first build started from (the ajio-master shadow's copy)
    let start = match &bundle {
        Some(_) => Some(
            builds
                .get(0)
                .and_then(|x| x["in"].as_str())
                .map(PathBuf::from)
                .filter(|p| p.join(MASTER_NAME).exists())
                .context("the ajio-master bundle has no first build to start from")?,
        ),
        None => None,
    };
    let drive = Drive::connect()?;
    let mut errors: Vec<String> = Vec::new();
    let (mut master_file, data_folder) = fetch_drive(&drive, &fetch_into, ctx.rehearse, &mut errors)?;
    if let Some(start) = &start {
        // the windows are worked out from the master the Python run started with, not the one it uploaded
        for name in [MASTER_NAME, DATA_NAME] {
            let _ = std::fs::remove_file(fetch_into.join(name));
            if start.join(name).exists() {
                std::fs::copy(start.join(name), fetch_into.join(name))?;
            }
        }
    }
    let master = work.join(MASTER_NAME);
    let mut fetched = fetch_all(
        &drive,
        today,
        &fetch_into,
        if ctx.rehearse {
            0
        } else {
            num("REPORTS_WAIT_MINUTES", 30)
        },
    );
    errors.append(&mut fetched.errors);
    let client = fetched.client.take();
    let tickets = fetched.tickets.take().unwrap_or_default();
    if let Some(start) = &start {
        let inp = fetch_into.join("input");
        ctx.fact_private("inputs", json!(files(&inp)));
        ctx.fact("fetch_errors", json!(errors));
        let mut ids: Vec<String> = tickets
            .iter()
            .map(|t| ultron_workings::shadow_kit::py_str(&t["ticketId"]))
            .collect();
        ids.sort();
        ctx.fact_private("spf_tickets", json!(ids));
        let _ = std::fs::remove_dir_all(&work);
        copy_tree(start, &work)?;
    }
    let bot_log = steps::read_bot_log(&master);
    let mut log = build(&work, today)?;

    // OMSGuru: receipts and forward AWBs of the returns still open, then a second build
    let mut lookup_failed: HashSet<String> = HashSet::new();
    let oms = (|| -> Result<()> {
        let rows = steps::read_sheet(&master)?;
        let wanted = steps::oms_wanted(&rows.rows(), today, num("OMS_LOOKUP_DAYS", 180));
        let (found, failed): (Vec<(Value, Value)>, Vec<Value>) = match &bundle {
            Some(b) => {
                ctx.fact_private("/oms/wanted", json!(wanted));
                let Some(o) = b.get("oms").filter(|o| o.is_object()) else {
                    // the Python run's lookups failed before they were made: its error replayed
                    let theirs = b["errors_at_rules"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .find_map(|e| e.strip_prefix("OMSGuru: "))
                        .unwrap_or("not looked up in the Python run")
                        .to_string();
                    bail!("{theirs}");
                };
                (
                    o["found"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| (p[0].clone(), p[1].clone()))
                        .collect(),
                    o["failed"].as_array().cloned().unwrap_or_default(),
                )
            }
            None => {
                let oms = crate::run::omsguru()?;
                let lookup = ultron_portals::omsguru::returns::ReturnLookup::new(&oms);
                let (found, failed) = lookup.lookup_many(&wanted, |l, r| l.lookup(r));
                (
                    found
                        .into_iter()
                        .map(|(r, f)| (r, serde_json::to_value(f).unwrap_or(Value::Null)))
                        .collect(),
                    failed,
                )
            }
        };
        if failed.len() > 5usize.max(wanted.len() / 10) {
            bail!("{} of {} OMSGuru lookups failed", failed.len(), wanted.len());
        }
        lookup_failed = failed
            .iter()
            .map(|r| r["return_order"].as_str().unwrap_or("").to_string())
            .collect();
        let received: Vec<Value> = found
            .iter()
            .filter(|(_, res)| res["received_row"].is_object())
            .map(|(_, res)| res["received_row"].clone())
            .collect();
        if !received.is_empty() {
            write_sheets(
                &work
                    .join("input")
                    .join("Manual Sheet")
                    .join("AJIO RETURN SHEET OMS GURU - LIVE.xlsx"),
                &[steps::received_sheet(&received)],
                &Options::default(),
            )?;
        }
        let (awbs, statuses) = steps::oms_apply(&master, &found)?;
        println!(
            "OMSGuru: {awbs} forward AWBs and {statuses} return statuses written to the master, {} receipts",
            received.len()
        );
        if awbs + statuses + received.len() > 0 {
            log = build(&work, today)?;
        }
        Ok(())
    })();
    if let Err(e) = oms {
        eprintln!("ERROR OMSGuru failed: {e:#}");
        errors.push(format!("OMSGuru: {e:#}"));
    }

    // courier pickup of the returns not received
    let mut pickup: Value = Value::Null;
    let mut pickup_error: Value = Value::Null;
    let checked = (|| -> Result<Value> {
        let rows = steps::read_sheet(&master)?;
        let plan = steps::pickup_plan(&rows.rows(), today);
        println!(
            "Courier pickup: tracking {} AWBs; left out {:?}",
            plan.jobs.len(),
            plan.skipped
        );
        let results: HashMap<String, Tracked> = match &bundle {
            Some(b) => {
                let p = plan.to_json();
                ctx.fact_private("/pickup_plan/jobs", p["jobs"].clone());
                ctx.fact_private("/pickup_plan/stale", p["stale"].clone());
                ctx.fact("/pickup_plan/skipped", p["skipped"].clone());
                match b.get("pickup_results").and_then(Value::as_object) {
                    Some(r) => r.iter().map(|(k, v)| (k.clone(), Tracked::from_json(v))).collect(),
                    None => bail!(
                        "{}",
                        b["ctx"]["pickup_error"]
                            .as_str()
                            .unwrap_or("not tracked in the Python run")
                    ),
                }
            }
            None => {
                let jobs: Vec<ultron_workings::ajio_tat::tracking::Job> = plan
                    .jobs
                    .iter()
                    .map(|(a, p)| ultron_workings::ajio_tat::tracking::Job::new(a, Some(p)))
                    .collect();
                let started = std::time::Instant::now();
                let tracks = track_by_courier(&jobs)?;
                println!("Courier pickup: tracked in {:.0}s", started.elapsed().as_secs_f64());
                tracks.iter().map(|t| (t.awb.clone(), Tracked::of(t))).collect()
            }
        };
        let counts = steps::pickup_apply(&master, &results, &plan.stale)?;
        println!("Courier pickup: {counts:?}");
        Ok(steps::counts_json(&counts))
    })();
    match checked {
        Ok(c) => pickup = c,
        Err(e) => {
            let msg = format!("{e:#}");
            eprintln!("ERROR Courier pickup check failed: {msg}");
            pickup_error = json!(msg);
            errors.push(format!("Courier pickup check: {msg}"));
        }
    }

    // the claim rules
    let rows_all = steps::read_sheet(&master)?;
    let rows: Vec<Row> = rows_all.rows();
    let rules = Rules {
        dispute_after: num("DISPUTE_AFTER_DAYS", 6),
        dispute_max: num("DISPUTE_MAX_DAYS", 365),
        transit_after: num("TRANSIT_AFTER_DAYS", 60),
        transit_max: num("TRANSIT_MAX_DAYS", 90),
    };
    let act_dry = dry || !errors.is_empty();
    let mode = run_mode(
        ctx.opts.contains_key("master-only"),
        ctx.opts.contains_key("disputes"),
        today,
    );
    if mode == "disputes" && !ctx.opts.contains_key("disputes") {
        println!("Not a Wednesday or Saturday in India: delivery disputes only, no transit tickets or replies");
    }
    let cands = ajio_spf::candidates(&rows, today, rules, false);
    let ids = client.as_ref().map_or_else(AjioIds::default, |c| c.ids.clone());
    let email = env("AJIO_USERNAME", "");
    let payload = |ro: &Value, item: &Value, sub: &str, text: &str, pob: &str| {
        spf_payload(&ids, ro, item, sub, text, pob, &email)
    };
    let portal = client.as_ref().map(|c| Live { c, ctx });
    let portal_ref = portal.as_ref().map(|p| p as &dyn SpfPortal);
    let cap = num("MAX_RAISE_PER_RUN", 40).max(0) as usize;
    let (raised, replies): (Vec<Value>, Vec<Value>) = match &bundle {
        Some(b) => (
            b["raised_full"].as_array().cloned().unwrap_or_default(),
            b["replies_full"].as_array().cloned().unwrap_or_default(),
        ),
        None => match mode {
            "master" => (Vec::new(), Vec::new()),
            "disputes" => {
                let due: Vec<ajio_spf::Candidate> = cands_of(&rows, today, rules)
                    .into_iter()
                    .filter(|c| c.sub == ajio_spf::DISPUTE)
                    .collect();
                (
                    steps::raise_tickets(&due, &rows, portal_ref, act_dry, &lookup_failed, cap, &payload),
                    Vec::new(),
                )
            }
            _ => {
                let raised = steps::raise_tickets(&cands, &rows, portal_ref, act_dry, &lookup_failed, cap, &payload);
                done.raised = raised.clone();
                let replies = match &client {
                    None => Vec::new(),
                    Some(c) => {
                        let model = !env("GEMINI_API_KEY", "").is_empty();
                        let decide = |prompt: &str| -> Option<(Value, String)> {
                            let (text, by) = crate::run::model_reply(ctx, prompt, 1024)?;
                            match steps::read_answer(&text) {
                                Some(a) => Some((a, by)),
                                None => {
                                    eprintln!("WARNING the model gave an unreadable answer: {}", cut(&text, 200));
                                    None
                                }
                            }
                        };
                        let pause_s = num("GEMINI_PAUSE_SECONDS", 8).max(0) as u64;
                        let pause = || std::thread::sleep(std::time::Duration::from_secs(pause_s));
                        let comment = |tid: &str, text: &str| -> Result<()> {
                            ctx.outward();
                            c.comment(tid, text)?;
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            Ok(())
                        };
                        let f = steps::FollowUp {
                            seller_id: &c.seller_id,
                            now,
                            cap: num("MAX_REPLIES_PER_RUN", 30).max(0) as usize,
                            cooldown_hours: num("REPLY_COOLDOWN_HOURS", 24),
                            dry: act_dry,
                            template: crate::prompts::AJIO_SPF_REPLY,
                            decide: if model { Some(&decide) } else { None },
                            pause: &pause,
                            comment: &comment,
                        };
                        steps::follow_up(&rows, &tickets, &f)
                    }
                };
                (raised, replies)
            }
        },
    };
    done.raised = raised.clone();
    done.replies = replies.clone();
    let soon = ajio_spf::upcoming(&rows, today, rules);
    let manual = ajio_spf::candidates(&rows, today, rules, true);
    let as_json = |c: &[ajio_spf::Candidate]| Value::Array(c.iter().map(ajio_spf::Candidate::to_json).collect());
    ctx.fact("columns", json!(SHADOW_COLUMNS));
    ctx.fact_private("/rows", rows_all.table(&SHADOW_COLUMNS));
    ctx.fact("today", json!(today.format("%Y-%m-%d").to_string()));
    ctx.fact(
        "rules",
        json!([
            rules.dispute_after,
            rules.dispute_max,
            rules.transit_after,
            rules.transit_max
        ]),
    );
    ctx.fact("mode", json!(mode));
    ctx.fact("act_dry", json!(act_dry));
    ctx.fact("errors_at_rules", json!(errors));
    ctx.fact_private("candidates", as_json(&cands));
    ctx.fact_private(
        "descriptions",
        json!(cands.iter().map(|c| ajio_spf::describe(c, &rows)).collect::<Vec<_>>()),
    );
    ctx.fact_private("manual", as_json(&manual));
    ctx.fact("soon", json!(soon));

    steps::write_bot_log(&master, &bot_log, &raised, &replies, act_dry, today)?;

    // the master and data file back on Drive
    let mut upload_failed = false;
    if !ctx.no_upload {
        let up = (|| -> Result<()> {
            if ctx.holding() {
                println!("Not uploaded: {MASTER_NAME} (Drive: {SHOWN})");
                ctx.hold(json!({"kind": "drive", "name": MASTER_NAME, "folder": SHOWN}));
            } else {
                ctx.outward();
                master_file.upload(&master)?;
            }
            if let Some(f) = &data_folder
                && work.join(DATA_NAME).exists()
            {
                ctx.put_drive(f, &work.join(DATA_NAME), XLSX, SHOWN)?;
            }
            Ok(())
        })();
        if let Err(e) = up {
            eprintln!("ERROR Master upload failed: {e:#}");
            errors.push(format!("Master not saved to Drive: {e:#}"));
            upload_failed = true;
        }
    }
    let actions_dir = if ctx.rehearse { ctx.dir.clone() } else { out_dir.clone() };
    let actions = actions_dir.join(format!("SPF_ACTIONS_{}.xlsx", today.format("%Y-%m-%d")));
    done.actions = Some(actions.clone());
    write_sheets(&actions, &steps::actions_sheets(&raised, &replies), &Options::default())?;
    let drive_url = (!master_file.meta.is_null()).then(|| {
        master_file.meta["webViewLink"].as_str().map_or_else(
            || format!("https://drive.google.com/file/d/{}/view", master_file.file_id),
            str::to_string,
        )
    });
    let ctx_json = json!({"disputes_only": mode == "disputes", "master_only": mode == "master",
                          "pickup": if pickup.is_null() || pickup.as_object().is_some_and(serde_json::Map::is_empty) { Value::Null } else { pickup.clone() },
                          "pickup_error": pickup_error, "errors": errors, "drive_url": drive_url});
    let text = ajio_spf::summary(
        &rows,
        &SummaryInput {
            raised: &raised,
            replies: &replies,
            soon: &soon,
            ctx: &ctx_json,
            manual: &manual,
            dry: act_dry,
            today,
            dispute_max: rules.dispute_max,
        },
    );
    let open = ajio_spf::dashboard(&rows, today);
    let board = steps::dashboard_data(&open, &raised, &replies, &soon, &pickup, &errors, act_dry, today);
    let (rec_raised, rec_replies) = steps::recorded_actions(&raised, &replies);
    ctx.fact_private("/raised", rec_raised);
    ctx.fact("/replies", rec_replies);
    ctx.fact_private("ctx", ctx_json.clone());
    ctx.fact("text", json!(text));
    ctx.fact("/dashboard", open);

    if ctx.rehearse {
        compare_files(
            ctx,
            &shadow_dir(ctx, "ajio-spf")?.join("final"),
            &work,
            &out_dir,
            &actions,
            today,
        );
    } else {
        std::fs::create_dir_all(&out_dir)?;
        std::fs::write(out_dir.join("master_build.log"), &log)?;
    }
    ctx.send(&text)?;
    if !raised.is_empty() || !replies.is_empty() {
        ctx.send_file(&actions, &format!("AJIO SPF actions {}", today.format("%d-%m-%Y")))?;
    }
    ctx.publish("ajio_spf", &board);
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(u8::from(upload_failed))
}

fn cands_of(rows: &[Row], today: NaiveDate, rules: Rules) -> Vec<ajio_spf::Candidate> {
    ajio_spf::candidates(rows, today, rules, false)
}

/// The rehearsal's master, data file and actions file against the ones the Python run wrote, cell by cell.
fn compare_files(ctx: &Ctx, final_dir: &Path, work: &Path, out_dir: &Path, actions: &Path, today: NaiveDate) {
    let theirs_actions = out_dir.join(format!("SPF_ACTIONS_{}.xlsx", today.format("%Y-%m-%d")));
    for (label, theirs, mine) in [
        ("master", final_dir.join(MASTER_NAME), work.join(MASTER_NAME)),
        ("data file", final_dir.join(DATA_NAME), work.join(DATA_NAME)),
        ("actions file", theirs_actions, actions.to_path_buf()),
    ] {
        use ultron_workings::myntra_spf::book;
        match book::compare(&theirs, &mine) {
            Ok(c) => {
                let differ: u64 = c["sheets"]
                    .as_object()
                    .map(|s| s.values().filter_map(|x| x["differ"].as_u64()).sum())
                    .unwrap_or(0);
                println!(
                    "rehearsal ajio-spf {label} cells: {} ({differ} cells differ{})",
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
            Err(e) => println!("rehearsal ajio-spf {label} cells: not compared ({e:#})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_like_python() {
        let d = |m, dd| NaiveDate::from_ymd_opt(2026, m, dd).expect("a day");
        // 16 Dec 2026 is a Wednesday, 19 Dec a Saturday
        assert_eq!(run_mode(false, false, d(12, 16)), "full");
        assert_eq!(run_mode(false, false, d(12, 19)), "full");
        assert_eq!(run_mode(false, false, d(12, 20)), "disputes");
        assert_eq!(run_mode(false, true, d(12, 16)), "disputes");
        assert_eq!(run_mode(true, false, d(12, 16)), "master");
    }

    #[test]
    fn sheet_of_json_rows() {
        let rows = vec![json!({"b": 1, "a": "x"}), json!({"a": "y"})];
        let s = json_sheet("Sheet", &rows, &steps::json_cell);
        assert_eq!(s.headers, vec!["a", "b"]);
        assert_eq!(s.rows[1][1], ultron_core::xlsx::Cell::Empty);
    }

    #[test]
    fn dry_unless_switched_off() {
        let mut ctx = Ctx::for_test("ajio-spf", false);
        ctx.opts.insert("dry-run".into(), "0".into());
        assert!(!dry_run(&ctx));
        ctx.opts.insert("dry-run".into(), "1".into());
        assert!(dry_run(&ctx));
    }
}
