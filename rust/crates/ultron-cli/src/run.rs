//! `ultron run <bot>`: a working run whole in Rust (login, read, rules, Telegram), the production path of the bots
//! that scripts/github/engine.conf (or the repo variable RUST_ENGINE) puts on Rust (rust/docs/production.md).
//!
//! Exit codes: 0 done, 1 failed (Telegram told, like Python's run_bot), 2 this bot or these arguments have no Rust
//! run (nothing done), 3 failed before anything left for a portal or Telegram (nothing told: scripts/github/ci_run.sh
//! then runs the Python bot instead, so a Rust fault never costs a run).
//!
//! `--rehearse` runs the same steps with every outward step held back (no push, no Telegram, no upload): what it
//! would have sent goes to `<output>/rust-run/<bot>/rehearsal.json` and is compared with what the Python run of the
//! same job recorded (`<output>/shadow/<bot>/bundle.json`). That is how a bot proves itself before it moves.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Local, NaiveDate, TimeDelta};
use serde_json::{Map, Value, json};
use ultron_core::config::{csv_list, env, num};
use ultron_core::telegram::{Telegram, esc};
use ultron_core::xlsx::{Cell, Options, Sheet, write_sheets};
use ultron_portals::omsguru::Client;
use ultron_workings::{deadstock, failures, inv_push, labels, listings, mis, sla, stock_out, weekly};

/// The bots with a whole Rust run, with the title Python's run_bot gives them.
pub const BOTS: [(&str, &str); 24] = [
    ("inv-push", "OMSGuru inventory push"),
    ("stock", "Stock-out alert"),
    ("sla", "SLA warning"),
    ("listings", "Listing health"),
    ("labels", "Label check"),
    ("weekly", "Weekly review"),
    ("mis", "Monthly MIS"),
    ("deadstock", "Dead stock report"),
    ("evening", "Evening summary"),
    ("ready-stock-orders", "Ready stock orders"),
    ("stock-update", "Stock update"),
    ("erp-oms-return", "ERP to OMSGuru returns"),
    ("ajio-ads", "AJIO ads / TOT gap"),
    ("flipkart-calc", "Flipkart calculator"),
    ("morning", "Morning report"),
    ("myntra-payment", "Myntra monthly payment"),
    ("myntra-tat", "Myntra courier scorecard"),
    ("myntra-spf", "Myntra SPF master"),
    ("ajio-tat", "AJIO Dispatch TAT report"),
    ("returns", "Return analysis"),
    ("flipkart-tat", "Flipkart Dispatch TAT report"),
    ("flipkart-price", "Flipkart Final TP update"),
    ("flipkart-listing-file", "Flipkart listing file"),
    ("ajio-spf", "AJIO SPF run"),
];

/// The bots whose Python run_bot publishes the run on the dashboard (`key=`), with that key.
const DASHBOARD_KEYS: [(&str, &str); 8] = [
    ("stock-update", "stock-update"),
    ("ready-stock-orders", "ready-stock-orders"),
    ("ajio-ads", "ajio_ads"),
    ("myntra-payment", "myntra_payment"),
    ("myntra-spf", "myntra_spf"),
    ("ajio-tat", "ajio_tat"),
    ("returns", "returns"),
    ("ajio-spf", "ajio_spf"),
];

/// One run: what it may send, what it sent, what a rehearsal compares.
pub struct Ctx {
    pub bot: String,
    pub rehearse: bool,
    pub no_telegram: bool,
    pub dry_run: bool,
    /// `--no-upload` (ready-stock-orders): the workbook is written locally, not put on Drive.
    pub no_upload: bool,
    /// `--since YYYY-MM-DD` (ready-stock-orders): read orders from this day.
    pub since: Option<String>,
    /// `--limit N` (erp-oms-return: at most this many AWBs tried; flipkart-price: only the first N listings to
    /// change; 0: all).
    pub limit: usize,
    /// `--if-missing` (ajio-ads): nothing to do when this month's report is already on Drive.
    pub if_missing: bool,
    /// `--file PATH` (flipkart-calc, flipkart-price): the Final TP workbook instead of the newest one on Drive.
    pub file: Option<String>,
    /// `--today YYYY-MM-DD` (myntra-payment): report the month before this day.
    pub today: Option<String>,
    /// A bot's own options (ajio-tat: days, from, to, orders, no-sheet, tickets, tickets-dry; returns: month, request,
    /// fresh; flipkart-tat: days, from, to, no-drive; flipkart-price: part): the value, or "1" for a flag.
    /// fresh; ajio-spf: dry-run, master-only, disputes): the value, or "1" for a flag.
    pub opts: std::collections::BTreeMap<String, String>,
    pub dir: PathBuf,
    outward: AtomicBool,
    held: Mutex<Vec<Value>>,
    facts: Mutex<Map<String, Value>>,
    /// facts whose values name SKUs, orders or stock: the public log shows only their item counts
    private: Mutex<std::collections::HashSet<String>>,
}

impl Ctx {
    fn new(bot: &str, rehearse: bool, no_telegram: bool, dry_run: bool) -> Self {
        let out = std::env::var("ULTRON_OUTPUT").map_or_else(|_| PathBuf::from("output"), PathBuf::from);
        Self {
            bot: bot.into(),
            rehearse,
            no_telegram,
            dry_run,
            no_upload: false,
            since: None,
            limit: 0,
            if_missing: false,
            file: None,
            today: None,
            opts: std::collections::BTreeMap::new(),
            dir: out.join("rust-run").join(bot),
            outward: AtomicBool::new(false),
            held: Mutex::new(Vec::new()),
            facts: Mutex::new(Map::new()),
            private: Mutex::new(std::collections::HashSet::new()),
        }
    }

    /// Whether outward steps are held back (a rehearsal or --no-telegram).
    pub fn holding(&self) -> bool {
        self.rehearse || self.no_telegram
    }

    /// Mark that something is about to leave for a portal or a chat: from here a failure is told, not handed to Python.
    pub fn outward(&self) {
        self.outward.store(true, Ordering::SeqCst);
    }

    /// A value a rehearsal compares with the Python run's bundle (same key).
    pub fn fact(&self, key: &str, value: Value) {
        self.facts.lock().expect("facts").insert(key.into(), value);
    }

    /// [`Ctx::fact`] whose values name SKUs, orders or stock (a SKU -> pieces table): when it differs, the public
    /// log shows only how many items each side has.
    pub fn fact_private(&self, key: &str, value: Value) {
        self.private.lock().expect("private").insert(key.into());
        self.fact(key, value);
    }

    /// Notes an outward step held back (what a rehearsal would have sent).
    pub(crate) fn hold(&self, v: Value) {
        self.held.lock().expect("held").push(v);
    }

    /// A rehearsal's context for a unit test (its output under the temp folder).
    #[cfg(test)]
    pub(crate) fn for_test(bot: &str, rehearse: bool) -> Self {
        let mut c = Self::new(bot, rehearse, false, false);
        c.dir = std::env::temp_dir().join(format!("ultron-run-test-{}-{bot}", std::process::id()));
        c
    }

    /// The facts noted so far (unit tests).
    #[cfg(test)]
    pub(crate) fn facts_for_test(&self) -> Map<String, Value> {
        self.facts.lock().expect("facts").clone()
    }

    /// Send a Telegram message (Python `telegram.send`); held back in a rehearsal or with --no-telegram.
    pub fn send(&self, text: &str) -> Result<bool> {
        if self.holding() {
            println!("{text}");
            self.hold(json!({"kind": "message", "text": text}));
            return Ok(true);
        }
        self.outward();
        Telegram::from_env()?.send(text)
    }

    /// Send a file (Python `telegram.send_document`); held back like [`Ctx::send`].
    pub fn send_file(&self, path: &Path, caption: &str) -> Result<bool> {
        if self.holding() {
            println!("[Excel: {}]", path.display());
            self.hold(
                json!({"kind": "file", "name": path.file_name().map(|n| n.to_string_lossy()), "caption": caption}),
            );
            return Ok(true);
        }
        self.outward();
        Telegram::from_env()?.send_file(path, caption)
    }

    /// Put a file on Drive under its own name (Python `DriveFolder.put`); held back like [`Ctx::send`], and with
    /// --no-upload. `shown` names the folder in the log (a path, never an id). The file's Drive id when it was put.
    pub fn put_drive(
        &self,
        folder: &ultron_core::drive::DriveFolder<'_>,
        path: &Path,
        mime: &str,
        shown: &str,
    ) -> Result<Option<String>> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if self.holding() || self.no_upload {
            println!("Not uploaded: {} (Drive: {shown})", path.display());
            self.hold(json!({"kind": "drive", "name": name, "folder": shown}));
            return Ok(None);
        }
        self.outward();
        Ok(Some(folder.put(path, mime)?))
    }

    /// Post a bot's numbers to the dashboard (Python `dashboard.publish`); held back in a rehearsal only (Python
    /// publishes with --no-telegram and --no-upload too). Never fails a run.
    pub fn publish(&self, key: &str, data: &Value) -> bool {
        if self.rehearse {
            self.hold(json!({"kind": "dashboard", "key": key, "data": data}));
            return false;
        }
        self.outward();
        let wire: std::sync::Arc<dyn ultron_core::wire::Wire> = match ultron_core::wire::Live::new() {
            Ok(w) => std::sync::Arc::new(w),
            Err(e) => {
                eprintln!("WARNING Dashboard push {key} failed: {e:#}");
                return false;
            }
        };
        ultron_portals::services::publish(
            &wire,
            &ultron_portals::services::Worker::from_env(),
            key,
            data,
            Local::now().naive_local(),
        )
    }
}

