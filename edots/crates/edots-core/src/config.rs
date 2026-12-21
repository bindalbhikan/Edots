//! eDots' settings from the repo's `agent.toml` (no secrets): [company], [github], [worker], [knowledge],
//! [actions] (the only workflows any agent may start) and [edots] (sub-agents, model priority, limits, commands).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::model::{AgentProfile, Tier};

/// One entry of agent.toml [actions].
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Action {
    pub workflow: String,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub about: String,
    /// Only makes a report: runs at once when asked. Every other action waits for the owner's Approve.
    #[serde(default)]
    pub auto: bool,
    /// eDots' own action (agent.toml [edots.actions]): eDots starts its workflow itself; the worker and the Python
    /// agent do not know it. Only `auto` ones are allowed.
    #[serde(default, skip)]
    pub own: bool,
}

/// A known command: words that go straight to an action, no model.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Command {
    pub words: Vec<String>,
    pub action: String,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

/// Limits that hold whatever an agent's settings say (docs/edots/plan.md, Coordinator and sub-agent roles).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub parallel_per_task: usize,
    pub total: usize,
    pub steps_per_agent: usize,
    pub tokens_per_agent: u64,
    pub tokens_per_task: u64,
    /// US$ a day across paid providers; at the cap only free providers are used.
    pub daily_budget_usd: f64,
    /// Seconds a task may take before the coordinator answers from what it has.
    pub task_seconds: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            parallel_per_task: 4,
            total: 8,
            steps_per_agent: 25,
            tokens_per_agent: 120_000,
            tokens_per_task: 400_000,
            daily_budget_usd: 0.0,
            task_seconds: 600,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct Raw {
    #[serde(default)]
    company: RawCompany,
    #[serde(default)]
    github: RawGithub,
    #[serde(default)]
    worker: RawWorker,
    #[serde(default)]
    knowledge: RawKnowledge,
    #[serde(default)]
    actions: BTreeMap<String, Action>,
    #[serde(default)]
    edots: RawEdots,
}

