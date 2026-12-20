//! A small MCP client for remote servers (streamable HTTP, protocol 2025-06-18): `initialize`, `tools/list` (with
//! paging) and `tools/call`. Answers may come as JSON or as an SSE stream; the `Mcp-Session-Id` the server gives is
//! sent back on every later request. Only https servers (plain http only to this machine, for tests).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::{Value, json};

use crate::model::ToolInfo;

pub const PROTOCOL: &str = "2025-06-18";
/// The most text one tool answer gives the model.
pub const MAX_TEXT: usize = 20_000;
const MAX_BODY: usize = 4_000_000;

pub struct McpClient {
    http: reqwest::Client,
    url: String,
    auth: Option<(String, String)>,
    session: Mutex<Option<String>>,
    protocol: Mutex<String>,
    next: AtomicU64,
}

/// https only; http only to localhost (tests).
pub fn check_url(raw: &str) -> Result<url::Url> {
    let u = url::Url::parse(raw).with_context(|| format!("not an address: {raw}"))?;
    let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    match u.scheme() {
        "https" => Ok(u),
        "http" if local => Ok(u),
        _ => bail!("an MCP server must be https: {raw}"),
    }
}

impl McpClient {
    /// Connects: `initialize`, then the `initialized` notification.
    pub async fn connect(url: &str, auth: Option<(String, String)>) -> Result<Self> {
        check_url(url)?;
        let c = Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(90))
                .user_agent("edots")
                .build()?,
            url: url.to_string(),
            auth,
            session: Mutex::new(None),
            protocol: Mutex::new(PROTOCOL.into()),
            next: AtomicU64::new(1),
        };
        let init = c
            .rpc(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL,
                    "capabilities": {},
                    "clientInfo": {"name": "eDots", "version": env!("CARGO_PKG_VERSION")}
                }),
            )
            .await
            .context("MCP initialize")?;
        if let Some(p) = init["protocolVersion"].as_str()
            && let Ok(mut g) = c.protocol.lock()
        {
            *g = p.to_string();
        }
        c.notify("notifications/initialized").await?;
        Ok(c)
    }

    fn request(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut r = self
            .http
            .post(&self.url)
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .json(body);
        if let Ok(p) = self.protocol.lock() {
            r = r.header("MCP-Protocol-Version", p.as_str());
        }
        if let Some((k, v)) = &self.auth {
            r = r.header(k.as_str(), v.as_str());
        }
        if let Ok(s) = self.session.lock()
            && let Some(id) = s.as_ref()
        {
            r = r.header("Mcp-Session-Id", id.as_str());
        }
        r
    }

    async fn notify(&self, method: &str) -> Result<()> {
        let res = self
            .request(&json!({"jsonrpc": "2.0", "method": method}))
            .send()
            .await
            .with_context(|| format!("MCP {method}"))?;
        if !res.status().is_success() {
            bail!("MCP {method}: {}", res.status());
        }
        Ok(())
    }

    /// One JSON-RPC request; its `result`.
    pub async fn rpc(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let res = self
            .request(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .send()
            .await
            .with_context(|| format!("MCP {method}"))?;
        let status = res.status();
        if let Some(s) = res
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            && let Ok(mut g) = self.session.lock()
        {
            *g = Some(s.to_string());
        }
        if status.as_u16() == 401 || status.as_u16() == 403 {
            bail!(
                "the MCP server refused the sign-in ({status}): connect it again in the ULTRON app (eDots > Connectors)"
            );
        }
        if !status.is_success() {
            bail!("MCP {method}: {status}");
        }
        let sse = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("text/event-stream"));
        let text = res.text().await.context("MCP answer")?;
        if text.len() > MAX_BODY {
            bail!("MCP {method}: the answer is too large");
        }
        let msg = if sse {
            from_sse(&text, id)?
        } else {
            pick(
                serde_json::from_str(&text).context("MCP answer is not JSON")?,
                id,
            )?
        };
        if let Some(e) = msg.get("error") {
            bail!("MCP {method}: {}", e["message"].as_str().unwrap_or("error"));
        }
        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Every tool (all pages).
    pub async fn list_tools(&self) -> Result<Vec<ToolInfo>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let r = self.rpc("tools/list", params).await?;
            for t in r["tools"].as_array().into_iter().flatten() {
                out.push(tool_info(t));
            }
            cursor = r["nextCursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// Calls a tool; its text, and whether the server said it failed.
    pub async fn call_tool(&self, name: &str, args: Value) -> Result<(String, bool)> {
        let r = self
            .rpc("tools/call", json!({"name": name, "arguments": args}))
            .await?;
        Ok((result_text(&r), r["isError"].as_bool().unwrap_or(false)))
    }
}

/// An MCP tool as eDots keeps it: read-only and destructive from its annotations.
pub fn tool_info(t: &Value) -> ToolInfo {
    let ann = &t["annotations"];
    ToolInfo {
        name: t["name"].as_str().unwrap_or("").to_string(),
        description: t["description"]
            .as_str()
            .or(ann["title"].as_str())
            .unwrap_or("")
            .chars()
            .take(1000)
            .collect(),
        input_schema: t
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
        read_only: ann["readOnlyHint"].as_bool().unwrap_or(false),
        locked: ann["destructiveHint"].as_bool().unwrap_or(false)
            && !ann["readOnlyHint"].as_bool().unwrap_or(false),
    }
}

/// The text of a `tools/call` result (text parts; structured content when there is no text).
pub fn result_text(r: &Value) -> String {
    let mut parts = Vec::new();
    for c in r["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("text") => parts.push(c["text"].as_str().unwrap_or("").to_string()),
            Some("resource") => {
                if let Some(t) = c["resource"]["text"].as_str() {
                    parts.push(t.to_string());
                } else {
                    parts.push(format!(
                        "[file {}]",
                        c["resource"]["uri"].as_str().unwrap_or("")
                    ));
                }
            }
            Some("resource_link") => {
                parts.push(format!("[link {}]", c["uri"].as_str().unwrap_or("")))
            }
            Some(other) => parts.push(format!("[{other} not shown]")),
            None => {}
        }
    }
    if parts.is_empty()
        && let Some(s) = r.get("structuredContent")
    {
        parts.push(s.to_string());
    }
    let text = parts.join("\n");
    if text.chars().count() > MAX_TEXT {
        let cut: String = text.chars().take(MAX_TEXT).collect();
        format!("{cut}\n[cut: the answer was longer]")
    } else {
        text
    }
}