impl Ctx {
    /// Saves the cookies the Myntra partner portal renewed on the worker (Python `mp.save_to_worker` /
    /// `clients.myntra_done`), so the login stays alive for the next run; held back in a rehearsal (the Python run
    /// has saved its own). Not an outward step: a run that fails after it still hands over to Python.
    pub fn keep_myntra_session(&self, portal: &ultron_portals::myntra_portal::MyntraPortal, account: &str) -> bool {
        let cookies = portal.cookies();
        if self.rehearse {
            self.hold(json!({"kind": "myntra-session", "account": account, "cookies": cookies.len()}));
            return false;
        }
        let wire: std::sync::Arc<dyn ultron_core::wire::Wire> = match ultron_core::wire::Live::new() {
            Ok(w) => std::sync::Arc::new(w),
            Err(e) => {
                eprintln!("WARNING Renewed Myntra session not saved: {e:#}");
                return false;
            }
        };
        ultron_portals::services::myntra_session_save(
            &wire,
            &ultron_portals::services::Worker::from_env(),
            &cookies,
            account,
            Local::now().naive_local(),
        )
    }
}

/// workings/core/clients.py `myntra`: the account's partner portal on the login saved on the worker (read with the
/// dashboard token), checked; SessionExpired when there is none or it no longer works. The portal goes through
/// Chrome's TLS (`MyntraPortal::live`), the worker through the plain wire.
pub(crate) fn myntra_portal(
    account: &str,
) -> std::result::Result<ultron_portals::myntra_portal::MyntraPortal, ultron_portals::myntra_portal::PortalError> {
    use ultron_portals::myntra_portal::{self as mp, MyntraPortal, PortalError};
    let plain: std::sync::Arc<dyn ultron_core::wire::Wire> = std::sync::Arc::new(ultron_core::wire::Live::new()?);
    let text =
        ultron_portals::services::myntra_session_read(&plain, &ultron_portals::services::Worker::from_env(), account);
    if text.is_empty() {
        return Err(PortalError::SessionExpired(format!(
            "no {account} session saved (python scripts/myntra/myntra_session.py {account})"
        )));
    }
    let portal = MyntraPortal::live(&mp::parse_session(&text, mp::ist())?)?;
    portal.check()?;
    Ok(portal)
}

/// Python's `failure_message`: which work failed, the known cause and what to do, then the error.
fn failure_message(title: &str, error: &str) -> String {
    let mut lines = vec![
        format!("❌ <b>{} failed</b>", esc(title)),
        format!("<i>{} · Rust</i>", esc(&env("RUN_MODE", "local"))),
        String::new(),
    ];
    if let Some(c) = failures::explain(error) {
        lines.push(format!("🔍 Cause: {}", esc(&c.cause)));
        lines.push(format!("👉 Do: {}", esc(&c.todo)));
        lines.push(String::new());
    }
    lines.push(format!(
        "<code>{}</code>",
        esc(&error.chars().take(1500).collect::<String>())
    ));
    lines.join("\n")
}

/// `ultron run <bot> [--rehearse] [--no-telegram] [--dry-run]`.
pub fn main(args: &[String]) -> ExitCode {
    let Some(bot) = args.first() else {
        eprintln!("usage: ultron run <bot> [--rehearse] [--no-telegram] [--dry-run]");
        return ExitCode::from(2);
    };
    let Some((_, title)) = BOTS.iter().find(|(b, _)| b == bot) else {
        println!("rust run {bot}: no whole Rust run for this bot yet (Python runs it)");
        return ExitCode::from(2);
    };
    let (mut rehearse, mut no_telegram, mut dry_run) = (false, false, false);
    // --day: mis and morning
    let mut mis_day: Option<String> = None;
    let mut no_comment = false;
    let mut today: Option<String> = None;
    let (mut no_upload, mut since, mut limit, mut if_missing, mut file) =
        (false, None::<String>, 0usize, false, None::<String>);
    // the writers: --no-telegram there prints the text but still changes OMSGuru and Drive in Python, while Ctx holds
    // every outward step with it, so Python runs it
    let writer = [
        "stock-update",
        "erp-oms-return",
        "myntra-spf",
        "ajio-tat",
        "returns",
        "flipkart-tat",
        "flipkart-price",
        "flipkart-listing-file",
        "ajio-spf",
    ]
    .contains(&bot.as_str());
    let mut opts: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut rest = args[1..].iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--day" if matches!(bot.as_str(), "mis" | "morning") => mis_day = rest.next().cloned(),
            "--no-comment" if *bot == "morning" => no_comment = true,
            "--since" if *bot == "ready-stock-orders" => since = rest.next().cloned(),
            "--no-upload"
                if matches!(
                    bot.as_str(),
                    "ready-stock-orders"
                        | "erp-oms-return"
                        | "ajio-ads"
                        | "flipkart-calc"
                        | "myntra-spf"
                        | "flipkart-price"
                        | "flipkart-listing-file"
                        | "ajio-spf"
                ) =>
            {
                no_upload = true
            }
            "--file" if matches!(bot.as_str(), "flipkart-calc" | "flipkart-price") => file = rest.next().cloned(),
            "--today" if *bot == "myntra-payment" => today = rest.next().cloned(),
            "--if-missing" if *bot == "ajio-ads" => if_missing = true,
            "--days" | "--from" | "--to" | "--orders" if *bot == "ajio-tat" => match rest.next() {
                Some(v) => {
                    opts.insert(a.trim_start_matches('-').to_string(), v.clone());
                }
                None => {
                    println!("rust run {bot}: {a} needs a value (Python runs it)");
                    return ExitCode::from(2);
                }
            },
            "--days" | "--from" | "--to" if *bot == "flipkart-tat" => match rest.next() {
                Some(v) => {
                    opts.insert(a.trim_start_matches('-').to_string(), v.clone());
                }
                None => {
                    println!("rust run {bot}: {a} needs a value (Python runs it)");
                    return ExitCode::from(2);
                }
            },
            "--no-drive" if *bot == "flipkart-tat" => {
                opts.insert("no-drive".into(), "1".into());
            }
            "--part" if *bot == "flipkart-price" => match rest.next() {
                Some(v) => {
                    opts.insert("part".into(), v.clone());
                }
                None => {
                    println!("rust run {bot}: --part needs I/N (Python runs it)");
                    return ExitCode::from(2);
                }
            },
            "--no-sheet" | "--tickets" | "--tickets-dry" if *bot == "ajio-tat" => {
                opts.insert(a.trim_start_matches('-').to_string(), "1".into());
            }
            "--month" if *bot == "returns" => match rest.next() {
                Some(v) => {
                    opts.insert("month".into(), v.clone());
                }
                None => {
                    println!("rust run {bot}: --month needs a value (Python runs it)");
                    return ExitCode::from(2);
                }
            },
            "--master-only" | "--disputes" if *bot == "ajio-spf" => {
                opts.insert(a.trim_start_matches('-').to_string(), "1".into());
            }
            "--dry-run" if *bot == "ajio-spf" => match rest.next().map(String::as_str) {
                Some(v @ ("0" | "1")) => {
                    opts.insert("dry-run".into(), v.into());
                }
                _ => {
                    println!("rust run {bot}: --dry-run needs 0 or 1 (Python runs it)");
                    return ExitCode::from(2);
                }
            },
            "--request" | "--fresh" if *bot == "returns" => {
                opts.insert(a.trim_start_matches('-').to_string(), "1".into());
            }
            "--limit" if matches!(bot.as_str(), "erp-oms-return" | "flipkart-price") => {
                match rest.next().map(|n| n.parse::<usize>()) {
                    Some(Ok(n)) => limit = n,
                    _ => {
                        println!("rust run {bot}: --limit needs a whole number (Python runs it)");
                        return ExitCode::from(2);
                    }
                }
            }
            "--rehearse" => rehearse = true,
            "--no-telegram" if !writer => no_telegram = true,
            "--dry-run" if ["inv-push", "stock-update", "erp-oms-return", "flipkart-price"].contains(&bot.as_str()) => {
                dry_run = true
            }
            other => {
                println!("rust run {bot}: argument {other} has no Rust run yet (Python runs it)");
                return ExitCode::from(2);
            }
        }
    }
    let root = ultron_core::config::project_root();
    ultron_core::config::load_dotenv(&root);
    let mut ctx = Ctx::new(bot, rehearse, no_telegram, dry_run);
    ctx.no_upload = no_upload;
    ctx.if_missing = if_missing;
    ctx.file = file.filter(|f| !f.trim().is_empty());
    ctx.today = today.filter(|t| !t.trim().is_empty());
    ctx.since = since.filter(|s| !s.trim().is_empty());
    ctx.limit = limit;
    ctx.opts = opts;
    let started = Local::now().naive_local();
    println!(
        "rust run {bot}{}: started {}",
        if rehearse { " (rehearsal: nothing sent)" } else { "" },
        Local::now().format("%Y-%m-%d %H:%M:%S")
    );
    let result = match bot.as_str() {
        "inv-push" => run_inv_push(&ctx),
        "stock" => run_stock(&ctx),
        "sla" => run_sla(&ctx),
        "listings" => run_listings(&ctx),
        "labels" => run_labels(&ctx),
        "weekly" => run_weekly(&ctx),
        "mis" => run_mis(&ctx, mis_day.as_deref()),
        "deadstock" => run_deadstock(&ctx),
        "evening" => crate::run_evening::run(&ctx),
        "ready-stock-orders" => crate::run_ready_stock::run(&ctx),
        "stock-update" => crate::run_stock_update::run(&ctx),
        "erp-oms-return" => crate::run_erp_oms_return::run(&ctx),
        "ajio-ads" => crate::run_ajio_ads::run(&ctx),
        "flipkart-calc" => crate::run_flipkart_calc::run(&ctx),
        "morning" => crate::run_morning::run(&ctx, mis_day.as_deref(), no_comment),
        "myntra-payment" => crate::run_myntra_payment::run(&ctx),
        "myntra-tat" => crate::run_myntra_tat::run(&ctx),
        "myntra-spf" => crate::run_myntra_spf::run(&ctx),
        "ajio-tat" => crate::run_ajio_tat::run(&ctx),
        "returns" => crate::run_returns::run(&ctx),
        "flipkart-tat" => crate::run_flipkart_tat::run(&ctx),
        "flipkart-price" => crate::run_flipkart_price::run(&ctx),
        "flipkart-listing-file" => crate::run_flipkart_listing::run(&ctx),
        "ajio-spf" => crate::run_ajio_spf::run(&ctx),
        _ => Err(anyhow!("no Rust run for {bot}")),
    };
    let error = result.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
    let code = match result {
        Ok(code) => code,
        Err(e) => {
            let error = format!("{e:#}");
            eprintln!("ERROR {title} failed: {error}");
            if ctx.rehearse {
                println!("rehearsal {bot}: stopped before comparing ({})", error_kind(&error));
                1
            } else if !ctx.outward.load(Ordering::SeqCst) {
                println!("rust run {bot}: stopped before anything was sent; the Python bot runs instead");
                3
            } else {
                let msg = failure_message(title, &error);
                if ctx.no_telegram {
                    println!("{msg}");
                } else if let Err(e) = Telegram::from_env().and_then(|t| t.send(&msg)) {
                    eprintln!("ERROR the failure message was not sent: {e:#}");
                }
                1
            }
        }
    };
    if ctx.rehearse
        && let Err(e) = rehearsal_report(&ctx)
    {
        eprintln!("WARNING rehearsal compare not made: {e:#}");
    }
    if !ctx.rehearse
        && !matches!(code, 2 | 3)
        && let Some((_, key)) = DASHBOARD_KEYS.iter().find(|(b, _)| b == bot)
    {
        publish_run(key, code, &error, started, &args[1..]);
    }
    println!("rust run {bot} finished with exit code {code}");
    ExitCode::from(code)
}

