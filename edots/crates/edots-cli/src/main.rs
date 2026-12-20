//! The `edots` binary (docs/edots/architecture.md).
//!
//!   edots ask --text "..." --chat <id> [--mode shadow|live|offline]   one message (edots-chat.yml runs this)
//!   edots serve [--port 8787]                                         the axum API (app, MCP later)
//!   edots agents                                                      the sub-agents in use
//!   edots check                                                       settings, providers with a key, the worker
//!
//! Modes: `offline` keeps everything in memory and acts on nothing (try it on a PC); `shadow` saves the task in D1
//! and reads runs, but starts, proposes and sends nothing (the Python agent answers); `live` acts and replies.

mod serve;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use edots_agent::{Engine, Incoming};
use edots_core::{EdotsConfig, MemStore, Source, Store, WorkerClient, WorkerStore};
use edots_router::{HttpTransport, Keys, Router};
use edots_tools::{LiveOps, Ops, Registry, ShadowOps};

#[derive(Parser)]
#[command(name = "edots", about = "eDots, the Bindal operations agent on Ultron")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Mode {
    Offline,
    Shadow,
    Live,
}

#[derive(Subcommand)]
enum Cmd {
    /// Answer one message.
    Ask {
        #[arg(long)]
        text: String,
        #[arg(long, default_value = "cli")]
        chat: String,
        #[arg(long, value_enum, default_value = "offline", env = "EDOTS_MODE")]
        mode: Mode,
        #[arg(long, default_value = "telegram")]
        source: String,
        /// Continue this task.
        #[arg(long)]
        task: Option<String>,
    },
    /// Serve the API.
    Serve {
        #[arg(long, default_value_t = 8787, env = "PORT")]
        port: u16,
        #[arg(long, value_enum, default_value = "live", env = "EDOTS_MODE")]
        mode: Mode,
    },
    /// List the sub-agents in use (agent.toml defaults with the owner's rows on top).
    Agents,
    /// Show the settings, which providers have a key and whether the worker answers.
    Check,
    /// Make an MCP token for an agent the owner allows (shown once), or revoke a client's tokens.
    McpToken {
        #[arg(long)]
        client: String,
        /// read, run_auto, propose, task (comma separated)
        #[arg(long, default_value = "read")]
        scopes: String,
        #[arg(long)]
        revoke: bool,
    },
}

fn source(s: &str) -> Source {
    match s {
        "app" => Source::App,
        "schedule" => Source::Schedule,
        "mcp" => Source::Mcp,
        "cli" => Source::Cli,
        _ => Source::Telegram,
    }
}

/// Every tool, the optional crates' ones included.
pub fn registry() -> Arc<Registry> {
    let mut r = Registry::builtin();
    r.add(Arc::new(edots_webread::WebRead::new()));
    r.add(Arc::new(edots_websearch::WebSearch::from_env()));
    r.add(Arc::new(edots_registry::ApiSearch));
    r.add(Arc::new(edots_analyst::RunQuery));
    if let Some(p) = edots_tools::portal::PortalCall::from_env() {
        r.add(Arc::new(p));
    }
    if let Some(b) = edots_browser::BrowserRead::from_env() {
        r.add(Arc::new(b));
    }
    for t in edots_gmail::tools() {
        r.add(t);
    }
    #[cfg(feature = "docs")]
    r.add(Arc::new(edots_docsearch::DocsSearch::new()));
    edots_tools::recipes::with_recipes(r)
}

