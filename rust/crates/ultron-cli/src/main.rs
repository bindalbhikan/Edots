//! `ultron`: the Rust build of Ultron's command line. A bot is named as in `python run.py <bot>`; while a bot is not
//! ported, `ultron <bot>` says so and exits 2 without doing anything (Python stays the production path, rust/README.md).
//! The other commands look at what is ported: they read files and print JSON, they never log in or send anything.

use std::path::PathBuf;
use std::process::ExitCode;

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