/// run_bot's dashboard push of a keyed bot (Python `dashboard.publish(f"run_{key}", ...)`): whether it went, the
/// error, the mode, when it started, how long it took and its arguments. Never fails the run.
fn publish_run(key: &str, code: u8, error: &str, started: chrono::NaiveDateTime, args: &[String]) {
    let wire: std::sync::Arc<dyn ultron_core::wire::Wire> = match ultron_core::wire::Live::new() {
        Ok(w) => std::sync::Arc::new(w),
        Err(e) => {
            eprintln!("WARNING Dashboard push run_{key} not made: {e:#}");
            return;
        }
    };
    let now = Local::now().naive_local();
    let minutes = ((now - started).num_milliseconds() as f64 / 60_000.0 * 10.0).round() / 10.0;
    let data = json!({
        "ok": code == 0 && error.is_empty(),
        "error": error.chars().take(500).collect::<String>(),
        "mode": env("RUN_MODE", "local"),
        "started_at": started.format("%Y-%m-%dT%H:%M:%S").to_string(),
        "minutes": minutes,
        "args": args.join(" "),
    });
    let worker = ultron_portals::services::Worker::from_env();
    ultron_portals::services::publish(&wire, &worker, &format!("run_{key}"), &data, now);
}

/// A recorded value by its key; a key with dots reaches into the value (`result.text`: the bundle's
/// `result` -> `text`), for a run that compares the parts of a value one by one.
fn recorded<'a>(bundle: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(v) = bundle.get(key) {
        return Some(v);
    }
    key.split('.').try_fold(bundle, |v, k| v.get(k))
}

/// Writes what the rehearsal held back and compares its facts with the Python run's bundle; counts only on stdout.
fn rehearsal_report(ctx: &Ctx) -> Result<()> {
    std::fs::create_dir_all(&ctx.dir)?;
    let facts = ctx.facts.lock().expect("facts").clone();
    let held = ctx.held.lock().expect("held").clone();
    let private = ctx.private.lock().expect("private").clone();
    let bundle_path = bundle_path(ctx).context("output folder")?;
    let bundle: Option<Value> = std::fs::read_to_string(&bundle_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let mut checks = Vec::new();
    let mut differ = 0;
    if let Some(b) = &bundle {
        for (key, mine) in &facts {
            // a key starting with "/" is a part of one recorded value (a JSON pointer), compared by value: a number
            // the same whether Python held it as an int or a float
            let pointer = key.starts_with('/');
            let Some(theirs) = (if pointer { b.pointer(key) } else { recorded(b, key) }) else {
                continue;
            };
            let same = if pointer {
                same_by_value(theirs, mine)
            } else {
                theirs == mine
            };
            if !same {
                differ += 1;
            }
            checks.push(json!({"check": key, "same": same, "python": theirs, "rust": mine}));
        }
    }
    let out = json!({"bot": ctx.bot, "held": held, "facts": facts, "checks": checks});
    std::fs::write(ctx.dir.join("rehearsal.json"), serde_json::to_string_pretty(&out)?)?;
    if bundle.is_none() {
        println!("rehearsal {}: no Python bundle to compare with", ctx.bot);
    } else {
        for c in &checks {
            let same = c["same"] == true;
            let key = c["check"].as_str().unwrap_or("");
            let detail = if same {
                String::new()
            } else if private.contains(key) {
                count_detail(&c["python"], &c["rust"])
            } else {
                public_detail(&c["python"], &c["rust"])
            };
            println!(
                "rehearsal {} {}: {}{detail}",
                ctx.bot,
                c["check"].as_str().unwrap_or(""),
                if same { "same" } else { "differs" }
            );
        }
        println!(
            "rehearsal {}: {} checks, {differ} differ (details in the run's encrypted output, rust-run/{}/rehearsal.json)",
            ctx.bot,
            checks.len(),
            ctx.bot
        );
    }
    Ok(())
}

/// What the public log says about a private fact that differs: how many items (or lines) each side has.
fn count_detail(python: &Value, rust: &Value) -> String {
    let size = |v: &Value| match v {
        Value::Array(a) => Some(a.len()),
        Value::Object(o) => Some(o.len()),
        Value::String(s) => Some(s.lines().count()),
        _ => None,
    };
    match (size(python), size(rust)) {
        (Some(a), Some(b)) => format!(
            " (python {a} items, rust {b} items{}{})",
            rows_detail(python, rust),
            keys_detail(python, rust)
        ),
        _ => String::new(),
    }
}

/// For two lists of rows (objects with column names) of one length: how many rows differ, whether only the order
/// does, and per column how many rows differ with the kinds of value on each side. Column names and kinds only, never
/// a value.
/// For two objects: how many keys only one side has, and how many shared keys hold another value (counts only).
fn keys_detail(python: &Value, rust: &Value) -> String {
    let (Value::Object(a), Value::Object(b)) = (python, rust) else {
        return String::new();
    };
    let only_python = a.keys().filter(|k| !b.contains_key(*k)).count();
    let only_rust = b.keys().filter(|k| !a.contains_key(*k)).count();
    let changed = a.iter().filter(|(k, v)| b.get(*k).is_some_and(|w| w != *v)).count();
    format!(", {only_python} keys only in python, {only_rust} only in rust, {changed} with another value")
}

fn rows_detail(python: &Value, rust: &Value) -> String {
    let (Value::Array(a), Value::Array(b)) = (python, rust) else {
        return String::new();
    };
    if a.len() != b.len() || !(a.iter().chain(b).all(Value::is_object) || a.iter().chain(b).all(Value::is_array)) {
        return String::new();
    }
    let differ = a.iter().zip(b).filter(|(x, y)| x != y).count();
    if differ == 0 {
        return String::new();
    }
    let sorted = |v: &Vec<Value>| {
        let mut t: Vec<String> = v.iter().map(Value::to_string).collect();
        t.sort();
        t
    };
    let (sa, sb) = (sorted(a), sorted(b));
    if sa == sb {
        return format!(", {differ} differ in place, the same rows in another order");
    }
    // rows only on one side (a multiset difference): one changed row shifts every row after it in place
    let mut only = (0usize, 0usize);
    let (mut i, mut j) = (0, 0);
    while i < sa.len() || j < sb.len() {
        if j >= sb.len() || (i < sa.len() && sa[i] < sb[j]) {
            only.0 += 1;
            i += 1;
        } else if i >= sa.len() || sb[j] < sa[i] {
            only.1 += 1;
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    let kind = |v: Option<&Value>| match v {
        None => "missing",
        Some(Value::Null) => "none",
        Some(Value::Bool(_)) => "bool",
        Some(Value::Number(n)) if n.is_f64() => "float",
        Some(Value::Number(_)) => "int",
        Some(Value::String(t)) if t.is_empty() => "empty text",
        Some(Value::String(_)) => "text",
        Some(Value::Array(_)) => "list",
        Some(Value::Object(_)) => "object",
    };
    let mut cols: std::collections::BTreeMap<String, (usize, std::collections::BTreeSet<String>)> =
        std::collections::BTreeMap::new();
    for (x, y) in a.iter().zip(b) {
        // a row as a list of cells: its columns by position, from 1
        let by_place = |v: &Value| -> Option<serde_json::Map<String, Value>> {
            match v {
                Value::Object(o) => Some(o.clone()),
                Value::Array(cells) => Some(
                    cells
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (format!("column {}", i + 1), c.clone()))
                        .collect(),
                ),
                _ => None,
            }
        };
        let (Some(x), Some(y)) = (by_place(x), by_place(y)) else {
            continue;
        };
        let keys: std::collections::BTreeSet<String> = x.keys().chain(y.keys()).cloned().collect();
        for k in keys {
            let (p, r) = (x.get(&k), y.get(&k));
            if p != r {
                let e = cols.entry(k.clone()).or_default();
                e.0 += 1;
                e.1.insert(format!("{}/{}", kind(p), kind(r)));
            }
        }
    }
    let first = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(0) + 1;
    let per: Vec<String> = cols
        .iter()
        .map(|(k, (n, kinds))| {
            format!(
                "{k} {n} (python/rust {})",
                kinds.iter().cloned().collect::<Vec<_>>().join(", ")
            )
        })
        .collect();
    format!(
        ", {differ} differ in place, first at item {first}; {} rows only in python, {} only in rust; columns: {}",
        only.0,
        only.1,
        per.join("; ")
    )
}

/// Two values the same, a number by its value (Python's 0 and 0.0 alike).
fn same_by_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_by_value(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| same_by_value(p, q)))
        }
        _ => a == b,
    }
}

