//! The Telegram worker (bindal-telegram-bot) as eDots's way into D1 and Telegram: [`WorkerClient`] makes the calls
//! (bearer `DASHBOARD_TOKEN`, the same token the Python agent uses), [`WorkerStore`] is the task board on its
//! `/api/edots/*` routes (worker/edots.js, tables `edots_*` of migration 0016). Notes and chat turns use the routes
//! the Python agent already uses (`/api/memory/*`), so both agents share one memory.

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
pub use reqwest::Method;
use reqwest::StatusCode;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::model::*;
use crate::store::{Store, StoreError, StoreResult};

/// Calls to the worker.
#[derive(Clone)]
pub struct WorkerClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl WorkerClient {
    pub fn new(base: &str, token: &str) -> Result<Self> {
        if base.is_empty() || token.is_empty() {
            return Err(anyhow!(
                "the worker address or token is not set (agent.toml [worker]: DASHBOARD_URL, DASHBOARD_TOKEN)"
            ));
        }
        Ok(Self {
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .user_agent("edots")
                .build()?,
        })
    }

    /// From the variables agent.toml [worker] names (DASHBOARD_URL / DASHBOARD_TOKEN, as the Python agent).
    pub fn from_env(cfg: &crate::EdotsConfig) -> Result<Self> {
        Self::new(
            &std::env::var(&cfg.worker_url_env).unwrap_or_default(),
            &std::env::var(&cfg.worker_token_env).unwrap_or_default(),
        )
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// One call; returns the status and the JSON body (Null when the body is empty or not JSON).
    pub async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value)> {
        let mut req = self
            .http
            .request(method, format!("{}{}", self.base, path))
            .bearer_auth(&self.token);
        if let Some(b) = body {
            req = req.json(b);
        }
        let res = req.send().await.with_context(|| format!("worker {path}"))?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    /// A call that must succeed; the JSON body.
    pub async fn ok(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        let (status, v) = self.call(method, path, body).await?;
        if !status.is_success() {
            let why = v.get("error").and_then(Value::as_str).unwrap_or("");
            return Err(anyhow!("worker {path}: {status} {why}"));
        }
        Ok(v)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(serde_json::from_value(
            self.ok(Method::GET, path, None).await?,
        )?)
    }

    pub async fn send<B: Serialize>(&self, method: Method, path: &str, body: &B) -> Result<Value> {
        self.ok(method, path, Some(&serde_json::to_value(body)?))
            .await
    }
}

/// The task board in D1, through the worker.
#[derive(Clone)]
pub struct WorkerStore {
    w: WorkerClient,
}

impl WorkerStore {
    pub fn new(w: WorkerClient) -> Self {
        Self { w }
    }

    pub fn client(&self) -> &WorkerClient {
        &self.w
    }
}

fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn field<T: DeserializeOwned>(v: &Value, key: &str) -> StoreResult<T> {
    serde_json::from_value(v.get(key).cloned().unwrap_or(Value::Null))
        .map_err(|e| StoreError::Other(anyhow!("worker answer, {key}: {e}")))
}

#[async_trait]
impl Store for WorkerStore {
    async fn create_task(&self, task: &Task) -> StoreResult<()> {
        self.w.send(Method::POST, "/api/edots/tasks", task).await?;
        Ok(())
    }

    async fn update_task(&self, task: &Task) -> StoreResult<()> {
        self.w
            .send(
                Method::PUT,
                &format!("/api/edots/tasks/{}", enc(&task.id)),
                task,
            )
            .await?;
        Ok(())
    }

    async fn task(&self, id: &str) -> StoreResult<TaskPage> {
        let (status, v) = self
            .w
            .call(Method::GET, &format!("/api/edots/tasks/{}", enc(id)), None)
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Err(StoreError::NotFound(id.into()));
        }
        serde_json::from_value(v).map_err(|e| StoreError::Other(anyhow!("task page: {e}")))
    }

    async fn tasks(&self, status: &str, limit: usize) -> StoreResult<Vec<Task>> {
        let v = self
            .w
            .ok(
                Method::GET,
                &format!("/api/edots/tasks?status={}&limit={limit}", enc(status)),
                None,
            )
            .await?;
        field(&v, "tasks")
    }

    async fn add_step(&self, step: &Step) -> StoreResult<()> {
        self.w.send(Method::POST, "/api/edots/steps", step).await?;
        Ok(())
    }

    async fn put_run(&self, run: &RunRecord) -> StoreResult<()> {
        self.w
            .send(
                Method::PUT,
                &format!("/api/edots/runs/{}", enc(&run.id)),
                run,
            )
            .await?;
        Ok(())
    }

    async fn put_approval(&self, approval: &Approval) -> StoreResult<()> {
        self.w
            .send(
                Method::PUT,
                &format!("/api/edots/approvals/{}", enc(&approval.id)),
                approval,
            )
            .await?;
        Ok(())
    }

    async fn approvals(&self, status: &str) -> StoreResult<Vec<Approval>> {
        let v = self
            .w
            .ok(
                Method::GET,
                &format!("/api/edots/approvals?status={}", enc(status)),
                None,
            )
            .await?;
        field(&v, "approvals")
    }

