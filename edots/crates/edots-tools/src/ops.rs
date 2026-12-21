//! What the tools do outside eDots, behind one trait so tests and shadow runs never touch the world:
//! [`LiveOps`] (the worker's `/api/run` and `/api/approval`, GitHub's runs API, Telegram's Bot API),
//! [`ShadowOps`] (reads only: nothing is started, proposed or sent) and [`FakeOps`] (tests).

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use edots_core::WorkerClient;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A GitHub Actions run, as the tools show it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunInfo {
    pub id: u64,
    pub workflow: String,
    /// queued, in_progress, completed
    pub status: String,
    /// success, failure, cancelled, skipped (when completed)
    #[serde(default)]
    pub conclusion: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub event: String,
}

#[async_trait]
pub trait Ops: Send + Sync {
    /// Starts an `auto` action (only makes a report) at once. Returns what the worker said.
    async fn run_action(&self, action: &str, inputs: &Value, chat: &str) -> Result<String>;
    /// Starts one of eDots's own workflows (agent.toml [edots.actions], read-only) on main.
    async fn dispatch(&self, workflow: &str, inputs: &Value) -> Result<String>;
    /// Sends the owner an Approve / Reject card for an action; returns the approval id.
    async fn propose(
        &self,
        action: &str,
        inputs: &Value,
        summary: &str,
        chat: &str,
    ) -> Result<String>;
    /// The newest runs of a workflow (newest first).
    async fn runs(&self, workflow: &str, limit: usize) -> Result<Vec<RunInfo>>;
    async fn run(&self, id: u64) -> Result<RunInfo>;
    /// Cancels a GitHub run (the owner stopped its task). Nothing happens in shadow or tests.
    async fn cancel_run(&self, _id: u64) -> Result<()> {
        Ok(())
    }
    /// A message to the chat.
    async fn send_message(&self, chat: &str, text: &str) -> Result<()>;
    /// A file to the chat.
    async fn send_file(&self, chat: &str, path: &Path, caption: &str) -> Result<()>;
    /// True when nothing outward really happens (shadow or test).
    fn is_shadow(&self) -> bool {
        false
    }
}

/// The real world.
pub struct LiveOps {
    worker: WorkerClient,
    repo: String,
    github_token: String,
    telegram_token: String,
    http: reqwest::Client,
}

impl LiveOps {
    pub fn new(
        worker: WorkerClient,
        repo: &str,
        github_token: &str,
        telegram_token: &str,
    ) -> Result<Self> {
        Ok(Self {
            worker,
            repo: repo.into(),
            github_token: github_token.into(),
            telegram_token: telegram_token.into(),
            http: reqwest::Client::builder().user_agent("edots").build()?,
        })
    }

    async fn github(&self, path: &str) -> Result<Value> {
        if self.github_token.is_empty() {
            return Err(anyhow!("GITHUB_TOKEN is not set: runs cannot be read"));
        }
        let res = self
            .http
            .get(format!("https://api.github.com/repos/{}{path}", self.repo))
            .bearer_auth(&self.github_token)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("GitHub")?;
        let status = res.status();
        let v: Value = res.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(anyhow!("GitHub {path}: {status}"));
        }
        Ok(v)
    }

    async fn telegram(&self, method: &str, form: reqwest::multipart::Form) -> Result<()> {
        if self.telegram_token.is_empty() {
            return Err(anyhow!("TELEGRAM_BOT_TOKEN is not set"));
        }
        let res = self
            .http
            .post(format!(
                "https://api.telegram.org/bot{}/{method}",
                self.telegram_token
            ))
            .multipart(form)
            .send()
            .await
            .context("Telegram")?;
        if !res.status().is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(anyhow!(
                "Telegram {method}: {}",
                body.chars().take(200).collect::<String>()
            ));
        }
        Ok(())
    }
}

fn run_info(v: &Value) -> RunInfo {
    RunInfo {
        id: v["id"].as_u64().unwrap_or(0),
        workflow: v["path"]
            .as_str()
            .and_then(|p| p.rsplit('/').next())
            .unwrap_or_default()
            .to_string(),
        status: v["status"].as_str().unwrap_or_default().into(),
        conclusion: v["conclusion"].as_str().map(String::from),
        created_at: v["created_at"].as_str().unwrap_or_default().into(),
        event: v["event"].as_str().unwrap_or_default().into(),
    }
}

#[async_trait]
impl Ops for LiveOps {
    async fn cancel_run(&self, id: u64) -> Result<()> {
        if self.github_token.is_empty() {
            return Err(anyhow!("GITHUB_TOKEN is not set"));
        }
        let res = self
            .http
            .post(format!(
                "https://api.github.com/repos/{}/actions/runs/{id}/cancel",
                self.repo
            ))
            .bearer_auth(&self.github_token)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("GitHub")?;
        // 409: the run already finished
        if !(res.status().is_success() || res.status().as_u16() == 409) {
            return Err(anyhow!("GitHub did not cancel run {id}: {}", res.status()));
        }
        Ok(())
    }

