//! Where the task board is kept: the [`Store`] trait, and [`MemStore`] (tests, `edots ask --offline`).
//! Production uses [`crate::WorkerStore`] (D1 through the Telegram worker).

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use crate::model::*;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The row changed since it was read (a save with an old revision).
    #[error("changed meanwhile (now revision {0}): reload and try again")]
    Conflict(i64),
    #[error("not found: {0}")]
    NotFound(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type StoreResult<T> = Result<T, StoreError>;

/// The task board and the agent's settings. Every method is one small read or write.
#[async_trait]
pub trait Store: Send + Sync {
    async fn create_task(&self, task: &Task) -> StoreResult<()>;
    async fn update_task(&self, task: &Task) -> StoreResult<()>;
    async fn task(&self, id: &str) -> StoreResult<TaskPage>;
    /// Newest first; `status` filters ("" = all).
    async fn tasks(&self, status: &str, limit: usize) -> StoreResult<Vec<Task>>;
    async fn add_step(&self, step: &Step) -> StoreResult<()>;
    async fn put_run(&self, run: &RunRecord) -> StoreResult<()>;
    async fn put_approval(&self, approval: &Approval) -> StoreResult<()>;
    async fn approvals(&self, status: &str) -> StoreResult<Vec<Approval>>;
    async fn rules(&self) -> StoreResult<Vec<Rule>>;
    /// The owner's agent rows (built-in defaults come from agent.toml, not from here).
    async fn profiles(&self) -> StoreResult<Vec<AgentProfile>>;
    async fn put_profile(&self, profile: &AgentProfile) -> StoreResult<()>;
    /// The owner's order for a tier, if saved.
    async fn priority(&self, tier: Tier) -> StoreResult<Option<Priority>>;
    /// Saves an order; `revision` is the one the caller read (0 = none saved yet). Returns the new revision.
    async fn put_priority(&self, priority: &Priority) -> StoreResult<i64>;
    async fn reset_priority(&self, tier: Tier) -> StoreResult<()>;
    async fn log_call(&self, call: &LlmCall) -> StoreResult<()>;
    /// Cost in US$ of today's model calls (IST day), for the budget.
    async fn spent_today(&self) -> StoreResult<f64>;
    /// Takes one unit of a daily counter if `used < limit`; false when it is used up.
    async fn claim_quota(&self, key: &str, limit: u32) -> StoreResult<bool>;
    async fn notes(&self) -> StoreResult<Vec<Note>>;
    async fn put_note(&self, note: &Note) -> StoreResult<()>;
    async fn turns(&self, chat: &str, limit: usize) -> StoreResult<Vec<Turn>>;
    async fn add_turn(&self, chat: &str, turn: &Turn) -> StoreResult<()>;
    async fn recipes(&self) -> StoreResult<Vec<Recipe>>;
    async fn put_recipe(&self, recipe: &Recipe) -> StoreResult<()>;
    /// The scopes of an MCP client token (by its SHA-256 hash), None when unknown or revoked.
    async fn mcp_scopes(&self, token_hash: &str) -> StoreResult<Option<(String, Vec<String>)>>;
}

#[derive(Default)]
struct Inner {
    tasks: Vec<Task>,
    steps: Vec<Step>,
    runs: Vec<RunRecord>,
    approvals: Vec<Approval>,
    rules: Vec<Rule>,
    profiles: Vec<AgentProfile>,
    priority: HashMap<Tier, Priority>,
    calls: Vec<LlmCall>,
    quota: HashMap<String, u32>,
    notes: Vec<Note>,
    turns: HashMap<String, Vec<Turn>>,
    tokens: HashMap<String, (String, Vec<String>)>,
    recipes: Vec<Recipe>,
}

/// Everything in memory: tests and offline runs.
#[derive(Default)]
pub struct MemStore {
    inner: Mutex<Inner>,
}

impl MemStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds a rule (tests; in production rules come only from the owner's messages through the worker).
    pub fn add_rule(&self, rule: Rule) {
        self.lock().rules.push(rule);
    }

    /// Adds an MCP client token (tests).
    pub fn add_mcp_token(&self, token: &str, client: &str, scopes: &[&str]) {
        self.lock().tokens.insert(
            crate::sha256_hex(token),
            (
                client.into(),
                scopes.iter().map(|s| s.to_string()).collect(),
            ),
        );
    }

    pub fn steps_of(&self, task_id: &str) -> Vec<Step> {
        self.lock()
            .steps
            .iter()
            .filter(|s| s.task_id == task_id)
            .cloned()
            .collect()
    }

    pub fn calls(&self) -> Vec<LlmCall> {
        self.lock().calls.clone()
    }
}

#[async_trait]
impl Store for MemStore {
    async fn create_task(&self, task: &Task) -> StoreResult<()> {
        self.lock().tasks.push(task.clone());
        Ok(())
    }

    async fn update_task(&self, task: &Task) -> StoreResult<()> {
        let mut g = self.lock();
        match g.tasks.iter_mut().find(|t| t.id == task.id) {
            Some(t) => {
                *t = task.clone();
                Ok(())
            }
            None => Err(StoreError::NotFound(task.id.clone())),
        }
    }

    async fn task(&self, id: &str) -> StoreResult<TaskPage> {
        let g = self.lock();
        let task = g
            .tasks
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(id.into()))?;
        Ok(TaskPage {
            task,
            steps: g
                .steps
                .iter()
                .filter(|s| s.task_id == id)
                .cloned()
                .collect(),
            runs: g.runs.iter().filter(|r| r.task_id == id).cloned().collect(),
            approvals: g
                .approvals
                .iter()
                .filter(|a| a.task_id == id)
                .cloned()
                .collect(),
        })
    }

    async fn tasks(&self, status: &str, limit: usize) -> StoreResult<Vec<Task>> {
        let g = self.lock();
        Ok(g.tasks
            .iter()
            .rev()
            .filter(|t| status.is_empty() || t.status.as_str() == status)
            .take(limit)
            .cloned()
            .collect())
    }

    async fn add_step(&self, step: &Step) -> StoreResult<()> {
        self.lock().steps.push(step.clone());
        Ok(())
    }

    async fn put_run(&self, run: &RunRecord) -> StoreResult<()> {
        let mut g = self.lock();
        match g.runs.iter_mut().find(|r| r.id == run.id) {
            Some(r) => *r = run.clone(),
            None => g.runs.push(run.clone()),
        }
        Ok(())
    }

    async fn put_approval(&self, approval: &Approval) -> StoreResult<()> {
        let mut g = self.lock();
        match g.approvals.iter_mut().find(|a| a.id == approval.id) {
            Some(a) => *a = approval.clone(),
            None => g.approvals.push(approval.clone()),
        }
        Ok(())
    }

    async fn approvals(&self, status: &str) -> StoreResult<Vec<Approval>> {
        Ok(self
            .lock()
            .approvals
            .iter()
            .filter(|a| status.is_empty() || a.status == status)
            .cloned()
            .collect())
    }

    async fn rules(&self) -> StoreResult<Vec<Rule>> {
        Ok(self.lock().rules.clone())
    }

    async fn profiles(&self) -> StoreResult<Vec<AgentProfile>> {
        Ok(self.lock().profiles.clone())
    }

    async fn put_profile(&self, profile: &AgentProfile) -> StoreResult<()> {
        let mut g = self.lock();
        match g.profiles.iter_mut().find(|p| p.name == profile.name) {
            Some(p) => *p = profile.clone(),
            None => g.profiles.push(profile.clone()),
        }
        Ok(())
    }

    async fn priority(&self, tier: Tier) -> StoreResult<Option<Priority>> {
        Ok(self.lock().priority.get(&tier).cloned())
    }

    async fn put_priority(&self, priority: &Priority) -> StoreResult<i64> {
        let mut g = self.lock();
        let current = g.priority.get(&priority.tier).map_or(0, |p| p.revision);
        if current != priority.revision {
            return Err(StoreError::Conflict(current));
        }
        let mut saved = priority.clone();
        saved.revision = current + 1;
        g.priority.insert(priority.tier, saved);
        Ok(current + 1)
    }

    async fn reset_priority(&self, tier: Tier) -> StoreResult<()> {
        self.lock().priority.remove(&tier);
        Ok(())
    }

    async fn log_call(&self, call: &LlmCall) -> StoreResult<()> {
        self.lock().calls.push(call.clone());
        Ok(())
    }

    async fn spent_today(&self) -> StoreResult<f64> {
        let since = crate::now() - 86_400;
        Ok(self
            .lock()
            .calls
            .iter()
            .filter(|c| c.at >= since)
            .map(|c| c.cost_usd)
            .sum())
    }

    async fn claim_quota(&self, key: &str, limit: u32) -> StoreResult<bool> {
        let mut g = self.lock();
        let used = g.quota.entry(key.to_string()).or_insert(0);
        if *used >= limit {
            return Ok(false);
        }
        *used += 1;
        Ok(true)
    }

    async fn notes(&self) -> StoreResult<Vec<Note>> {
        Ok(self.lock().notes.clone())
    }

    async fn put_note(&self, note: &Note) -> StoreResult<()> {
        let mut g = self.lock();
        match g.notes.iter_mut().find(|n| n.id == note.id) {
            Some(n) => *n = note.clone(),
            None => g.notes.push(note.clone()),
        }
        Ok(())
    }

    async fn turns(&self, chat: &str, limit: usize) -> StoreResult<Vec<Turn>> {
        let g = self.lock();
        let all = g.turns.get(chat).cloned().unwrap_or_default();
        let skip = all.len().saturating_sub(limit);
        Ok(all.into_iter().skip(skip).collect())
    }

    async fn add_turn(&self, chat: &str, turn: &Turn) -> StoreResult<()> {
        self.lock()
            .turns
            .entry(chat.to_string())
            .or_default()
            .push(turn.clone());
        Ok(())
    }

    async fn recipes(&self) -> StoreResult<Vec<Recipe>> {
        Ok(self.lock().recipes.clone())
    }

    async fn put_recipe(&self, recipe: &Recipe) -> StoreResult<()> {
        let mut g = self.lock();
        match g.recipes.iter_mut().find(|r| r.name == recipe.name) {
            Some(r) => *r = recipe.clone(),
            None => g.recipes.push(recipe.clone()),
        }
        Ok(())
    }

    async fn mcp_scopes(&self, token_hash: &str) -> StoreResult<Option<(String, Vec<String>)>> {
        Ok(self.lock().tokens.get(token_hash).cloned())
    }
}
