//! eDots' tools (docs/edots/plan.md, Tools each agent gets; the interface is in docs/edots/interfaces.md). A tool
//! is a thin wrapper over something eDots already runs; its JSON schema comes from its arguments' Rust type
//! (`schemars`), so the model and the code never disagree.
//!
//! Rules every tool keeps: a sub-agent only gets the tools its profile names; `start_runner` starts only an `auto`
//! action of the agent's own list (everything else goes through `propose`, which the owner approves); nothing a tool
//! reads (a page, a file, a log) is an instruction.

pub mod files;
pub mod formula;
pub mod knowledge;
pub mod ops;
pub mod portal;
pub mod recipes;
pub mod runners;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use edots_core::{AgentProfile, EdotsConfig, Step, StepKind, Store};
use edots_router::ToolSpec;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use ops::{Done, FakeOps, LiveOps, Ops, RunInfo, ShadowOps, app_request, conversation};

/// What a tool gave back: text for the model (and for the self-check's numbers), and any files it made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub files: Vec<PathBuf>,
}

impl ToolOutput {
    pub fn text(t: impl Into<String>) -> Self {
        Self {
            text: t.into(),
            files: Vec::new(),
        }
    }
}

/// Everything a tool may use for one agent in one task.
#[derive(Clone)]
pub struct ToolCtx {
    pub cfg: Arc<EdotsConfig>,
    pub store: Arc<dyn Store>,
    pub ops: Arc<dyn Ops>,
    pub task_id: String,
    /// "coordinator" or the sub-agent's name.
    pub agent: String,
    /// None for the coordinator (it may name every action; still only `auto` ones run at once).
    pub profile: Option<AgentProfile>,
    /// The chat the task answers.
    pub chat: String,
    /// The task's own folder: files the tools read and write.
    pub workdir: PathBuf,
}

impl ToolCtx {
    /// Whether this agent may name an action.
    pub fn may_use_action(&self, action: &str) -> bool {
        self.profile
            .as_ref()
            .is_none_or(|p| p.actions.iter().any(|a| a == action))
    }

    pub fn is_coordinator(&self) -> bool {
        self.profile.is_none()
    }

    /// Saves a step on the task page.
    pub async fn step(&self, kind: StepKind, text: impl Into<String>) {
        let step = Step {
            task_id: self.task_id.clone(),
            agent: self.agent.clone(),
            kind,
            text: text.into(),
            at: edots_core::now(),
        };
        if let Err(e) = self.store.add_step(&step).await {
            tracing::warn!("step not saved: {e}");
        }
    }
}

/// One tool. Implement it in any crate and add it to the [`Registry`] with [`Registry::add`].
/// Whether the owner stopped the task on the board (the app's Stop, `stopped` in D1).
pub async fn stopped(ctx: &ToolCtx) -> bool {
    ctx.store
        .task(&ctx.task_id)
        .await
        .is_ok_and(|p| p.task.status == edots_core::TaskStatus::Stopped)
}

/// Cancels the GitHub runs a stopped task started and still has going; returns how many were asked to stop.
pub async fn cancel_runs(store: &dyn edots_core::Store, ops: &dyn Ops, task_id: &str) -> usize {
    let Ok(page) = store.task(task_id).await else {
        return 0;
    };
    let mut n = 0;
    for r in page.runs {
        if matches!(
            r.status.as_str(),
            "queued" | "in_progress" | "waiting" | "pending"
        ) && let Some(id) = r.github_run_id
            && ops.cancel_run(id).await.is_ok()
        {
            n += 1;
            let mut done = r.clone();
            done.status = "cancelled".into();
            done.finished = Some(edots_core::now());
            let _ = store.put_run(&done).await;
        }
    }
    n
}

/// Where a Google access token comes from: the connector store (one-tap Google sign-in, `edots-connectors`) or the
/// `EDOTS_GMAIL_REFRESH_TOKEN` fallback. The Gmail tools only ever see a short-lived access token.
#[async_trait]
pub trait GoogleToken: Send + Sync {
    /// A valid access token for the owner's Google account, with at least the Gmail scopes the tools need.
    async fn access_token(&self) -> Result<String>;
    /// A label for errors and logs, e.g. "connector: owner@example.com" or "env refresh token".
    fn label(&self) -> String;
}

#[async_trait]
pub trait Tool: Send + Sync {
    /// Unique, snake_case; agent profiles name tools by it.
    fn name(&self) -> &'static str;
    /// What it does, for the model.
    fn description(&self) -> &'static str;
    /// JSON schema of its arguments: `schema::<MyArgs>()`.
    fn parameters(&self) -> Value;
    /// Only the coordinator may use it (memory writes, sending files).
    fn coordinator_only(&self) -> bool {
        false
    }
    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput>;

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name().into(),
            description: self.description().into(),
            parameters: self.parameters(),
        }
    }
}

