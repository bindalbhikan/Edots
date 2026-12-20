//! The task board's rows (D1 migration `services/app_api/migrations/0016_edots.sql`).

use serde::{Deserialize, Serialize};

/// Where a task came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Telegram,
    App,
    Schedule,
    Mcp,
    Cli,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::App => "app",
            Self::Schedule => "schedule",
            Self::Mcp => "mcp",
            Self::Cli => "cli",
        }
    }
}

/// Where a task stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Working,
    WaitingYou,
    WaitingRun,
    Done,
    Failed,
    Stopped,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::WaitingYou => "waiting_you",
            Self::WaitingRun => "waiting_run",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::Working | Self::WaitingYou | Self::WaitingRun)
    }
}

/// One request the owner made, or one scheduled job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub source: Source,
    /// The chat the answer goes to (Telegram chat id, app user id, MCP client name).
    pub chat: String,
    pub status: TaskStatus,
    pub created: i64,
    pub updated: i64,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub cost_usd: f64,
}

/// What kind of step an agent took.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Plan,
    Thought,
    ToolCall,
    ToolResult,
    Report,
    Check,
    Answer,
    Error,
}

/// One step a coordinator or sub-agent took (the task page shows them in order).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub task_id: String,
    /// "coordinator", or the sub-agent's name ("ajio", "myntra" ...).
    pub agent: String,
    pub kind: StepKind,
    pub text: String,
    pub at: i64,
}

/// A runner (an `agent.toml` action, a GitHub Actions run) started for a task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub task_id: String,
    pub action: String,
    pub workflow: String,
    pub inputs: serde_json::Value,
    #[serde(default)]
    pub github_run_id: Option<u64>,
    /// queued, in_progress, success, failure, cancelled
    pub status: String,
    pub started: i64,
    #[serde(default)]
    pub finished: Option<i64>,
}

/// An outward step waiting for the owner's yes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub task_id: String,
    pub action: String,
    pub inputs: serde_json::Value,
    /// What it will touch, in plain words ("raises 37 SPF claims on AJIO").
    pub summary: String,
    /// pending, approved, rejected, expired
    pub status: String,
    pub expires: i64,
}

/// A standing rule the owner gave in their own words (never written from portal text, a file or a model).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub text: String,
    /// "all", an action name or a portal name.
    pub scope: String,
    pub created: i64,
}

/// Model tier of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Sorting a message, pulling out names and dates (local Gemma first).
    Tiny,
    /// Sub-agent tool steps.
    Fast,
    /// Coordinator plan, final answer and the self-check.
    Smart,
    /// Hard tasks the owner marks "best" (paid keys only).
    Strong,
}

impl Tier {
    pub const ALL: [Tier; 4] = [Tier::Tiny, Tier::Fast, Tier::Smart, Tier::Strong];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tiny => "tiny",
            Self::Fast => "fast",
            Self::Smart => "smart",
            Self::Strong => "strong",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// A sub-agent: settings, not code (`agent.toml` [edots.agents.*] defaults, D1 `agent_profile` rows on top).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentProfile {
    pub name: String,
    /// What it owns and what to watch for, in plain words.
    pub role: String,
    /// Tool names it may use.
    #[serde(default)]
    pub tools: Vec<String>,
    /// `agent.toml` [actions] it may start (only its own).
    #[serde(default)]
    pub actions: Vec<String>,
    /// Portals whose docs and accounts it may touch.
    #[serde(default)]
    pub portals: Vec<String>,
    #[serde(default = "default_tier")]
    pub tier: Tier,
    /// Model calls a day for this agent.
    #[serde(default = "default_daily_calls")]
    pub daily_calls: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// A built-in default (agent.toml) rather than a row the owner added.
    #[serde(default)]
    pub builtin: bool,
}

fn default_tier() -> Tier {
    Tier::Fast
}
fn default_daily_calls() -> u32 {
    200
}
fn yes() -> bool {
    true
}

/// The owner's provider order for one tier (D1 `agent_ai_priority`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Priority {
    pub tier: Tier,
    pub providers: Vec<ProviderSwitch>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderSwitch {
    pub name: String,
    #[serde(default = "yes")]
    pub on: bool,
}

/// One model call, for the cost and health views (D1 `agent_llm_call`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LlmCall {
    pub task_id: String,
    pub agent: String,
    pub provider: String,
    pub model: String,
    /// The key's id ("env:1", an app key id), never the key.
    pub key_id: String,
    pub tier: Tier,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
    pub ms: u64,
    /// ok, rate_limited, refused, error, timeout, bad_output
    pub outcome: String,
    pub at: i64,
}

/// A long-term note the agent learned (D1 `agent_note`, shared with the Python agent).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    /// preference, fact, known_issue, decision, incident
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// One earlier exchange in a chat, for follow-ups.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub at: i64,
    pub q: String,
    pub a: String,
}

/// A task with its steps, runs and approvals (the task page).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskPage {
    pub task: Task,
    pub steps: Vec<Step>,
    pub runs: Vec<RunRecord>,
    pub approvals: Vec<Approval>,
}

/// One call of a recipe: a tool and its arguments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecipeStep {
    pub tool: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

/// A job that worked, saved by name (docs/edots/plan.md, Recipes): its tool calls in order, re-run by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub steps: Vec<RecipeStep>,
    /// The task it was saved from.
    #[serde(default)]
    pub task_id: String,
}