/// Builds the engine for a mode.
pub async fn engine(mode: Mode) -> Result<Engine> {
    let cfg = Arc::new(EdotsConfig::load(&EdotsConfig::find_root())?);
    let worker = WorkerClient::from_env(&cfg).ok();
    let store: Arc<dyn Store> = match (mode, &worker) {
        (Mode::Offline, _) => Arc::new(MemStore::new()),
        (_, Some(w)) => Arc::new(WorkerStore::new(w.clone())),
        (_, None) => bail!(
            "{mode:?} needs the worker: set {} and {}",
            cfg.worker_url_env,
            cfg.worker_token_env
        ),
    };
    let mut keys = Keys::from_env(&cfg);
    if let (false, Some(w)) = (mode == Mode::Offline, &worker) {
        keys.add_app_keys(w).await;
    }
    // a shadow run leaves alone the free providers the Python agent answers with (EDOTS_SHADOW_SKIP, default
    // google and cloudflare), so a second agent never uses up the first one's daily quota
    let skip: Vec<String> = if mode == Mode::Shadow {
        std::env::var("EDOTS_SHADOW_SKIP")
            .unwrap_or_else(|_| "google,cloudflare".into())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    let router = Arc::new(
        Router::new(
            cfg.clone(),
            store.clone(),
            Arc::new(HttpTransport::new()?),
            keys,
        )
        .skipping(&skip),
    );
    let live = |w: &WorkerClient| -> Result<LiveOps> {
        LiveOps::new(
            w.clone(),
            &cfg.repo,
            &std::env::var("GITHUB_TOKEN").unwrap_or_default(),
            &std::env::var("TELEGRAM_BOT_TOKEN").unwrap_or_default(),
        )
    };
    let ops: Arc<dyn Ops> = match (mode, &worker) {
        (Mode::Live, Some(w)) => Arc::new(live(w)?),
        (Mode::Shadow, Some(w)) => Arc::new(ShadowOps::new(Some(Box::new(live(w)?)))),
        _ => Arc::new(ShadowOps::new(None)),
    };
    let workroot = std::env::var("EDOTS_WORK")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("edots"));
    Ok(Engine {
        cfg,
        store,
        router,
        tools: registry(),
        ops,
        workroot,
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().cmd {
        Cmd::Ask {
            text,
            chat,
            mode,
            source: src,
            task,
        } => {
            let e = engine(mode).await?;
            // a shadow run keeps its own conversation, so the Python agent's chat memory is not touched
            let chat_key = if mode == Mode::Shadow {
                format!("edots-shadow:{chat}")
            } else {
                chat.clone()
            };
            let answer = e
                .handle(Incoming {
                    text,
                    source: source(&src),
                    chat: chat_key,
                    task_id: task,
                })
                .await?;
            if mode == Mode::Live {
                e.ops
                    .send_message(&chat, &answer.text)
                    .await
                    .context("send the answer")?;
                for f in &answer.files {
                    if let Err(err) = e.ops.send_file(&chat, f, "").await {
                        tracing::warn!("file {} not sent: {err}", f.display());
                    }
                }
            }
            println!(
                "{}",
                serde_json::json!({"task": answer.task_id, "status": answer.status, "text": answer.text})
            );
        }
        Cmd::Serve { port, mode } => serve::run(Arc::new(engine(mode).await?), port).await?,
        Cmd::Agents => {
            let e = engine(Mode::Offline).await?;
            for a in e.agents().await {
                println!("{:<10} {:<6} {}", a.name, a.tier.as_str(), a.role);
            }
        }
        Cmd::McpToken {
            client,
            scopes,
            revoke,
        } => {
            let cfg = EdotsConfig::load(&EdotsConfig::find_root())?;
            let w = WorkerClient::from_env(&cfg)?;
            let body = if revoke {
                serde_json::json!({"client": client})
            } else {
                let list: Vec<&str> = scopes
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                serde_json::json!({"client": client, "scopes": list})
            };
            let path = if revoke {
                "/api/edots/mcp/revoke"
            } else {
                "/api/edots/mcp/tokens"
            };
            let v = w
                .ok(edots_core::worker::Method::POST, path, Some(&body))
                .await?;
            println!("{v}");
        }
        Cmd::Check => {
            let cfg = EdotsConfig::load(&EdotsConfig::find_root())?;
            println!(
                "agents: {}, actions: {}, repo: {}",
                cfg.agents.len(),
                cfg.actions.len(),
                cfg.repo
            );
            let e = engine(Mode::Offline).await?;
            println!("{}", serde_json::to_string_pretty(&e.router.status())?);
            match WorkerClient::from_env(&cfg) {
                Ok(w) => match WorkerStore::new(w).tasks("", 1).await {
                    Ok(_) => println!("worker: /api/edots answers"),
                    Err(err) => println!("worker: {err}"),
                },
                Err(err) => println!("worker: {err}"),
            }
        }
    }
    Ok(())
}