/// What the public log may say about a difference: counts and numbers only, never a cell, order or error text.
fn public_detail(python: &Value, rust: &Value) -> String {
    match (python, rust) {
        (Value::Object(a), Value::Object(b)) if a.values().chain(b.values()).all(Value::is_number) => {
            format!(" (python {python}, rust {rust})")
        }
        (Value::String(a), Value::String(b)) => {
            let (la, lb): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
            let first = la
                .iter()
                .zip(&lb)
                .position(|(x, y)| x != y)
                .unwrap_or(la.len().min(lb.len()));
            let differ = la.iter().zip(&lb).filter(|(x, y)| x != y).count() + la.len().abs_diff(lb.len());
            format!(
                " (python {} lines, rust {} lines, {differ} differ, first at line {})",
                la.len(),
                lb.len(),
                first + 1
            )
        }
        (Value::Array(a), Value::Array(b)) => {
            // notes: only who each is about (the part before ':'), e.g. "Myntra MAIN"
            let who = |v: &Vec<Value>| {
                v.iter()
                    .map(|x| x.as_str().and_then(|t| t.split(':').next()).unwrap_or("?").to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if a.iter().chain(b).all(Value::is_string) {
                format!(" (python {} [{}], rust {} [{}])", a.len(), who(a), b.len(), who(b))
            } else {
                format!(" (python {} items, rust {} items)", a.len(), b.len())
            }
        }
        _ => String::new(),
    }
}

pub(crate) fn omsguru() -> Result<Client> {
    let client = Client::from_env().context("OMSGuru")?;
    client.login().context("OMSGuru login")?;
    Ok(client)
}

/// workings/inv_push/pipeline.py: Push Inventory on every channel with inventory sync on, then one summary.
fn run_inv_push(ctx: &Ctx) -> Result<u8> {
    let client = omsguru()?;
    let skip = csv_list("INV_PUSH_SKIP", "");
    let every: Vec<inv_push::Channel> = client
        .channels(false)?
        .into_iter()
        .map(|c| inv_push::Channel {
            id: c.id,
            channel: c.channel,
            name: c.name,
            sync: c.inventory_sync,
        })
        .collect();
    let picked = inv_push::picked(&every, &skip);
    ctx.fact(
        "picked",
        json!(picked.iter().map(|c| c.id.as_str()).collect::<Vec<_>>()),
    );
    if picked.is_empty() {
        bail!("No OMSGuru channel with inventory sync on found (Channel > List Channels)");
    }
    println!(
        "Pushing inventory on {} channels: {}",
        picked.len(),
        picked
            .iter()
            .map(|c| format!("{} ({})", c.channel, c.id))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if ctx.dry_run {
        println!("dry run: nothing pushed");
        return Ok(0);
    }
    if ctx.rehearse {
        println!("rehearsal: nothing pushed");
        return Ok(0);
    }
    let mut outcomes = Vec::new();
    for c in &picked {
        ctx.outward();
        let label = format!("{} ({})", c.channel, if c.name.is_empty() { &c.id } else { &c.name });
        match client.push_inventory(&c.id) {
            Ok(m) => {
                println!("{label}: {}", if m.is_empty() { "pushed" } else { m.as_str() });
                outcomes.push(None);
            }
            Err(e) => {
                eprintln!("ERROR {label}: push failed: {e}");
                outcomes.push(Some(e.to_string()));
            }
        }
    }
    let failed = outcomes.iter().filter(|o| o.is_some()).count();
    let text = inv_push::summary(&picked, &outcomes);
    ctx.fact("text", json!(text));
    ctx.send(&text)?;
    Ok(u8::from(failed > 0))
}

/// Where the Python run of the same job left its bundle: `<output>/shadow/<bot>/bundle.json`, for AJIO TAT its own
/// recorder's `<output>/ajio_tat/shadow/bundle.json` (rust/docs/ajio-tat.md).
fn bundle_path(ctx: &Ctx) -> Option<PathBuf> {
    let out = ctx.dir.parent()?.parent()?;
    Some(if ctx.bot == "ajio-tat" {
        out.join("ajio_tat").join("shadow").join("bundle.json")
    } else {
        out.join("shadow").join(&ctx.bot).join("bundle.json")
    })
}

/// The Python run's bundle of the same job (see [`bundle_path`]), read by a rehearsal.
pub(crate) fn python_bundle(ctx: &Ctx) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(bundle_path(ctx)?).ok()?).ok()
}

/// core/config.py `channel_line` from agent.toml [channels] (strip_prefix, names).
pub fn channel_names() -> Result<listings::Names> {
    let path = ultron_core::config::project_root().join("agent.toml");
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let cfg: toml::Table = toml::from_str(&text).context("agent.toml")?;
    let ch = cfg.get("channels").and_then(|v| v.as_table());
    Ok(listings::Names {
        strip_prefix: ch
            .and_then(|c| c.get("strip_prefix"))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default(),
        names: ch
            .and_then(|c| c.get("names"))
            .and_then(|v| v.as_table())
            .map(|t| {
                t.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The run's clock: a rehearsal takes the Python run's (`now` of its bundle), so the same lines fall in the same
/// windows; otherwise now.
pub(crate) fn run_clock(ctx: &Ctx) -> chrono::NaiveDateTime {
    ctx.rehearse
        .then(|| python_bundle(ctx))
        .flatten()
        .and_then(|b| b["now"].as_str().and_then(ultron_workings::shadow_kit::parse_time))
        .unwrap_or_else(|| Local::now().naive_local())
}

/// workings/listings/pipeline.py: OMSGuru's channel listings against its stock (channels with inventory sync on).
fn run_listings(ctx: &Ctx) -> Result<u8> {
    let now = run_clock(ctx);
    let days = num("LISTING_FAIL_DAYS", 7);
    let client = omsguru()?;
    let active: std::collections::HashSet<String> = client
        .channels(false)?
        .into_iter()
        .filter(|c| c.inventory_sync)
        .map(|c| c.id)
        .collect();
    let warehouses = client.warehouse_ids()?;
    let mut tables = Vec::new();
    if warehouses.is_empty() {
        tables.push(csv_table(&client.export_inventory()?));
    }
    for wh in &warehouses {
        client.set_warehouse(wh)?;
        tables.push(csv_table(&client.export_inventory()?));
    }
    let csvs = tables.iter().map(listings::Csv::of).collect::<Result<Vec<_>>>()?;
    let stock = listings::stock_of(&csvs)?;
    if let Some(first) = warehouses.first() {
        client.set_warehouse(first)?; // the listing pages show the current warehouse's listings
    }
    let export = csv_table(&client.export_listings()?);
    let names = channel_names()?;
    let table = listings::table_of(&listings::Csv::of(&export)?, &names)?;
    if table.is_empty() {
        bail!("The channel listing export came back empty");
    }
    let res = listings::check(&table, &stock, &active, now - TimeDelta::days(days))?;
    let failed_tab: Vec<listings::FailedRow> = client
        .failed_listings()?
        .into_iter()
        .map(|f| listings::FailedRow {
            channel: f.get("channel").cloned().unwrap_or_default(),
            sku: f.get("sku").cloned().unwrap_or_default(),
            failure: f.get("failure").cloned().unwrap_or_default(),
        })
        .collect();
    let unmanaged = i64::try_from(client.unmanaged_count()?)?;
    println!(
        "Listings: {} checked, {} in stock not listed, {} over stock, {} capped, {} failed lately, {} in the Failed tab, \
         {unmanaged} unmanaged",
        res.listings,
        res.not_listed.len(),
        res.over.len(),
        res.capped.len(),
        res.failed.len(),
        failed_tab.len()
    );
    ctx.fact(
        "counts",
        json!({"listings": res.listings, "not_listed": res.not_listed.len(), "over": res.over.len(),
               "capped": res.capped.len(), "failed": res.failed.len()}),
    );
    let report = listings::message(&res, &failed_tab, unmanaged, now, days, &names)?;
    let text = send_report(ctx, &report, "Listing_health")?;
    ctx.fact("text", json!(text));
    Ok(0)
}

/// workings/sla/pipeline.py: orders due today or overdue and not ready to ship (Myntra from the Seller API).
fn run_sla(ctx: &Ctx) -> Result<u8> {
    // a rehearsal takes the Python run's clock, so the same orders count as over / today
    let now = run_clock(ctx);
    let days: Vec<NaiveDate> = (0..num("SLA_ORDER_DAYS", 8))
        .map(|i| now.date() - TimeDelta::days(i))
        .collect();
    let since = *days.last().context("SLA_ORDER_DAYS is 0")?;
    let client = omsguru()?;
    let (oms, names) = client.order_lines(&days, 80)?;
    let oms: Vec<sla::Line> = oms
        .into_iter()
        .map(|l| sla::Line {
            channel: l.channel,
            order: json!(l.order),
            awb: json!(l.awb),
            status: l.status,
            sla: l.sla,
            qty: json!(l.qty),
            skus: json!(l.skus.iter().map(|(s, q)| json!([s, q])).collect::<Vec<_>>()),
        })
        .collect();
    // myntra_from_api: each account's WP lines from the Seller API in place of OMSGuru's; a failed account keeps
    // OMSGuru's lines and is named
    let extra = env("MYNTRA_OMSGURU_CHANNELS", "");
    let mut accounts: Vec<(String, String)> = ultron_portals::myntra_api::CHANNELS
        .iter()
        .map(|(a, c)| ((*a).to_string(), (*c).to_string()))
        .collect();
    for part in extra.split(',') {
        if let Some((k, v)) = part.split_once('=') {
            let (k, v) = (k.trim().to_uppercase(), v.trim().to_string());
            match accounts.iter_mut().find(|(a, _)| *a == k) {
                Some(slot) => slot.1 = v,
                None => accounts.push((k, v)),
            }
        }
    }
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
    let (mut api, mut notes) = (Vec::new(), Vec::new());
    for (account, cid) in &accounts {
        let read = || -> Result<Vec<Value>> {
            let token = ultron_portals::myntra_api::borrowed_token(account, &extra, now, |url| {
                client.get(url, &[], false).map(|p| p.text()).map_err(|e| e.to_string())
            })?;
            let a = ultron_portals::myntra_api::MyntraApi::new(wire.clone(), &token, &store, &domain)?;
            Ok(a.open_lines(since, now.date() + TimeDelta::days(1), &["WP"], 6)?)
        };
        match read() {
            Ok(rows) => {
                let rows: Vec<Value> = rows
                    .into_iter()
                    .map(|mut x| {
                        for k in ["packByTime", "createdOn"] {
                            if let Some(t) = x[k]
                                .as_str()
                                .and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S").ok())
                            {
                                x[k] = json!(ultron_workings::shadow_kit::time_text(&t));
                            }
                        }
                        x
                    })
                    .collect();
                api.push(json!({"account": account, "channel": cid, "rows": rows}));
            }
            Err(e) => {
                let short: String = format!("{e:#}").chars().take(60).collect();
                eprintln!("WARNING SLA: Myntra {account} Seller API failed, OMSGuru used: {e:#}");
                notes.push(format!("Myntra {account}: Seller API failed, OMSGuru used ({short})"));
                api.push(json!({"account": account, "channel": cid, "error": notes.last()}));
            }
        }
    }
    let lines = sla::merge(&oms, &api)?;
    let risk = sla::at_risk(&lines, now);
    println!(
        "SLA: {} order lines read, {} due today or overdue and not ready to ship",
        lines.len(),
        risk.len()
    );
    let cn = channel_names()?;
    let chans: std::collections::HashMap<String, String> = lines
        .iter()
        .map(|r| {
            (
                r.channel.clone(),
                cn.line(names.get(&r.channel).map_or(r.channel.as_str(), String::as_str)),
            )
        })
        .collect();
    ctx.fact("risk", Value::Array(risk.iter().map(sla::Line::to_json).collect()));
    ctx.fact("notes", json!(notes));
    if risk.is_empty() {
        ctx.fact("text", json!(""));
        println!("Nothing at risk: nothing sent");
        return Ok(0);
    }
    let report = sla::message(&risk, &chans, now, &notes);
    let text = send_report(ctx, &report, "SLA_orders")?;
    ctx.fact("text", json!(text));
    Ok(0)
}

/// workings/labels/pipeline.py: ERP label prints (report 62) against OMSGuru, matched on AWB.
fn run_labels(ctx: &Ctx) -> Result<u8> {
    use ultron_portals::erp::{DISPATCH_HEADERS, DISPATCH_REPORT, Erp};
    let now = run_clock(ctx);
    let today = now.date();
    let since = (today - TimeDelta::days(1)).and_hms_opt(0, 0, 0).context("midnight")?;
    let rts_from = today - TimeDelta::days(num("LABEL_RTS_DAYS", 3));
    let window = today - TimeDelta::days(num("LABEL_ERP_DAYS", 5));
    let mut erp = Erp::live()?;
    erp.login().context("ERP login")?;
    let from = format!("{}T00:00:00", window.format("%Y-%m-%d"));
    let rows = erp.report(
        DISPATCH_REPORT,
        &DISPATCH_HEADERS,
        &[("TRANS_DATE", ">=", from.as_str())],
    )?;
    let rows: Vec<labels::Print> = rows
        .iter()
        .map(|r| labels::Print {
            order_id: r.get("Order ID").cloned().unwrap_or(Value::Null),
            // Python reads an ISO text as a datetime (its first 19 characters)
            created_on: r.get("Created On").and_then(Value::as_str).and_then(|t| {
                chrono::NaiveDateTime::parse_from_str(&t.chars().take(19).collect::<String>(), "%Y-%m-%dT%H:%M:%S").ok()
            }),
            created_by: r.get("Created By").cloned().unwrap_or(Value::Null),
        })
        .collect();
    let prints = labels::first_prints(&rows);
    let client = omsguru()?;
    let days: Vec<NaiveDate> = (0..num("LABEL_ORDER_DAYS", 12))
        .map(|i| today - TimeDelta::days(i))
        .collect();
    let (lines, names) = client.order_lines(&days, 80)?;
    let lines: Vec<labels::Line> = lines
        .into_iter()
        .map(|l| labels::Line {
            channel: l.channel,
            status: l.status,
            awb: l.awb,
            day: l.day,
            ordered: l.ordered,
        })
        .collect();
    let res = labels::check(&prints, &lines, since, rts_from)?;
    println!(
        "Labels: {} prints since {since}, {} matched, {} cancelled, {} not RTS, {} RTS without label",
        res.recent,
        res.matched,
        res.cancelled.len(),
        res.not_rts.len(),
        res.no_label.len()
    );
    let awbs = |items: &[(labels::Print, labels::Line)]| items.iter().map(|(_, l)| l.awb.clone()).collect::<Vec<_>>();
    ctx.fact(
        "counts",
        json!({
            "recent": res.recent,
            "matched": res.matched,
            "cancelled": awbs(&res.cancelled),
            "not_rts": awbs(&res.not_rts),
            "no_label": res.no_label.iter().map(|l| l.awb.clone()).collect::<Vec<_>>(),
            "packers": res.packers.iter().map(|(p, n)| json!([p, n])).collect::<Vec<_>>(),
            "packer_cancel": res.packer_cancel,
        }),
    );
    let ids: std::collections::HashMap<String, String> = names.into_iter().collect();
    let report = labels::message(&res, &ids, &channel_names()?, now, since, rts_from);
    let text = send_report(ctx, &report, "Label_check")?;
    ctx.fact("text", json!(text));
    Ok(0)
}

/// The model's short note on a report (Python: `tidy(llm.chat(...))`), "" when no model answered. A rehearsal asks no
/// model: the note is not compared (it is never the same twice).
pub(crate) fn model_note(ctx: &Ctx, prompt: &str, input: &str, max_tokens: u32) -> String {
    if ctx.rehearse {
        return String::new();
    }
    let ask = || -> Result<String> {
        let llm = ultron_core::llm::Llm::new()?;
        let answer = llm.chat(
            &json!([{"role": "system", "content": prompt}, {"role": "user", "content": input}]),
            max_tokens,
        )?;
        Ok(ultron_core::llm::tidy(
            answer["choices"][0]["message"]["content"].as_str().unwrap_or(""),
        ))
    };
    match ask() {
        Ok(n) => n,
        Err(e) => {
            eprintln!("WARNING No comment: {e:#}");
            String::new()
        }
    }
}

/// The model's whole answer to one prompt sent as the user's message, untouched (a working that reads a JSON answer,
/// Python: AJIO SPF's `followup.Gemini.decide`), with the model that gave it ("provider:model"); None when no model
/// answered. A rehearsal asks no model.
pub(crate) fn model_reply(ctx: &Ctx, prompt: &str, max_tokens: u32) -> Option<(String, String)> {
    if ctx.rehearse {
        return None;
    }
    let ask = || -> Result<(String, String)> {
        let llm = ultron_core::llm::Llm::new()?;
        let answer = llm.chat(&json!([{"role": "user", "content": prompt}]), max_tokens)?;
        Ok((
            answer["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            answer["model"].as_str().unwrap_or("").to_string(),
        ))
    };
    match ask() {
        Ok(a) => Some(a),
        Err(e) => {
            eprintln!("WARNING No model answered: {e:#}");
            None
        }
    }
}

/// The OMSGuru channel id -> the name the seller calls it, for the channels on these lines.
pub(crate) fn chans_for<'a>(
    ids: impl Iterator<Item = &'a String>,
    names: &std::collections::BTreeMap<String, String>,
) -> Result<std::collections::HashMap<String, String>> {
    let cn = channel_names()?;
    Ok(ids
        .map(|c| (c.clone(), cn.line(names.get(c).map_or(c.as_str(), String::as_str))))
        .collect())
}

/// workings/weekly/pipeline.py: this week against last week, top and falling styles, packers, the model's take.
fn run_weekly(ctx: &Ctx) -> Result<u8> {
    use ultron_portals::erp::{DISPATCH_HEADERS, DISPATCH_REPORT, Erp};
    let today = Local::now().date_naive();
    let (this, last) = weekly::weeks(today);
    let client = omsguru()?;
    let days: Vec<NaiveDate> = this.iter().chain(&last).copied().collect();
    let (lines, names) = client.order_lines(&days, 80)?;
    let chans = chans_for(lines.iter().map(|l| &l.channel), &names)?;
    let wl: Vec<weekly::Line> = lines
        .iter()
        .map(|l| weekly::Line {
            day: l.day,
            channel: l.channel.clone(),
            qty: l.qty,
            value: l.value,
            status: l.status.clone(),
            skus: l.skus.clone(),
        })
        .collect();
    let ch = weekly::by_channel(&wl, &chans, &this, &last, &Value::Null);
    let (top, fell) = weekly::by_style(&wl, &this, &last);
    let since = format!("{}T00:00:00", last[last.len() - 1].format("%Y-%m-%d"));
    let pk = match (|| -> Result<Vec<Value>> {
        let mut erp = Erp::live()?;
        erp.login()?;
        let rows = erp.report(
            DISPATCH_REPORT,
            &DISPATCH_HEADERS,
            &[("TRANS_DATE", ">=", since.as_str())],
        )?;
        Ok(rows
            .iter()
            .map(|r| {
                let on = r.get("Created On").and_then(Value::as_str).and_then(|t| {
                    chrono::NaiveDateTime::parse_from_str(&t.chars().take(19).collect::<String>(), "%Y-%m-%dT%H:%M:%S")
                        .ok()
                });
                json!({"by": r.get("Created By").cloned().unwrap_or(Value::Null),
                       "on": on.map(|t| ultron_workings::shadow_kit::time_text(&t)), "is_time": on.is_some()})
            })
            .collect())
    })() {
        Ok(rows) => weekly::packers(&rows, &this, &last, &Value::Null),
        Err(e) => {
            eprintln!("WARNING Packers not read: {e:#}");
            Vec::new()
        }
    };
    let mut text = weekly::message(&ch, &top, &fell, &pk, &this, &last);
    ctx.fact("message", json!(text));
    let note = model_note(ctx, crate::prompts::WEEKLY, &weekly::plain(&text), 2000);
    if !note.is_empty() {
        text.push_str(&format!(
            "\n\n\u{1f9e0} <b>eDots' take</b>\n{}",
            ultron_core::llm::md(&note)
        ));
    }
    println!("Weekly: {} channels, {} order lines", ch.len(), lines.len());
    ctx.send(&text)?;
    Ok(0)
}

/// MIS_RATES as (channel key, rates) in the order written (Python's dict keeps it); not JSON or not an object: none.
pub(crate) fn mis_rates() -> Vec<(String, Value)> {
    struct Pairs(Vec<(String, Value)>);
    impl<'de> serde::Deserialize<'de> for Pairs {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = Pairs;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("an object")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> std::result::Result<Pairs, A::Error> {
                    let mut out: Vec<(String, Value)> = Vec::new();
                    while let Some((k, v)) = m.next_entry::<String, Value>()? {
                        match out.iter_mut().find(|(x, _)| *x == k) {
                            Some(slot) => slot.1 = v,
                            None => out.push((k, v)),
                        }
                    }
                    Ok(Pairs(out))
                }
            }
            d.deserialize_map(V)
        }
    }
    let text = env("MIS_RATES", "");
    let text = if text.trim().is_empty() { "{}".to_string() } else { text };
    match serde_json::from_str::<Pairs>(&text) {
        Ok(p) => p.0,
        Err(_) => {
            eprintln!("WARNING MIS_RATES is not valid JSON: rates left out");
            Vec::new()
        }
    }
}

/// workings/mis/pipeline.py: last month against the month before per channel, and the model's plan.
fn run_mis(ctx: &Ctx, day: Option<&str>) -> Result<u8> {
    let today = match day {
        Some(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d").context("--day YYYY-MM-DD")?,
        None => Local::now().date_naive(),
    };
    let (now_days, prev_days) = mis::months(today);
    let rates = mis_rates();
    let client = omsguru()?;
    let days: Vec<NaiveDate> = prev_days.iter().chain(&now_days).copied().collect();
    let (lines, names) = client.order_lines(&days, 80)?;
    let chans = chans_for(lines.iter().map(|l| &l.channel), &names)?;
    let ml: Vec<mis::Line> = lines
        .iter()
        .map(|l| mis::Line {
            day: l.day,
            channel: l.channel.clone(),
            qty: l.qty,
            value: l.value,
            status: l.status.clone(),
        })
        .collect();
    let rows = mis::mis(&ml, &chans, &now_days, &prev_days, &rates, &Value::Null);
    let mut text = mis::message(&rows, &now_days, &prev_days);
    ctx.fact("message", json!(text));
    let note = model_note(ctx, crate::prompts::MIS, &weekly::plain(&text), 2500);
    if !note.is_empty() {
        text.push_str(&format!(
            "\n\n\u{1f9ed} <b>Plan for this month</b>\n{}",
            ultron_core::llm::md(&note)
        ));
    }
    println!("MIS: {} channels, {} order lines", rows.len(), lines.len());
    ctx.send(&text)?;
    Ok(0)
}

/// workings/deadstock/pipeline.py: styles in stock with no sale (dead) or months of stock (slow), and the model's take.
fn run_deadstock(ctx: &Ctx) -> Result<u8> {
    let today = Local::now().date_naive();
    let days = num("DEAD_SALE_DAYS", 90);
    let (min_stock, slow_days) = (num("DEAD_MIN_STOCK", 5), num("DEAD_SLOW_DAYS", 180) as f64);
    let client = omsguru()?;
    let warehouses = client.warehouse_ids()?;
    let mut tables = Vec::new();
    if warehouses.is_empty() {
        tables.push(csv_table(&client.export_inventory()?));
    }
    for wh in &warehouses {
        client.set_warehouse(wh)?;
        tables.push(csv_table(&client.export_inventory()?));
    }
    let csvs = tables.iter().map(listings::Csv::of).collect::<Result<Vec<_>>>()?;
    let mut stock: Vec<(String, i64)> = listings::stock_of(&csvs)?.into_iter().collect();
    stock.sort();
    let wanted: Vec<NaiveDate> = (1..=days).map(|i| today - TimeDelta::days(i)).collect();
    let (lines, _) = client.order_lines(&wanted, 80)?;
    let lines: Vec<stock_out::Line> = lines
        .into_iter()
        .map(|l| stock_out::Line {
            status: l.status,
            skus: l.skus,
        })
        .collect();
    let sold = stock_out::sold_of(&lines);
    let (dead, slow) = deadstock::classify(&stock, &sold, days, min_stock, slow_days);
    println!(
        "Dead stock: {} SKUs in stock, {} sold in {days} days, {} dead, {} slow",
        stock.iter().filter(|(_, q)| *q > 0).count(),
        sold.len(),
        dead.len(),
        slow.len()
    );
    let mut out = deadstock::report(&dead, &slow, days, slow_days, today);
    ctx.fact("text", json!(stock_out::render(&out, stock_out::fits(&out))));
    let plain = stock_out::render(&out, true)
        .replace("<b>", "")
        .replace("</b>", "")
        .replace("<i>", "")
        .replace("</i>", "");
    let plain: String = plain.chars().take(12000).collect();
    let note = model_note(ctx, crate::prompts::DEADSTOCK, &plain, 1500);
    if !note.is_empty() {
        out.push(stock_out::Block::Text(String::new()));
        out.push(stock_out::Block::Text(format!(
            "\u{1f9e0} <b>eDots' take</b>\n{}",
            ultron_core::llm::md(&note)
        )));
    }
    send_report(ctx, &out, "Dead_stock")?;
    Ok(0)
}

/// A CSV export as {"columns", "rows"}, every cell text (Polars `read_csv(infer_schema=False)`: the first line is the
/// header, an empty field is missing, a short row is filled with missing cells).
pub fn csv_table(data: &[u8]) -> Value {
    let text = String::from_utf8_lossy(data);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut records: Vec<Vec<Option<String>>> = Vec::new();
    let (mut row, mut field, mut quoted_field) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                in_quotes = true;
                quoted_field = true;
            }
            ',' => {
                row.push(if field.is_empty() && !quoted_field {
                    None
                } else {
                    Some(std::mem::take(&mut field))
                });
                field.clear();
                quoted_field = false;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(if field.is_empty() && !quoted_field {
                    None
                } else {
                    Some(std::mem::take(&mut field))
                });
                field.clear();
                quoted_field = false;
                if !(row.len() == 1 && row[0].is_none()) {
                    records.push(std::mem::take(&mut row));
                }
                row.clear();
                any = false;
            }
            _ => field.push(c),
        }
    }
    if any {
        row.push(if field.is_empty() && !quoted_field {
            None
        } else {
            Some(field)
        });
        if !(row.len() == 1 && row[0].is_none()) {
            records.push(row);
        }
    }
    let mut records = records.into_iter();
    let header: Vec<String> = records
        .next()
        .map(|h| h.into_iter().map(|c| c.unwrap_or_default()).collect())
        .unwrap_or_default();
    let width = header.len();
    let rows: Vec<Value> = records
        .map(|mut r| {
            r.resize(width, None);
            Value::Array(
                r.into_iter()
                    .take(width)
                    .map(|c| c.map_or(Value::Null, Value::String))
                    .collect(),
            )
        })
        .collect();
    json!({"columns": header, "rows": rows})
}

pub(crate) fn cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Empty,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Cell::Float(n.as_f64().unwrap_or(f64::NAN)), Cell::Int),
        Value::String(s) => chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.6f")
            .map_or_else(|_| Cell::Text(s.clone()), Cell::DateTime),
        other => Cell::Text(other.to_string()),
    }
}