/// The JSON-RPC answer with this id from a body that may hold a batch.
fn pick(v: Value, id: u64) -> Result<Value> {
    match v {
        Value::Array(list) => list
            .into_iter()
            .find(|m| m["id"].as_u64() == Some(id))
            .ok_or_else(|| anyhow!("no answer to request {id}")),
        m => Ok(m),
    }
}

/// The answer with this id from an SSE stream (events of `data:` lines).
pub fn from_sse(text: &str, id: u64) -> Result<Value> {
    let mut data = String::new();
    let check = |data: &mut String| -> Option<Value> {
        if data.is_empty() {
            return None;
        }
        let found = serde_json::from_str::<Value>(data)
            .ok()
            .and_then(|v| pick(v, id).ok())
            .filter(|m| m["id"].as_u64() == Some(id));
        data.clear();
        found
    };
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(v) = check(&mut data) {
                return Ok(v);
            }
        } else if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(d.strip_prefix(' ').unwrap_or(d));
        }
    }
    check(&mut data).ok_or_else(|| anyhow!("the MCP stream ended without an answer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_answer() {
        let s = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n\
                 event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"ok\":true}}\n\n";
        assert_eq!(from_sse(s, 3).expect("ok")["result"]["ok"], json!(true));
        assert!(from_sse("data: {\"id\":1}\n\n", 2).is_err());
    }

    #[test]
    fn annotations() {
        let t =
            tool_info(&json!({"name": "delete_repo", "annotations": {"destructiveHint": true}}));
        assert!(t.locked && !t.read_only);
        let r = tool_info(
            &json!({"name": "get", "annotations": {"readOnlyHint": true, "destructiveHint": true}}),
        );
        assert!(r.read_only && !r.locked);
    }

    #[test]
    fn text_of_result() {
        let r = json!({"content": [{"type": "text", "text": "a"}, {"type": "image"}]});
        assert_eq!(result_text(&r), "a\n[image not shown]");
        assert_eq!(
            result_text(&json!({"structuredContent": {"n": 1}})),
            "{\"n\":1}"
        );
    }

    #[test]
    fn urls() {
        assert!(check_url("https://huggingface.co/mcp").is_ok());
        assert!(check_url("http://127.0.0.1:9/mcp").is_ok());
        assert!(check_url("http://example.com/mcp").is_err());
    }
}
