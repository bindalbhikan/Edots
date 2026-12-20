//! The connectors as the agent sees them: which are usable, their tools and modes, and running one tool.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use edots_tools::{ToolCtx, ToolOutput};
use serde_json::Value;

use crate::builtin::{self, Env};
use crate::mcp::McpClient;
use crate::model::{Connector, Mode, ToolInfo};
use crate::store::ConnectorStore;

const TOOL_CACHE: Duration = Duration::from_secs(600);

pub struct Hub {
    pub store: Arc<dyn ConnectorStore>,
    http: reqwest::Client,
    tools: Mutex<HashMap<String, (Instant, Vec<ToolInfo>)>>,
}

impl Hub {
    pub fn new(store: Arc<dyn ConnectorStore>) -> Self {
        Self {
            store,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(90))
                .user_agent("edots")
                .build()
                .unwrap_or_default(),
            tools: Mutex::new(HashMap::new()),
        }
    }

    /// Connectors the agent may use now: enabled and connected; session portals with a client whatever their login
    /// state (their status tool says when a login ended).
    pub async fn usable(&self) -> Result<Vec<Connector>> {
        Ok(self
            .store
            .list()
            .await?
            .into_iter()
            .filter(|c| {
                if builtin::is_session(&c.kind) {
                    c.enabled && !crate::portal::workings(&c.kind).is_empty()
                } else {
                    c.usable()
                }
            })
            .collect())
    }

    pub async fn find(&self, id: &str) -> Result<Connector> {
        let all = self.store.list().await?;
        let c = all
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| anyhow!("no connector {id}: call connector_tools to see them"))?;
        if !c.enabled {
            bail!("{id} is switched off by the owner");
        }
        if !builtin::is_session(&c.kind) && c.status != "connected" {
            bail!(
                "{id} is not connected ({}): the owner connects it in the ULTRON app (eDots > Connectors)",
                c.status
            );
        }
        Ok(c)
    }

    /// A connector's tools (an MCP server's list is read at most every 10 minutes). With `save`, the list is
    /// saved for the app.
    pub async fn tools_of(&self, c: &Connector, save: bool) -> Result<Vec<ToolInfo>> {
        if let Some(b) = builtin::of(&c.kind) {
            let t = b.tools(c);
            if save {
                let _ = self.store.save_tools(&c.id, &t, "").await;
            }
            return Ok(t);
        }
        if !save
            && let Ok(m) = self.tools.lock()
            && let Some((at, t)) = m.get(&c.id)
            && at.elapsed() < TOOL_CACHE
        {
            return Ok(t.clone());
        }
        let read = async {
            let a = self.store.access(&c.id).await?;
            let url = if a.url.is_empty() {
                c.url.clone()
            } else {
                a.url.clone()
            };
            McpClient::connect(&url, a.auth_header())
                .await?
                .list_tools()
                .await
        }
        .await;
        match read {
            Ok(t) => {
                if let Ok(mut m) = self.tools.lock() {
                    m.insert(c.id.clone(), (Instant::now(), t.clone()));
                }
                if save {
                    let _ = self.store.save_tools(&c.id, &t, "").await;
                }
                Ok(t)
            }
            Err(e) => {
                if save {
                    let _ = self.store.save_tools(&c.id, &[], &format!("{e:#}")).await;
                }
                Err(e)
            }
        }
    }

    /// One tool and its mode for this connector.
    pub async fn tool(&self, c: &Connector, name: &str) -> Result<(ToolInfo, Mode)> {
        let tools = self.tools_of(c, false).await?;
        let t = tools
            .into_iter()
            .find(|t| t.name == name)
            .ok_or_else(|| anyhow!("{} has no tool {name}: call connector_tools", c.id))?;
        let mode = t.mode(c.tools.get(name).map(String::as_str));
        Ok((t, mode))
    }

    /// Runs a tool now (its mode was checked by the caller).
    pub async fn execute(
        &self,
        c: &Connector,
        tool: &str,
        args: Value,
        ctx: Option<&ToolCtx>,
        workdir: &Path,
    ) -> Result<ToolOutput> {
        if let Some(b) = builtin::of(&c.kind) {
            let access = if builtin::is_session(&c.kind) {
                Default::default()
            } else {
                self.store.access(&c.id).await?
            };
            let env = Env {
                ctx,
                workdir: workdir.to_path_buf(),
                http: &self.http,
            };
            return b.call(c, &access, tool, args, &env).await;
        }
        let a = self.store.access(&c.id).await?;
        let url = if a.url.is_empty() {
            c.url.clone()
        } else {
            a.url.clone()
        };
        let client = McpClient::connect(&url, a.auth_header()).await?;
        let (text, failed) = client.call_tool(tool, args).await?;
        if failed {
            bail!("{} {tool} answered with an error: {text}", c.id);
        }
        Ok(ToolOutput::text(text))
    }
}