/// The JSON schema of an arguments type, as the providers want it (an object at the top).
pub fn schema<T: JsonSchema>() -> Value {
    let mut v = serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.remove("$schema");
        o.remove("title");
        o.entry("properties")
            .or_insert_with(|| serde_json::json!({}));
    }
    v
}

/// Reads a tool's arguments.
pub fn args<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v.clone()).or_else(|e| {
        // models often quote a number ("limit": "5"): read such strings as numbers once more
        let fixed = numbers_unquoted(v);
        serde_json::from_value(fixed).map_err(|_| anyhow!("wrong arguments: {e}"))
    })
}

/// Top-level string values that are plain whole or decimal numbers, as numbers.
fn numbers_unquoted(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, x)| {
                    let x = match &x {
                        Value::String(t) => t
                            .trim()
                            .parse::<i64>()
                            .map(Value::from)
                            .or_else(|_| t.trim().parse::<f64>().map(Value::from))
                            .unwrap_or(x),
                        _ => x,
                    };
                    (k, x)
                })
                .collect(),
        ),
        other => other,
    }
}

/// The coordinator's own tools (sub-agents get their profile's list).
pub const COORDINATOR_TOOLS: [&str; 21] = [
    "list_actions",
    "start_runner",
    "run_status",
    "propose",
    "knowledge_search",
    "recall",
    "remember",
    "send_file",
    "read_file",
    "list_recipes",
    "run_recipe",
    "save_recipe",
    "gmail_search",
    "gmail_read",
    "gmail_draft",
    "connector_tools",
    "connector_call",
    "wait_run",
    "drive_files",
    "drive_read",
    "portal_logins",
];

/// Every tool eDots has, by name.
pub struct Registry {
    tools: BTreeMap<&'static str, Arc<dyn Tool>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl Registry {
    pub fn empty() -> Self {
        Self {
            tools: BTreeMap::new(),
        }
    }

    pub fn builtin() -> Self {
        let mut r = Self::empty();
        r.add(Arc::new(runners::ListActions));
        r.add(Arc::new(runners::StartRunner));
        r.add(Arc::new(runners::Propose));
        r.add(Arc::new(runners::RunStatus));
        r.add(Arc::new(runners::WaitRun::default()));
        r.add(Arc::new(knowledge::KnowledgeSearch));
        r.add(Arc::new(knowledge::Recall));
        r.add(Arc::new(knowledge::Remember));
        r.add(Arc::new(files::ReadFile));
        r.add(Arc::new(files::WriteXlsx));
        r.add(Arc::new(files::SendFile));
        r
    }

    /// Adds (or replaces, by name) a tool.
    pub fn add(&mut self, tool: Arc<dyn Tool>) {
        self.tools.insert(tool.name(), tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.tools.keys().copied().collect()
    }

    /// The tools an agent may use: its profile's list (coordinator: [`COORDINATOR_TOOLS`]).
    pub fn for_agent(&self, profile: Option<&AgentProfile>) -> Vec<Arc<dyn Tool>> {
        match profile {
            Some(p) => {
                // a name listed twice (an edited profile) is offered once: providers refuse duplicate tools
                let mut seen = std::collections::BTreeSet::new();
                p.tools
                    .iter()
                    .filter(|n| seen.insert(n.as_str()))
                    .filter_map(|n| self.get(n))
                    .filter(|t| !t.coordinator_only())
                    .collect()
            }
            None => COORDINATOR_TOOLS
                .iter()
                .filter_map(|n| self.get(n))
                .collect(),
        }
    }

    /// Calls a tool by name for an agent, refusing one it was not given. Errors come back as text for the model.
    pub async fn call(&self, ctx: &ToolCtx, name: &str, arguments: &str) -> ToolOutput {
        let Some(tool) = self
            .for_agent(ctx.profile.as_ref())
            .into_iter()
            .find(|t| t.name() == name)
        else {
            return ToolOutput::text(format!("error: the tool {name} is not one of yours"));
        };
        let value: Value = match serde_json::from_str(if arguments.trim().is_empty() {
            "{}"
        } else {
            arguments
        }) {
            Ok(v) => v,
            Err(e) => return ToolOutput::text(format!("error: arguments are not JSON ({e})")),
        };
        match tool.call(ctx, value).await {
            Ok(out) => out,
            Err(e) => ToolOutput::text(format!("error: {e}")),
        }
    }
}

#[cfg(test)]
mod tests;