#[derive(Debug, Default, Deserialize)]
struct RawCompany {
    #[serde(default)]
    name: String,
    #[serde(default)]
    about: String,
    #[serde(default)]
    owner_note: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawGithub {
    #[serde(default)]
    repo: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawWorker {
    url_env: Option<String>,
    token_env: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawKnowledge {
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawEdots {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    agents: BTreeMap<String, RawAgent>,
    #[serde(default)]
    model: RawModel,
    #[serde(default)]
    limits: Option<Limits>,
    #[serde(default)]
    commands: Vec<Command>,
    #[serde(default)]
    actions: BTreeMap<String, Action>,
}

#[derive(Debug, Default, Deserialize)]
struct RawModel {
    #[serde(default)]
    priority: HashMap<String, Vec<String>>,
    #[serde(default)]
    models: HashMap<String, HashMap<String, String>>,
    #[serde(default)]
    prices: HashMap<String, [f64; 2]>,
}

#[derive(Debug, Deserialize)]
struct RawAgent {
    role: String,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    actions: Vec<String>,
    #[serde(default)]
    portals: Vec<String>,
    #[serde(default)]
    tier: Option<Tier>,
    #[serde(default)]
    daily_calls: Option<u32>,
}

/// Everything eDots reads from agent.toml.
#[derive(Clone, Debug)]
pub struct EdotsConfig {
    pub root: PathBuf,
    pub name: String,
    pub company: String,
    pub company_about: String,
    pub owner_note: String,
    pub repo: String,
    pub worker_url_env: String,
    pub worker_token_env: String,
    pub knowledge_paths: Vec<String>,
    pub actions: BTreeMap<String, Action>,
    /// The built-in sub-agents (AJIO, Myntra, Flipkart, Reports, Stock, Runs, Analyst).
    pub agents: Vec<AgentProfile>,
    /// Default provider order per tier; the owner's order in D1 comes first.
    pub priority: HashMap<Tier, Vec<String>>,
    /// Model per provider and tier, where the owner fixed one ("groq" -> {"fast": "openai/gpt-oss-20b"}).
    pub models: HashMap<String, HashMap<String, String>>,
    /// US$ per million tokens (input, output) by model id.
    pub prices: HashMap<String, [f64; 2]>,
    pub limits: Limits,
    pub commands: Vec<Command>,
}

/// The default order (owner, 21 Dec 2026): OpenRouter, Workers AI, Groq and NVIDIA first, paid ones next (used
/// only once a key is set), Gemini last.
pub const DEFAULT_PRIORITY: [&str; 9] = [
    "openrouter",
    "cloudflare",
    "groq",
    "nvidia",
    "deepseek",
    "openai",
    "anthropic",
    "local",
    "google",
];

impl EdotsConfig {
    /// Reads `<root>/agent.toml`.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("agent.toml");
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(root, &text)
    }

    /// The repo root: EDOTS_ROOT, else the first folder up from here that holds agent.toml.
    pub fn find_root() -> PathBuf {
        if let Ok(r) = std::env::var("EDOTS_ROOT") {
            return PathBuf::from(r);
        }
        let mut dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        loop {
            if dir.join("agent.toml").is_file() {
                return dir;
            }
            if !dir.pop() {
                return PathBuf::from(".");
            }
        }
    }

    pub fn parse(root: &Path, text: &str) -> Result<Self> {
        let raw: Raw = toml::from_str(text).context("agent.toml")?;
        let mut priority: HashMap<Tier, Vec<String>> = HashMap::new();
        for tier in Tier::ALL {
            let list = raw
                .edots
                .model
                .priority
                .get(tier.as_str())
                .or_else(|| raw.edots.model.priority.get("all"))
                .cloned()
                .unwrap_or_else(|| default_priority(tier));
            priority.insert(tier, list);
        }
        let mut agents: Vec<AgentProfile> = raw
            .edots
            .agents
            .into_iter()
            .map(|(name, a)| AgentProfile {
                name,
                role: a.role,
                tools: a.tools,
                actions: a.actions,
                portals: a.portals,
                tier: a.tier.unwrap_or(Tier::Fast),
                daily_calls: a.daily_calls.unwrap_or(200),
                enabled: true,
                builtin: true,
            })
            .collect();
        if agents.is_empty() {
            agents = builtin_agents();
        }
        let mut actions = raw.actions;
        for (name, mut a) in raw.edots.actions {
            // eDots' own actions only read (they run without the owner's tap) and never shadow a shared one
            if !a.auto || actions.contains_key(&name) {
                continue;
            }
            a.own = true;
            actions.insert(name, a);
        }
        Ok(Self {
            root: root.to_path_buf(),
            name: raw.edots.name.unwrap_or_else(|| "eDots".into()),
            company: raw.company.name,
            company_about: raw.company.about,
            owner_note: raw.company.owner_note,
            repo: raw.github.repo,
            worker_url_env: raw.worker.url_env.unwrap_or_else(|| "DASHBOARD_URL".into()),
            worker_token_env: raw
                .worker
                .token_env
                .unwrap_or_else(|| "DASHBOARD_TOKEN".into()),
            knowledge_paths: if raw.knowledge.paths.is_empty() {
                vec!["docs/knowledge".into()]
            } else {
                raw.knowledge.paths
            },
            actions,
            agents,
            priority,
            models: raw.edots.model.models,
            prices: raw.edots.model.prices,
            limits: raw.edots.limits.unwrap_or_default(),
            commands: raw.edots.commands,
        })
    }

    pub fn agent(&self, name: &str) -> Option<&AgentProfile> {
        self.agents.iter().find(|a| a.name == name)
    }
}

/// The tiny tier tries the local model first; the strong tier only paid providers.
pub fn default_priority(tier: Tier) -> Vec<String> {
    let mut list: Vec<String> = DEFAULT_PRIORITY.iter().map(|s| s.to_string()).collect();
    match tier {
        Tier::Tiny => {
            list.retain(|p| p != "local");
            list.insert(0, "local".into());
        }
        Tier::Strong => list.retain(|p| matches!(p.as_str(), "anthropic" | "openai" | "deepseek")),
        _ => {}
    }
    list
}

fn agent(
    name: &str,
    role: &str,
    tools: &[&str],
    actions: &[&str],
    portals: &[&str],
) -> AgentProfile {
    AgentProfile {
        name: name.into(),
        role: role.into(),
        tools: tools.iter().map(|s| s.to_string()).collect(),
        actions: actions.iter().map(|s| s.to_string()).collect(),
        portals: portals.iter().map(|s| s.to_string()).collect(),
        tier: Tier::Fast,
        daily_calls: 200,
        enabled: true,
        builtin: true,
    }
}

/// The 7 built-in sub-agents, used when agent.toml has no [edots.agents.*].
pub fn builtin_agents() -> Vec<AgentProfile> {
    const RUN: &[&str] = &[
        "start_runner",
        "wait_run",
        "run_status",
        "propose",
        "knowledge_search",
        "docs_search",
        "api_search",
        "recall",
        "drive_files",
        "drive_read",
        "read_file",
        "portal_logins",
    ];
    let with = |extra: &[&'static str]| -> Vec<&'static str> {
        let mut v: Vec<&'static str> = Vec::new();
        for t in RUN.iter().chain(extra.iter()) {
            if !v.contains(t) {
                v.push(t);
            }
        }
        v
    };
    vec![
        agent(
            "ajio",
            "AJIO: TAT, SPF claims, pickup tickets, ERP to OMSGuru returns and the AJIO reports.",
            &with(&[]),
            &["ajiotat", "ajiospf", "ajioads"],
            &["ajio"],
        ),
        agent(
            "myntra",
            "Myntra: SPF, VMS, calculator, grouping, ads, zero TD, image update and courier OTPs.",
            &with(&[]),
            &[
                "myntraspf",
                "vms",
                "mycalc",
                "myntraads",
                "myntrazerotd",
                "myntraotp",
                "myntratat",
                "myntraexp",
                "myntrapay",
                "myntrareports",
            ],
            &["myntra"],
        ),
        agent(
            "flipkart",
            "Flipkart: TAT, price (Final TP), listing file and calculator.",
            &with(&[]),
            &["fktat", "fkprice", "fklisting", "fkcalc"],
            &["flipkart"],
        ),
        agent(
            "reports",
            "Reports: sale, business report, P&L, payment recon, MIS, return analysis and rating review.",
            &with(&["read_file", "write_xlsx", "run_query"]),
            &[
                "sale",
                "morning",
                "evening",
                "weekly",
                "mis",
                "returns",
                "ratingreview",
                "reports",
                "mastersheet",
            ],
            &["myntra", "ajio", "flipkart"],
        ),
        agent(
            "stock",
            "Stock: stock-out alert, ready stock, inventory push and retry, dead and slow stock, listing health.",
            &with(&["read_file"]),
            &[
                "stock",
                "readystock",
                "invpush",
                "invretry",
                "deadstock",
                "stockupdate",
                "listings",
                "sla",
                "labels",
            ],
            &["omsguru"],
        ),
        agent(
            "runs",
            "Runs: reads finished runs, explains a failure and its fix, checks the portal logins (portal_logins has the \
             last login check per portal; the logins action runs a fresh one).",
            &[
                "portal_logins",
                "run_status",
                "wait_run",
                "start_runner",
                "knowledge_search",
                "recall",
                "drive_files",
                "drive_read",
                "read_file",
            ],
            &["logins"],
            &[],
        ),
        agent(
            "analyst",
            "Analyst: answers a question no working covers from saved files, public web pages and searches, with a \
             table or an Excel file.",
            &[
                "read_file",
                "write_xlsx",
                "knowledge_search",
                "docs_search",
                "web_search",
                "web_read",
                "browser_read",
                "drive_files",
                "drive_read",
                "api_search",
                "portal_call",
                "run_query",
                "start_runner",
                "wait_run",
                "run_status",
                "recall",
            ],
            &["scrape"],
            &[],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_real_agent_toml() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let cfg = EdotsConfig::load(&root).expect("agent.toml");
        assert_eq!(cfg.repo, "bindalbhikan/Ultron");
        assert!(cfg.actions["sale"].auto);
        assert!(!cfg.actions["ajiospf"].auto);
        assert_eq!(cfg.agents.len(), 7);
        // every built-in agent's actions exist in [actions]
        for a in &cfg.agents {
            for act in &a.actions {
                assert!(
                    cfg.actions.contains_key(act),
                    "{} names unknown action {act}",
                    a.name
                );
            }
        }
        assert_eq!(cfg.priority[&Tier::Fast][0], "openrouter");
        assert_eq!(
            cfg.priority[&Tier::Fast].last().map(String::as_str),
            Some("google")
        );
        assert_eq!(cfg.priority[&Tier::Tiny][0], "local");
        assert!(cfg.actions["scrape"].own && cfg.actions["scrape"].auto);
        assert!(!cfg.actions["sale"].own);
    }

    #[test]
    fn edots_section_overrides_defaults() {
        let cfg = EdotsConfig::parse(
            Path::new("."),
            r#"
[edots.model.priority]
smart = ["google", "groq"]
[edots.agents.meesho]
role = "Meesho orders"
tools = ["recall"]
[edots.limits]
parallel_per_task = 2
"#,
        )
        .expect("parse");
        assert_eq!(cfg.priority[&Tier::Smart], vec!["google", "groq"]);
        assert_eq!(cfg.agents.len(), 1);
        assert_eq!(cfg.limits.parallel_per_task, 2);
        assert_eq!(cfg.limits.total, 8);
    }
}