/// Python `telegram.send_report`: the report inline when it fits one message, else the lists' titles and an Excel of
/// every row (`<name>_YYYY-MM-DD_HHMM.xlsx`). Returns the text sent.
pub(crate) fn send_report(ctx: &Ctx, report: &[stock_out::Block], name: &str) -> Result<String> {
    send_report_with(ctx, report, name, false)
}

/// [`send_report`] with Python's `excel=True`: the Excel goes out even when the lists fit inline.
pub(crate) fn send_report_with(ctx: &Ctx, report: &[stock_out::Block], name: &str, excel: bool) -> Result<String> {
    let inline = stock_out::fits(report);
    let text = stock_out::render(report, inline);
    if inline && !excel {
        ctx.send(&text)?;
        return Ok(text);
    }
    let lists: Vec<(&String, &Vec<Map<String, Value>>)> = report
        .iter()
        .filter_map(|b| match b {
            stock_out::Block::Listing { rows, sheet, .. } if !rows.is_empty() => Some((sheet, rows)),
            _ => None,
        })
        .collect();
    let sheets: Vec<Sheet> = lists
        .iter()
        .map(|(sheet, rows)| {
            let mut headers: Vec<String> = Vec::new();
            for r in rows.iter() {
                for k in r.keys() {
                    if !headers.contains(k) {
                        headers.push(k.clone());
                    }
                }
            }
            let cells = rows
                .iter()
                .map(|r| headers.iter().map(|h| r.get(h).map_or(Cell::Empty, cell)).collect())
                .collect();
            Sheet {
                name: if sheet.is_empty() {
                    "List".into()
                } else {
                    (*sheet).clone()
                },
                headers,
                rows: cells,
            }
        })
        .collect();
    let path = ctx
        .dir
        .join(format!("{name}_{}.xlsx", Local::now().format("%Y-%m-%d_%H%M")));
    let opts = Options {
        bold_header: true,
        freeze: true,
        auto_width: true,
        ..Options::default()
    };
    let ok_text = ctx.send(&text)?;
    if !sheets.is_empty() {
        write_sheets(&path, &sheets, &opts)?;
        let caption = format!(
            "📎 <b>{}</b> · {}",
            esc(&name.replace('_', " ")),
            lists
                .iter()
                .map(|(s, r)| format!("{} {}", esc(s), r.len()))
                .collect::<Vec<_>>()
                .join(" · ")
        );
        ctx.send_file(&path, &caption)?;
    }
    let _ = ok_text;
    Ok(text)
}