    async fn dispatch(&self, workflow: &str, inputs: &Value) -> Result<String> {
        if self.github_token.is_empty() {
            return Err(anyhow!(
                "GITHUB_TOKEN is not set: {workflow} cannot be started"
            ));
        }
        let res = self
            .http
            .post(format!(
                "https://api.github.com/repos/{}/actions/workflows/{workflow}/dispatches",
                self.repo
            ))
            .bearer_auth(&self.github_token)
            .header("Accept", "application/vnd.github+json")
            .json(&json!({"ref": "main", "inputs": inputs}))
            .send()
            .await
            .context("GitHub")?;
        if res.status().as_u16() != 204 {
            let body = res.text().await.unwrap_or_default();
            return Err(anyhow!(
                "GitHub did not start {workflow}: {}",
                body.chars().take(200).collect::<String>()
            ));
        }
        Ok(format!("{workflow} started"))
    }

    async fn run_action(&self, action: &str, inputs: &Value, chat: &str) -> Result<String> {
        let v = self
            .worker
            .ok(
                Method::POST,
                "/api/run",
                Some(&json!({"action": action, "inputs": inputs, "chat_id": chat})),
            )
            .await?;
        Ok(v.to_string())
    }

    async fn propose(
        &self,
        action: &str,
        inputs: &Value,
        summary: &str,
        chat: &str,
    ) -> Result<String> {
        let v = self
            .worker
            .ok(
                Method::POST,
                "/api/approval",
                Some(&json!({"action": action, "inputs": inputs, "summary": summary, "chat_id": chat})),
            )
            .await?;
        v["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow!("the worker gave no approval id"))
    }

    async fn runs(&self, workflow: &str, limit: usize) -> Result<Vec<RunInfo>> {
        let v = self
            .github(&format!(
                "/actions/workflows/{workflow}/runs?per_page={}",
                limit.clamp(1, 20)
            ))
            .await?;
        Ok(v["workflow_runs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(run_info)
            .collect())
    }

    async fn run(&self, id: u64) -> Result<RunInfo> {
        Ok(run_info(
            &self.github(&format!("/actions/runs/{id}")).await?,
        ))
    }

    async fn send_message(&self, chat: &str, text: &str) -> Result<()> {
        if let Some(id) = app_request(chat) {
            // the app's answer: the worker saves it on the request (once; files go first)
            let failed = text.starts_with("FAILED: ");
            let answer: String = text
                .trim_start_matches("FAILED: ")
                .chars()
                .take(12_000)
                .collect();
            self.worker
                .send(
                    Method::PUT,
                    &format!("/api/app/chat/job/{id}"),
                    &json!({"status": if failed { "failed" } else { "completed" }, "answer": answer}),
                )
                .await?;
            return Ok(());
        }
        // Telegram takes 4,096 characters a message. The first part answers the owner's own message (EDOTS_REPLY_TO,
        // set by the workflow), so a late answer still shows which question it is for.
        let reply_to = reply_to();
        for (i, part) in split_text(text, 4000).into_iter().enumerate() {
            let mut form = reqwest::multipart::Form::new()
                .text("chat_id", chat.to_string())
                .text("text", part)
                .text("disable_web_page_preview", "true");
            if i == 0
                && let Some(id) = reply_to
            {
                form = form.text(
                    "reply_parameters",
                    json!({"message_id": id, "allow_sending_without_reply": true}).to_string(),
                );
            }
            self.telegram("sendMessage", form).await?;
        }
        Ok(())
    }

    async fn send_file(&self, chat: &str, path: &Path, caption: &str) -> Result<()> {
        let bytes = tokio::fs::read(path)
            .await
            .with_context(|| format!("read {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        if let Some(id) = app_request(chat) {
            use base64::Engine as _;
            let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
            self.worker
                .send(
                    Method::PUT,
                    &format!("/api/app/chat/job/{id}/file"),
                    &json!({"name": name, "data": data, "caption": caption.chars().take(200).collect::<String>()}),
                )
                .await?;
            return Ok(());
        }
        let form = reqwest::multipart::Form::new()
            .text("chat_id", chat.to_string())
            .text("caption", caption.chars().take(1000).collect::<String>())
            .part(
                "document",
                reqwest::multipart::Part::bytes(bytes).file_name(name),
            );
        self.telegram("sendDocument", form).await
    }
}

/// The app chat request an "app:<user>:<request>" chat answers (worker/agent.js /api/app/chat), or None for a
/// Telegram chat.
pub fn app_request(chat: &str) -> Option<&str> {
    let rest = chat.strip_prefix("app:")?;
    let (_, id) = rest.rsplit_once(':')?;
    (id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')).then_some(id)
}

/// The owner's Telegram message this run answers (EDOTS_REPLY_TO), if any.
pub fn reply_to() -> Option<i64> {
    std::env::var("EDOTS_REPLY_TO")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|v| *v > 0)
}

/// The conversation a chat's memory belongs to: an app chat's is "app:<user>" (one per person, not per message),
/// with a shadow run's "edots-shadow:" kept in front; any other chat is its own.
pub fn conversation(chat: &str) -> String {
    let (front, rest) = match chat.strip_prefix("edots-shadow:") {
        Some(r) => ("edots-shadow:", r),
        None => ("", chat),
    };
    match (rest.strip_prefix("app:"), app_request(rest)) {
        (Some(inner), Some(id)) => format!(
            "{front}app:{}",
            inner.trim_end_matches(id).trim_end_matches(':')
        ),
        _ => chat.to_string(),
    }
}

/// Splits a long text at line ends into parts of at most `max` characters.
pub fn split_text(text: &str, max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for line in text.split_inclusive('\n') {
        if cur.chars().count() + line.chars().count() > max && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
        if line.chars().count() > max {
            let chars: Vec<char> = line.chars().collect();
            for c in chars.chunks(max) {
                parts.push(c.iter().collect());
            }
        } else {
            cur.push_str(line);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

/// What a shadow or test run did instead of acting.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Run(String, Value),
    Proposed(String, Value, String),
    Message(String, String),
    File(String, String),
}

/// Shadow runs: reads go to `reads` (GitHub runs), nothing outward happens; what would have happened is recorded.
pub struct ShadowOps {
    reads: Option<Box<dyn Ops>>,
    pub done: Mutex<Vec<Done>>,
}

impl ShadowOps {
    pub fn new(reads: Option<Box<dyn Ops>>) -> Self {
        Self {
            reads,
            done: Mutex::new(Vec::new()),
        }
    }

    fn push(&self, d: Done) {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).push(d);
    }

    pub fn done(&self) -> Vec<Done> {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait]
impl Ops for ShadowOps {
    async fn dispatch(&self, workflow: &str, inputs: &Value) -> Result<String> {
        self.push(Done::Run(workflow.into(), inputs.clone()));
        Ok(format!("shadow run: {workflow} was not started"))
    }

    async fn run_action(&self, action: &str, inputs: &Value, _chat: &str) -> Result<String> {
        self.push(Done::Run(action.into(), inputs.clone()));
        Ok(format!(
            "shadow run: {action} was not started (the Python agent answers this message)"
        ))
    }

    async fn propose(
        &self,
        action: &str,
        inputs: &Value,
        summary: &str,
        _chat: &str,
    ) -> Result<String> {
        self.push(Done::Proposed(
            action.into(),
            inputs.clone(),
            summary.into(),
        ));
        Ok(format!("shadow-{}", edots_core::new_id()))
    }

    async fn runs(&self, workflow: &str, limit: usize) -> Result<Vec<RunInfo>> {
        match &self.reads {
            Some(r) => r.runs(workflow, limit).await,
            None => Ok(Vec::new()),
        }
    }

    async fn run(&self, id: u64) -> Result<RunInfo> {
        match &self.reads {
            Some(r) => r.run(id).await,
            None => Err(anyhow!("run {id} not known in a shadow run without GitHub")),
        }
    }

    async fn send_message(&self, chat: &str, text: &str) -> Result<()> {
        self.push(Done::Message(chat.into(), text.into()));
        Ok(())
    }

    async fn send_file(&self, chat: &str, path: &Path, _caption: &str) -> Result<()> {
        self.push(Done::File(chat.into(), path.display().to_string()));
        Ok(())
    }

    fn is_shadow(&self) -> bool {
        true
    }
}

/// Tests: canned runs, everything outward recorded.
#[derive(Default)]
pub struct FakeOps {
    pub runs: Mutex<Vec<RunInfo>>,
    pub done: Mutex<Vec<Done>>,
}

impl FakeOps {
    pub fn with_runs(runs: Vec<RunInfo>) -> Self {
        Self {
            runs: Mutex::new(runs),
            done: Mutex::new(Vec::new()),
        }
    }

    pub fn done(&self) -> Vec<Done> {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait]
impl Ops for FakeOps {
    async fn dispatch(&self, workflow: &str, inputs: &Value) -> Result<String> {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Done::Run(workflow.into(), inputs.clone()));
        Ok(format!("{workflow} started"))
    }

    async fn run_action(&self, action: &str, inputs: &Value, _chat: &str) -> Result<String> {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Done::Run(action.into(), inputs.clone()));
        Ok(json!({"ok": true, "workflow": format!("{action}.yml")}).to_string())
    }

    async fn propose(
        &self,
        action: &str,
        inputs: &Value,
        summary: &str,
        _chat: &str,
    ) -> Result<String> {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Done::Proposed(
                action.into(),
                inputs.clone(),
                summary.into(),
            ));
        Ok("ap1".into())
    }

    async fn runs(&self, workflow: &str, limit: usize) -> Result<Vec<RunInfo>> {
        Ok(self
            .runs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|r| r.workflow == workflow)
            .take(limit)
            .cloned()
            .collect())
    }

    async fn run(&self, id: u64) -> Result<RunInfo> {
        self.runs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("no run {id}"))
    }

    async fn send_message(&self, chat: &str, text: &str) -> Result<()> {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Done::Message(chat.into(), text.into()));
        Ok(())
    }

    async fn send_file(&self, chat: &str, path: &Path, _caption: &str) -> Result<()> {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Done::File(chat.into(), path.display().to_string()));
        Ok(())
    }
}
