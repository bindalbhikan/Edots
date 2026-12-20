//! Connectors built into eDots (no MCP server): Google, Amazon SP-API, Shopify and the seller portals.

use std::path::PathBuf;

use anyhow::{Result, bail};
use async_trait::async_trait;
use edots_tools::{ToolCtx, ToolOutput};
use reqwest::Response;
use serde_json::Value;

use crate::model::{Access, Connector, ToolInfo};

/// What a built-in call has to work with.
pub struct Env<'a> {
    /// The agent's context (None when the approved-call runner runs it).
    pub ctx: Option<&'a ToolCtx>,
    /// Where a file it reads is saved.
    pub workdir: PathBuf,
    pub http: &'a reqwest::Client,
}

#[async_trait]
pub trait Builtin: Send + Sync {
    /// Its tools for this connector (Google: only the services the owner chose).
    fn tools(&self, c: &Connector) -> Vec<ToolInfo>;
    async fn call(
        &self,
        c: &Connector,
        access: &Access,
        tool: &str,
        args: Value,
        env: &Env<'_>,
    ) -> Result<ToolOutput>;
}

/// The built-in connector of a kind.
pub fn of(kind: &str) -> Option<&'static dyn Builtin> {
    match kind {
        "google" => Some(&crate::google::Google),
        "amazon" => Some(&crate::amazon::Amazon),
        "shopify" => Some(&crate::shopify::Shopify),
        "myntra" | "ajio" | "flipkart" | "meesho" | "nykaa" => Some(&crate::portal::Portal),
        _ => None,
    }
}

/// Session portals: their state comes from the login check, not from a token.
pub fn is_session(kind: &str) -> bool {
    matches!(kind, "myntra" | "ajio" | "flipkart" | "meesho" | "nykaa")
}

pub(crate) fn info(
    name: &str,
    description: &str,
    input_schema: Value,
    read_only: bool,
    locked: bool,
) -> ToolInfo {
    ToolInfo {
        name: name.into(),
        description: description.into(),
        input_schema,
        read_only,
        locked,
    }
}

/// The JSON body of a provider's answer, or an error with its status and short reason.
pub(crate) async fn json_of(what: &str, res: Response) -> Result<Value> {
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        let why = v["error"]["message"]
            .as_str()
            .or(v["errors"][0]["message"].as_str())
            .or(v["error_description"].as_str())
            .or(v["error"].as_str())
            .unwrap_or("");
        let why: String = why.chars().take(300).collect();
        if status.as_u16() == 401 {
            bail!(
                "{what} refused the sign-in (401): connect it again in the ULTRON app (eDots > Connectors) {why}"
            );
        }
        bail!("{what}: {status} {why}");
    }
    Ok(v)
}

/// A request with the connector's auth header.
pub(crate) fn authed(r: reqwest::RequestBuilder, a: &Access) -> reqwest::RequestBuilder {
    match a.auth_header() {
        Some((k, v)) => r.header(k, v),
        None => r,
    }
}

/// Text cut for the model.
pub(crate) fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{cut}\n[cut]")
    }
}

/// One line of text with no line breaks (mail headers, names).
pub(crate) fn one_line(s: &str, what: &str) -> Result<String> {
    if s.contains('\r') || s.contains('\n') {
        bail!("{what} must be one line");
    }
    Ok(s.trim().to_string())
}
