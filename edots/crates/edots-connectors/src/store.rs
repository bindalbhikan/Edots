//! The connectors in D1, through the worker's `/api/edots/connectors*` routes (docs/edots/connectors.md):
//! [`WorkerConnectors`] for real, [`MemConnectors`] for tests.

use std::collections::BTreeMap;
use std::sync::Mutex;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use edots_core::WorkerClient;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::model::{Access, Call, Connector, ToolInfo};

#[async_trait]
pub trait ConnectorStore: Send + Sync {
    /// Every connector row (saved ones and the worker's not-yet-saved portal rows).
    async fn list(&self) -> Result<Vec<Connector>>;
    /// A short-lived token and the address for one connector.
    async fn access(&self, id: &str) -> Result<Access>;
    /// The tool list the agent read, for the app.
    async fn save_tools(&self, id: &str, tools: &[ToolInfo], error: &str) -> Result<()>;
    /// A write call waiting for Approve; its id.
    async fn create_call(&self, call: &Call) -> Result<String>;
    async fn get_call(&self, id: &str) -> Result<Call>;
    /// pending -> running, once; Err when it already ran.
    async fn claim_call(&self, id: &str) -> Result<Call>;
    async fn finish_call(&self, id: &str, ok: bool, result: &str) -> Result<()>;
}

pub struct WorkerConnectors {
    w: WorkerClient,
}

impl WorkerConnectors {
    pub fn new(w: WorkerClient) -> Self {
        Self { w }
    }
}

fn why(v: &Value) -> String {
    v["error"].as_str().unwrap_or("").to_string()
}

fn call_of(v: &Value) -> Result<Call> {
    Ok(serde_json::from_value(
        v.get("call").cloned().unwrap_or_else(|| v.clone()),
    )?)
}

#[async_trait]
impl ConnectorStore for WorkerConnectors {
    async fn list(&self) -> Result<Vec<Connector>> {
        let v = self
            .w
            .ok(Method::GET, "/api/edots/connectors", None)
            .await?;
        Ok(serde_json::from_value(
            v.get("connectors").cloned().unwrap_or(json!([])),
        )?)
    }

    async fn access(&self, id: &str) -> Result<Access> {
        let (status, v) = self
            .w
            .call(
                Method::POST,
                &format!("/api/edots/connectors/{id}/access"),
                Some(&json!({})),
            )
            .await?;
        if status == StatusCode::CONFLICT {
            bail!(
                "{id} needs the owner to connect it again in the ULTRON app (eDots > Connectors): {}",
                why(&v)
            );
        }
        if !status.is_success() {
            bail!(
                "{id}: the worker could not give a token ({status} {})",
                why(&v)
            );
        }
        Ok(serde_json::from_value(v)?)
    }

    async fn save_tools(&self, id: &str, tools: &[ToolInfo], error: &str) -> Result<()> {
        let list: Vec<Value> = tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "read_only": t.read_only, "locked": t.locked}))
            .collect();
        self.w
            .ok(
                Method::PUT,
                &format!("/api/edots/connectors/{id}/tools"),
                Some(&json!({"tools": list, "error": error})),
            )
            .await?;
        Ok(())
    }

    async fn create_call(&self, call: &Call) -> Result<String> {
        let v = self
            .w
            .ok(
                Method::POST,
                "/api/edots/connectors/calls",
                Some(
                    &json!({"connector": call.connector, "tool": call.tool, "args": call.args,
                             "summary": call.summary, "task_id": call.task_id, "chat": call.chat}),
                ),
            )
            .await?;
        v["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow!("the worker gave no call id"))
    }

    async fn get_call(&self, id: &str) -> Result<Call> {
        call_of(
            &self
                .w
                .ok(
                    Method::GET,
                    &format!("/api/edots/connectors/calls/{id}"),
                    None,
                )
                .await?,
        )
    }

    async fn claim_call(&self, id: &str) -> Result<Call> {
        let (status, v) = self
            .w
            .call(
                Method::POST,
                &format!("/api/edots/connectors/calls/{id}/claim"),
                Some(&json!({})),
            )
            .await?;
        if status == StatusCode::CONFLICT {
            bail!("call {id} already ran (or is running): not run again");
        }
        if !status.is_success() {
            bail!("call {id}: {status} {}", why(&v));
        }
        call_of(&v)
    }

    async fn finish_call(&self, id: &str, ok: bool, result: &str) -> Result<()> {
        self.w
            .ok(
                Method::PUT,
                &format!("/api/edots/connectors/calls/{id}"),
                Some(&json!({"status": if ok {"done"} else {"failed"}, "result": result})),
            )
            .await?;
        Ok(())
    }
}

/// In memory, for tests.
#[derive(Default)]
pub struct MemConnectors {
    pub connectors: Mutex<Vec<Connector>>,
    pub access: Mutex<BTreeMap<String, Access>>,
    pub tools: Mutex<BTreeMap<String, Vec<ToolInfo>>>,
    pub calls: Mutex<BTreeMap<String, Call>>,
}

impl MemConnectors {
    pub fn with(connectors: Vec<Connector>) -> Self {
        Self {
            connectors: Mutex::new(connectors),
            ..Default::default()
        }
    }
    pub fn set_access(&self, id: &str, a: Access) {
        if let Ok(mut m) = self.access.lock() {
            m.insert(id.into(), a);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
    m.lock().map_err(|_| anyhow!("lock poisoned"))
}

#[async_trait]
impl ConnectorStore for MemConnectors {
    async fn list(&self) -> Result<Vec<Connector>> {
        Ok(lock(&self.connectors)?.clone())
    }
    async fn access(&self, id: &str) -> Result<Access> {
        lock(&self.access)?
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("{id} is not connected"))
    }
    async fn save_tools(&self, id: &str, tools: &[ToolInfo], _error: &str) -> Result<()> {
        lock(&self.tools)?.insert(id.into(), tools.to_vec());
        Ok(())
    }
    async fn create_call(&self, call: &Call) -> Result<String> {
        let mut calls = lock(&self.calls)?;
        let id = format!("c{}", calls.len() + 1);
        let mut c = call.clone();
        c.id = id.clone();
        c.status = "pending".into();
        calls.insert(id.clone(), c);
        Ok(id)
    }
    async fn get_call(&self, id: &str) -> Result<Call> {
        lock(&self.calls)?
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("no call {id}"))
    }
    async fn claim_call(&self, id: &str) -> Result<Call> {
        let mut calls = lock(&self.calls)?;
        let c = calls.get_mut(id).ok_or_else(|| anyhow!("no call {id}"))?;
        if c.status != "pending" {
            bail!("call {id} already ran (or is running): not run again");
        }
        c.status = "running".into();
        Ok(c.clone())
    }
    async fn finish_call(&self, id: &str, ok: bool, result: &str) -> Result<()> {
        let mut calls = lock(&self.calls)?;
        let c = calls.get_mut(id).ok_or_else(|| anyhow!("no call {id}"))?;
        c.status = if ok { "done" } else { "failed" }.into();
        c.result = result.into();
        Ok(())
    }
}