/// workings/stock/pipeline.py: SKUs that sell and are out of stock or about to be.
fn run_stock(ctx: &Ctx) -> Result<u8> {
    let today: NaiveDate = Local::now().date_naive();
    let days = num("STOCK_SALE_DAYS", 14);
    let (min_sold, cover) = (num("STOCK_MIN_SOLD", 7), num("STOCK_DAYS", 3) as f64);
    let client = omsguru()?;
    let mut tables = Vec::new();
    let warehouses: Vec<String> = client.warehouse_ids()?;
    if warehouses.is_empty() {
        tables.push(csv_table(&client.export_inventory()?));
    }
    for wh in &warehouses {
        client.set_warehouse(wh)?;
        tables.push(csv_table(&client.export_inventory()?));
    }
    let csvs = tables.iter().map(listings::Csv::of).collect::<Result<Vec<_>>>()?;
    let stock = listings::stock_of(&csvs)?;
    let wanted: Vec<NaiveDate> = (1..=days).map(|i| today - TimeDelta::days(i)).collect();
    let (lines, _) = client.order_lines(&wanted, 80)?;
    let lines: Vec<stock_out::Line> = lines
        .into_iter()
        .map(|l| stock_out::Line {
            status: l.status,
            skus: l.skus,
        })
        .collect();
    let sold = stock_out::sold_of(&lines);
    let risk = stock_out::at_risk(&sold, &stock, days, min_sold, cover);
    println!(
        "Stock: {} SKUs in the inventory, {} sold in {days} days, {} at risk ({} out of stock)",
        stock.len(),
        sold.len(),
        risk.len(),
        risk.iter().filter(|r| r.stock == 0).count()
    );
    if risk.is_empty() {
        ctx.fact("text", json!(""));
        println!("Nothing at risk: nothing sent");
        return Ok(0);
    }
    let report = stock_out::message(&risk, days, cover, today);
    let text = send_report(ctx, &report, "Stock_out")?;
    ctx.fact("text", json!(text));
    Ok(0)
}

