//! `ultron`: the Rust build of Ultron's command line. A bot is named as in `python run.py <bot>`; while a bot is not
//! ported, `ultron <bot>` says so and exits 2 without doing anything (Python stays the production path, rust/README.md).
//! The other commands look at what is ported: they read files and print JSON, they never log in or send anything.

use std::path::PathBuf;
use std::process::ExitCode;

mod portal_call;
mod prompts;
mod run;
mod run_ajio_ads;
mod run_ajio_spf;
mod run_ajio_tat;
mod run_erp_oms_return;
mod run_evening;
mod run_flipkart_calc;
mod run_flipkart_listing;
mod run_flipkart_price;
mod run_flipkart_tat;
mod run_morning;
mod run_myntra_payment;
mod run_myntra_spf;
mod run_myntra_tat;
mod run_ready_stock;
mod run_returns;
mod run_stock_update;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "ultron",
    version,
    about = "Ultron (Rust build). Bots still run from Python: python run.py <bot>"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check a SQL query the way the agent will before running it: prints it, or why it is refused
    CheckSql {
        query: String,
        /// the tables the query may read, comma-separated
        #[arg(long, default_value = "")]
        tables: String,
    },
    /// Read a saved OMSGuru page and print what the parser finds, as JSON
    OmsguruPage {
        /// order, list, unmanaged, channels, warehouses, failed
        kind: String,
        file: PathBuf,
        /// the internal order id (kind order)
        #[arg(long, default_value = "")]
        order_id: String,
    },
    /// Print an xlsx sheet's rows as JSON
    ReadXlsx {
        file: PathBuf,
        #[arg(long)]
        sheet: Option<String>,
    },
    /// AJIO TAT in shadow: the Rust rules on what a Python run recorded (its shadow/bundle.json), compared with
    /// Python's results. Sends nothing; prints counts only and writes the differences to <dir>/diff.json
    AjioTat {
        /// the Python run's shadow folder (output/ajio_tat/shadow)
        #[arg(long)]
        shadow: PathBuf,
        /// also read the open pickups' OMSGuru searches and pages again, side by side (GET only)
        #[arg(long)]
        live: bool,
        /// OMSGuru reads at a time in the live part
        #[arg(long, default_value_t = 6)]
        workers: usize,
    },
    /// A Myntra working in shadow (rust/docs/myntra.md): the Rust port on what a Python run recorded (its
    /// output/shadow/<bot>/bundle.json), compared with Python's answers. Sends nothing; prints counts only and writes
    /// the differences to <dir>/diff.json
    Myntra {
        /// the Python run's shadow folder (output/shadow/<bot>)
        #[arg(long)]
        shadow: PathBuf,
    },
    /// A bot in shadow (rust/docs/shadows.md): the Rust rules on what its Python run recorded
    /// (<dir>/bundle.json), compared with Python's answers. Sends nothing; prints counts only and writes the
    /// differences to <dir>/diff.json
    Shadow {
        /// the bot, as in run.py (morning, flipkart-tat, ...)
        bot: String,
        /// the Python run's shadow folder (output/shadow/<bot>)
        #[arg(long)]
        dir: PathBuf,
    },
    /// A bot run whole in Rust (rust/docs/production.md): `ultron run <bot> [--rehearse] [--no-telegram] [--dry-run]`.
    /// Exit 0 done, 1 failed (told on Telegram), 2 no Rust run for it, 3 failed before anything was sent (run Python)
    Run {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// The run's log, masked, into Drive AGENT WORK/AGENT LOGS (core/hyperlog.py), for a Rust run
    Hyperlog {
        /// the bot's title, as run_bot names it
        #[arg(long)]
        title: String,
        /// the run's exit code
        #[arg(long)]
        code: i32,
        /// when the run started, YYYY-MM-DD HH:MM:SS (local time)
        #[arg(long)]
        started: String,
        file: PathBuf,
    },
    /// The title of a bot with a whole Rust run (exit 2 when it has none)
    RunTitle { bot: String },
    /// Whether Rust reaches the Myntra partner portal on each saved login, with Chrome's TLS and with a plain client
    /// (live: ULTRON_RUST_LIVE=1); the public log gets only reachable / logged out / refused per account
    ProbeMyntra,
    /// One read-only portal API call on the saved login, for eDots (docs/edots/tools.md): GET, or a POST on the
    /// read-only list. The answer goes to --out; the log gets the status and size only. Needs ULTRON_RUST_LIVE=1
    PortalCall {
        /// myntra, flipkart or omsguru
        #[arg(long)]
        portal: String,
        #[arg(long, default_value = "GET")]
        method: String,
        /// the API path, starting with /
        #[arg(long)]
        path: String,
        /// a query part, name=value (repeat for more)
        #[arg(long)]
        query: Vec<String>,
        /// the JSON body of a read-only POST
        #[arg(long)]
        body: Option<String>,
        /// the Myntra login (MAIN, DBCC, FMCC, EXIM)
        #[arg(long, default_value = "MAIN")]
        account: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// A bot of run.py: not ported yet
    #[command(external_subcommand)]
    Bot(Vec<String>),
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("ERROR {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::CheckSql { query, tables } => {
            let names: Vec<&str> = tables.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
            match ultron_agent::sql::check(&query, &names) {
                Ok(checked) => println!("{checked}"),
                Err(refused) => {
                    println!("refused: {refused}");
                    return Ok(ExitCode::from(1));
                }
            }
        }
        Command::OmsguruPage { kind, file, order_id } => {
            use ultron_portals::omsguru::parse;
            let html = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let out = match kind.as_str() {
                "order" => {
                    let (orders, hist) = parse::order_page(&html, &order_id)?;
                    serde_json::json!({"orders": orders, "history": hist})
                }
                "list" => {
                    let (ids, has_next) = parse::list_page(&html, 1)?;
                    serde_json::json!({"ids": ids, "has_next": has_next})
                }
                "unmanaged" => serde_json::json!(parse::unmanaged_rows(&html)),
                "channels" => serde_json::json!(parse::channels(&html, false)),
                "warehouses" => serde_json::json!(parse::warehouses(&html)),
                "failed" => serde_json::json!(parse::failed_listings(&html, 1).0),
                other => anyhow::bail!("unknown page kind {other}"),
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Command::ReadXlsx { file, sheet } => {
            let rows = ultron_core::xlsx::read_rows(&file, sheet.as_deref())?;
            let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| c.text()).collect()).collect();
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        Command::AjioTat { shadow, live, workers } => return ajio_tat_shadow(&shadow, live, workers),
        Command::Myntra { shadow } => return myntra_shadow(&shadow),
        Command::Shadow { bot, dir } => return bot_shadow(&bot, &dir),
        Command::Run { args } => return Ok(run::main(&args)),
        Command::Hyperlog {
            title,
            code,
            started,
            file,
        } => {
            let when = chrono::NaiveDateTime::parse_from_str(&started, "%Y-%m-%d %H:%M:%S")
                .unwrap_or_else(|_| chrono::Local::now().naive_local());
            return Ok(run::upload_log(&title, code == 0, &file, when));
        }
        Command::ProbeMyntra => return Ok(run::probe_myntra()),
        Command::PortalCall {
            portal,
            method,
            path,
            query,
            body,
            account,
            out,
        } => {
            let checked = portal_call::check(&portal, &method, &path, &query)?;
            let body = body
                .filter(|b| !b.trim().is_empty())
                .map(|b| serde_json::from_str(&b))
                .transpose()
                .context("--body is not JSON")?;
            portal_call::run(&checked, body, &account, &out.unwrap_or_else(portal_call::default_out))?;
        }
        Command::RunTitle { bot } => match run::BOTS.iter().find(|(b, _)| *b == bot) {
            Some((_, title)) => println!("{title}"),
            None => return Ok(ExitCode::from(2)),
        },
        Command::Bot(args) => {
            let bot = args.first().map(String::as_str).unwrap_or("");
            eprintln!(
                "{bot}: not ported to Rust yet. Run it from Python: python run.py {}",
                args.join(" ")
            );
            return Ok(ExitCode::from(2));
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `ultron ajio-tat --shadow <dir>`: exit 0 when every check matches, 1 when any differs (the workflow step never
/// fails the run on it).
fn ajio_tat_shadow(dir: &std::path::Path, live: bool, workers: usize) -> Result<ExitCode> {
    use ultron_workings::ajio_tat::{bundle::Bundle, shadow};
    let b = Bundle::read(&dir.join("bundle.json"))?;
    let mut report = shadow::compare(&b)?;
    if live {
        report.live = Some(match shadow::live(&b, workers) {
            Ok(v) => v,
            Err(e) => {
                serde_json::json!({"summary": format!("not run: {}", ultron_core::telegram::plain(&format!("{e:#}")))})
            }
        });
    }
    let path = dir.join("diff.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report)?)
        .with_context(|| format!("writing {}", path.display()))?;
    for line in report.public_lines() {
        println!("shadow {line}");
    }
    let n = report.differences();
    println!(
        "shadow: {} checks, {n} differ (details in the run's encrypted output, shadow/diff.json)",
        report.checks.len()
    );
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `ultron myntra --shadow <dir>`: exit 0 when every check matches, 1 when any differs (the run never fails on it).
fn myntra_shadow(dir: &std::path::Path) -> Result<ExitCode> {
    let report = ultron_myntra::shadow_dir(dir)?;
    for line in report.public_lines() {
        println!("shadow {} {line}", report.bot);
    }
    let n = report.differences();
    println!(
        "shadow {}: {} checks, {n} differ (details in the run's encrypted output, shadow/{}/diff.json)",
        report.bot,
        report.checks.len(),
        report.bot
    );
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `ultron shadow <bot> --dir <dir>`: exit 0 when every check matches, 1 when any differs, 2 when the bot has no
/// shadow in this build (the workflow step never fails the run on it).
fn bot_shadow(bot: &str, dir: &std::path::Path) -> Result<ExitCode> {
    use ultron_workings::ajio_tat::bundle::Bundle;
    let b = Bundle::read(&dir.join("bundle.json"))?;
    let Some(report) = ultron_sales::shadow(bot, &b) else {
        // the stock, ERP, AJIO and batch workings (crates/ultron-workings, shadow_kit)
        if ultron_workings::shadow_kit::BOTS.contains(&bot) {
            let same = ultron_workings::shadow_kit::run(bot, dir)?;
            return Ok(if same { ExitCode::SUCCESS } else { ExitCode::from(1) });
        }
        println!(
            "shadow {bot}: no Rust shadow in this build (shadows: {}, {})",
            ultron_sales::BOTS.join(", "),
            ultron_workings::shadow_kit::BOTS.join(", ")
        );
        return Ok(ExitCode::from(2));
    };
    let report = report?;
    let path = dir.join("diff.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report)?)
        .with_context(|| format!("writing {}", path.display()))?;
    for line in report.public_lines() {
        println!("shadow {bot} {line}");
    }
    let n = report.differences();
    println!(
        "shadow {bot}: {} checks, {n} differ (details in the run's encrypted output, shadow/{bot}/diff.json)",
        report.checks.len()
    );
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}