    async fn rules(&self) -> StoreResult<Vec<Rule>> {
        let v = self.w.ok(Method::GET, "/api/edots/rules", None).await?;
        field(&v, "rules")
    }

    async fn profiles(&self) -> StoreResult<Vec<AgentProfile>> {
        let v = self.w.ok(Method::GET, "/api/edots/profiles", None).await?;
        field(&v, "profiles")
    }

    async fn put_profile(&self, profile: &AgentProfile) -> StoreResult<()> {
        self.w
            .send(
                Method::PUT,
                &format!("/api/edots/profiles/{}", enc(&profile.name)),
                profile,
            )
            .await?;
        Ok(())
    }

    async fn priority(&self, tier: Tier) -> StoreResult<Option<Priority>> {
        let (status, v) = self
            .w
            .call(
                Method::GET,
                &format!("/api/edots/priority/{}", tier.as_str()),
                None,
            )
            .await?;
        if status == StatusCode::NOT_FOUND || v.get("priority").is_none_or(Value::is_null) {
            return Ok(None);
        }
        field(&v, "priority")
    }

    async fn put_priority(&self, priority: &Priority) -> StoreResult<i64> {
        let (status, v) = self
            .w
            .call(
                Method::PUT,
                &format!("/api/edots/priority/{}", priority.tier.as_str()),
                Some(&serde_json::to_value(priority).map_err(|e| StoreError::Other(e.into()))?),
            )
            .await?;
        if status == StatusCode::CONFLICT {
            return Err(StoreError::Conflict(
                v.get("revision").and_then(Value::as_i64).unwrap_or(0),
            ));
        }
        if !status.is_success() {
            return Err(StoreError::Other(anyhow!("save priority: {status}")));
        }
        field(&v, "revision")
    }

    async fn reset_priority(&self, tier: Tier) -> StoreResult<()> {
        self.w
            .ok(
                Method::DELETE,
                &format!("/api/edots/priority/{}", tier.as_str()),
                None,
            )
            .await?;
        Ok(())
    }

    async fn log_call(&self, call: &LlmCall) -> StoreResult<()> {
        self.w.send(Method::POST, "/api/edots/calls", call).await?;
        Ok(())
    }

    async fn spent_today(&self) -> StoreResult<f64> {
        let v = self.w.ok(Method::GET, "/api/edots/spent", None).await?;
        Ok(v.get("usd").and_then(Value::as_f64).unwrap_or(0.0))
    }

    async fn claim_quota(&self, key: &str, limit: u32) -> StoreResult<bool> {
        let v = self
            .w
            .ok(
                Method::POST,
                "/api/edots/quota",
                Some(&json!({"key": key, "limit": limit})),
            )
            .await?;
        Ok(v.get("ok").and_then(Value::as_bool).unwrap_or(false))
    }

    async fn notes(&self) -> StoreResult<Vec<Note>> {
        let v = self.w.ok(Method::GET, "/api/memory/notes", None).await?;
        field(&v, "notes")
    }

    async fn put_note(&self, note: &Note) -> StoreResult<()> {
        let now = crate::now();
        self.w
            .ok(
                Method::PUT,
                &format!("/api/memory/notes/{}", enc(&note.id)),
                Some(&json!({"kind": note.kind, "text": note.text, "tags": note.tags, "source": "edots",
                             "created": now, "updated": now})),
            )
            .await?;
        Ok(())
    }

    async fn turns(&self, chat: &str, limit: usize) -> StoreResult<Vec<Turn>> {
        let v = self
            .w
            .ok(
                Method::GET,
                &format!("/api/memory/chats/{}", enc(chat)),
                None,
            )
            .await?;
        let all: Vec<Turn> = field(&v, "turns")?;
        let skip = all.len().saturating_sub(limit);
        Ok(all.into_iter().skip(skip).collect())
    }

    async fn add_turn(&self, chat: &str, turn: &Turn) -> StoreResult<()> {
        self.w
            .ok(
                Method::POST,
                &format!("/api/memory/chats/{}", enc(chat)),
                Some(&json!({"at": turn.at, "q": turn.q, "a": turn.a, "keep": 20})),
            )
            .await?;
        Ok(())
    }

    async fn recipes(&self) -> StoreResult<Vec<Recipe>> {
        let v = self.w.ok(Method::GET, "/api/edots/recipes", None).await?;
        field(&v, "recipes")
    }

    async fn put_recipe(&self, recipe: &Recipe) -> StoreResult<()> {
        self.w
            .send(
                Method::PUT,
                &format!("/api/edots/recipes/{}", enc(&recipe.name)),
                recipe,
            )
            .await?;
        Ok(())
    }

    async fn mcp_scopes(&self, token_hash: &str) -> StoreResult<Option<(String, Vec<String>)>> {
        let (status, v) = self
            .w
            .call(
                Method::POST,
                "/api/edots/mcp/verify",
                Some(&json!({"hash": token_hash})),
            )
            .await?;
        if !status.is_success() {
            return Ok(None);
        }
        Ok(Some((field(&v, "client")?, field(&v, "scopes")?)))
    }
}