static SECRETS: std::sync::LazyLock<[regex::Regex; 4]> = std::sync::LazyLock::new(|| {
    [
        regex::Regex::new(
            r#"(?i)\b(password|passwd|pwd|token|secret|authorization|cookie|set-cookie|api[_-]?key|session|refresh_token|access_token|client_secret|otp)("?'?\s*[:=]\s*"?'?)([^\s"',;&]+)"#,
        )
        .expect("secret pattern"),
        regex::Regex::new(r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]+").expect("bearer"),
        regex::Regex::new(r"\b[A-Za-z0-9_\-]{40,}\b").expect("long key"),
        regex::Regex::new(r"bot\d+:[A-Za-z0-9_-]+").expect("bot token"),
    ]
});

/// core/hyperlog.py `mask`: passwords, tokens, cookies and long keys out of a log before it leaves the runner.
pub fn mask(text: &str) -> String {
    let s = &*SECRETS;
    let t = s[3].replace_all(text, "bot***");
    let t = s[1].replace_all(&t, "Bearer ***");
    let t = s[0].replace_all(&t, "${1}${2}***");
    s[2].replace_all(&t, |c: &regex::Captures| {
        format!("{}***", c[0].chars().take(6).collect::<String>())
    })
    .into_owned()
}

/// core/hyperlog.py `upload`: the run's log, masked, into AGENT WORK/AGENT LOGS/<MON-YY>/<dd-mm-yy>/ as
/// `<TITLE> <hh.mm AM> <OK|FAIL> #<run id>.log`. Never fails the run: a problem is printed.
pub fn upload_log(title: &str, ok: bool, file: &Path, started: chrono::NaiveDateTime) -> ExitCode {
    let go = || -> Result<()> {
        let text = mask(&String::from_utf8_lossy(&std::fs::read(file)?));
        let clean: String = title
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '+' | '-'))
            .collect::<String>()
            .to_uppercase();
        let run = std::env::var("GITHUB_RUN_ID").unwrap_or_default();
        let name = format!(
            "{clean} {} {}{}.log",
            started.format("%I.%M %p"),
            if ok { "OK" } else { "FAIL" },
            if run.is_empty() {
                String::new()
            } else {
                format!(" #{run}")
            }
        );
        let dir = std::env::temp_dir().join(format!("ultron-hyperlog-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let dest = dir.join(&name);
        std::fs::write(&dest, text)?;
        let drive = ultron_core::drive::Drive::connect()?;
        let month = started.format("%b-%y").to_string().to_uppercase();
        let day = started.format("%d-%m-%y").to_string();
        let folder = ultron_core::drive::agent_folder(&drive, &["AGENT LOGS", &month, &day], true)?
            .context("AGENT LOGS folder")?;
        folder.put(&dest, "text/plain")?;
        Ok(())
    };
    if let Err(e) = go() {
        println!(
            "hyperlog: not uploaded ({})",
            format!("{e:#}").chars().take(200).collect::<String>()
        );
    }
    ExitCode::SUCCESS
}

/// `ultron probe-myntra`: whether Rust reaches the Myntra partner portal, without using a saved login. One call with no
/// cookies through Chrome's TLS (`wire::chrome`, what the Rust runs use) and one through the plain client: Myntra's own
/// JSON answer means the site let us in; an HTML refusal page means its bot manager turned the client away. For each
/// account it then shows when its saved login was saved and when its cookies run out (dates only). The saved logins
/// are sent to the portal only with PROBE_SESSIONS=1. No cookie, address or answer text in the log.
pub fn probe_myntra() -> ExitCode {
    use ultron_core::wire::{Body, Req, Wire};
    use ultron_portals::myntra_portal::{self as mp, MyntraPortal, PortalError};
    let root = ultron_core::config::project_root();
    ultron_core::config::load_dotenv(&root);
    let plain: std::sync::Arc<dyn Wire> = match ultron_core::wire::Live::new() {
        Ok(w) => std::sync::Arc::new(w),
        Err(e) => {
            println!("probe myntra: no network ({e})");
            return ExitCode::from(1);
        }
    };
    let chrome = match ultron_core::wire::chrome() {
        Ok(w) => w,
        Err(e) => {
            println!("probe myntra: no Chrome transport ({e})");
            return ExitCode::from(1);
        }
    };
    let bare = |wire: &std::sync::Arc<dyn Wire>| -> String {
        let req = Req {
            method: "GET".into(),
            url: format!("{}/report/jobs/getWaitingTime", mp::API),
            headers: vec![
                ("user-agent".into(), mp::UA.into()),
                ("accept".into(), "application/json".into()),
                ("origin".into(), mp::PORTAL.into()),
            ],
            body: Body::Empty,
            timeout: std::time::Duration::from_secs(30),
        };
        match wire.exchange(&req) {
            Ok(r) => {
                let json = serde_json::from_slice::<Value>(&r.body).is_ok();
                let text = String::from_utf8_lossy(&r.body).to_ascii_lowercase();
                let denied = text.contains("access denied") || text.contains("errors.edgesuite.net");
                format!(
                    "HTTP {} {}{}",
                    r.status,
                    if json {
                        "Myntra JSON (site reached)"
                    } else {
                        "page, not JSON"
                    },
                    if denied { ", bot manager refusal page" } else { "" }
                )
            }
            Err(e) => {
                let t = format!("{e:#}");
                if t.contains("timed out") {
                    "no answer (timed out)".to_string()
                } else {
                    "connection failed".to_string()
                }
            }
        }
    };
    println!(
        "probe myntra, no login: chrome {}; plain {}",
        bare(&chrome),
        bare(&plain)
    );

    let worker = ultron_portals::services::Worker::from_env();
    let tz = mp::ist();
    let use_sessions = ultron_core::config::env("PROBE_SESSIONS", "") == "1";
    let verdict = |r: std::result::Result<(), PortalError>| match r {
        Ok(()) => "reachable".to_string(),
        Err(PortalError::SessionExpired(m)) => {
            let how = if m.contains("HTTP 401") {
                "HTTP 401"
            } else if m.contains("HTTP 403") {
                "HTTP 403"
            } else if m.contains("page, not data") {
                "a page, not data"
            } else {
                "the portal's message"
            };
            format!("logged out ({how})")
        }
        Err(PortalError::PortalDown(_)) => "portal down".to_string(),
        Err(_) => "failed".to_string(),
    };
    let now = chrono::Utc::now().with_timezone(&tz);
    for (account, _) in mp::SELLERS {
        let text = ultron_portals::services::myntra_session_read(&plain, &worker, account);
        if text.trim().is_empty() {
            println!("probe myntra {account}: no saved login");
            continue;
        }
        let session = match mp::parse_session(&text, tz) {
            Ok(s) => s,
            Err(_) => {
                println!("probe myntra {account}: saved login not readable");
                continue;
            }
        };
        let day =
            |t: Option<chrono::NaiveDateTime>| t.map_or("unknown".to_string(), |t| t.format("%d %b %H:%M").to_string());
        let expires = session.expires(tz);
        let gone = expires.is_some_and(|e| e < now.naive_local());
        let mut line = format!(
            "probe myntra {account}: saved {}, cookies run out {}{}",
            day(session.saved_at),
            day(expires),
            if gone { " (already passed)" } else { "" }
        );
        if use_sessions {
            line += &format!(
                "; chrome {}",
                verdict(MyntraPortal::new(&chrome, &session, tz, now).check())
            );
        }
        println!("{line}");
    }
    ExitCode::SUCCESS
}

/// The kind of a run's error, for the public log: a fixed word or an HTTP status, never the error's own text (it can
/// name a file, an order or an account).
fn error_kind(error: &str) -> String {
    let t = error.to_ascii_lowercase();
    if let Some(c) = regex::Regex::new(r"http (\d{3})")
        .ok()
        .and_then(|re| re.captures(&t).map(|c| c[1].to_string()))
    {
        return format!("HTTP {c}");
    }
    let kinds = [
        ("not set", "a setting not set"),
        ("timed out", "timed out"),
        ("timeout", "timed out"),
        ("drive", "Google Drive"),
        ("telegram", "Telegram"),
        ("login", "login"),
        ("logged out", "logged out"),
        ("session", "saved session"),
        ("not json", "an answer that is not JSON"),
        ("bundle", "the Python run's record"),
        ("no such file", "a file not found"),
        ("not found", "not found"),
        ("parse", "reading an answer"),
        ("connect", "connection"),
    ];
    kinds
        .iter()
        .find(|(k, _)| t.contains(k))
        .map_or("another error".to_string(), |(_, w)| (*w).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_recorded_value_compares_by_value() {
        let dir = std::env::temp_dir().join(format!("ultron-rehearsal-pointer-{}", std::process::id()));
        let shadow = dir.join("shadow").join("flipkart-calc");
        std::fs::create_dir_all(&shadow).expect("dir");
        std::fs::write(
            shadow.join("bundle.json"),
            r#"{"calc": {"checks": [["k", [3, 0]]], "text": "a", "fee": 0}, "top": 1}"#,
        )
        .expect("bundle");
        let mut ctx = Ctx::new("flipkart-calc", true, false, false);
        ctx.dir = dir.join("rust-run").join("flipkart-calc");
        ctx.fact("/calc/checks", json!([["k", [3.0, 0.0]]]));
        ctx.fact("/calc/text", json!("b"));
        ctx.fact("/calc/none", json!(1));
        ctx.fact("top", json!(1.0));
        rehearsal_report(&ctx).expect("report");
        let out: Value = serde_json::from_str(&std::fs::read_to_string(ctx.dir.join("rehearsal.json")).expect("read"))
            .expect("json");
        let same: Vec<(String, bool)> = out["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .map(|c| (c["check"].as_str().unwrap_or("").to_string(), c["same"] == true))
            .collect();
        // a pointer compares 3 and 3.0 alike; a top-level key stays exact; a part Python did not record is left out
        assert_eq!(
            same,
            vec![
                ("/calc/checks".to_string(), true),
                ("/calc/text".to_string(), false),
                ("top".to_string(), false)
            ]
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn csv_cells_as_polars_reads_them() {
        let t = csv_table(b"\xef\xbb\xbfItem SkuCode,Qty,Note\r\nA-1,5,\"x, y\"\r\nb-2,,\"say \"\"hi\"\"\"\nC-3,7\n\n");
        assert_eq!(t["columns"], json!(["Item SkuCode", "Qty", "Note"]));
        assert_eq!(
            t["rows"],
            json!([["A-1", "5", "x, y"], ["b-2", null, "say \"hi\""], ["C-3", "7", null]])
        );
    }

    #[test]
    fn error_kinds_name_no_text() {
        assert_eq!(error_kind("SRM: HTTP 502 Bad Gateway for /x"), "HTTP 502");
        assert_eq!(error_kind("AJIO_ADS_FOLDER_ID not set"), "a setting not set");
        assert_eq!(error_kind("order 12345 odd"), "another error");
    }

    #[test]
    fn rows_show_columns_and_kinds_only() {
        let py = json!([{"A": 1, "T": "x"}, {"A": 2.5, "T": "y"}]);
        let rs = json!([{"A": 1, "T": "x"}, {"A": "2.5", "T": "y"}]);
        assert_eq!(
            count_detail(&py, &rs),
            " (python 2 items, rust 2 items, 1 differ in place, first at item 2; 1 rows only in python, 1 only in rust; columns: A 1 (python/rust float/text))"
        );
        let swapped = json!([{"A": 2.5, "T": "y"}, {"A": 1, "T": "x"}]);
        assert_eq!(
            count_detail(&py, &swapped),
            " (python 2 items, rust 2 items, 2 differ in place, the same rows in another order)"
        );
    }

    #[test]
    fn private_facts_show_item_counts_only() {
        assert_eq!(
            count_detail(&json!({"SKU-A": 1, "SKU-B": 2}), &json!({"SKU-A": 1})),
            " (python 2 items, rust 1 items, 1 keys only in python, 0 only in rust, 0 with another value)"
        );
        assert_eq!(
            count_detail(&json!(["A-1"]), &json!([])),
            " (python 1 items, rust 0 items)"
        );
        assert_eq!(count_detail(&json!(1), &json!(2)), "");
    }

    #[test]
    fn public_detail_says_counts_only() {
        assert_eq!(
            public_detail(&json!({"a": 1}), &json!({"a": 2})),
            r#" (python {"a":1}, rust {"a":2})"#
        );
        assert_eq!(
            public_detail(&json!(["Myntra MAIN: Seller API failed (x)"]), &json!([])),
            " (python 1 [Myntra MAIN], rust 0 [])"
        );
        assert_eq!(
            public_detail(&json!("a\nb\nc"), &json!("a\nX\nc")),
            " (python 3 lines, rust 3 lines, 1 differ, first at line 2)"
        );
    }

    #[test]
    fn masks_like_hyperlog() {
        assert_eq!(mask("password=abc123 ok"), "password=*** ok");
        assert_eq!(mask("Authorization: Bearer xyz.abc"), "Authorization: *** ***"); // as Python masks it
        assert_eq!(mask("bot123:ABCdef"), "bot***");
    }

    #[test]
    fn failure_message_names_the_cause() {
        let m = failure_message("Stock-out alert", "boom <x>");
        assert!(m.starts_with("❌ <b>Stock-out alert failed</b>\n<i>"));
        assert!(m.ends_with("<code>boom &lt;x&gt;</code>"));
    }
}
