//! What the worker keeps about a connector (worker/connectors.js, D1 `edots_connector`), as the agent reads it.
//! Never a secret: tokens come only from [`Access`], one use at a time.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One connector row (one account or store).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Connector {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub account: String,
    /// Not secret: Google `services`, Shopify `shop`, Amazon `selling_partner_id`, portal `account`.
    #[serde(default)]
    pub config: Value,
    /// The owner's choices: tool -> "on" | "ask" | "off".
    #[serde(default)]
    pub tools: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// needs_auth, connected, ended, error, coming
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub checked: Option<i64>,
    /// False for a session portal row the worker shows before any login check saved it.
    #[serde(default = "yes")]
    pub saved: bool,
}

fn yes() -> bool {
    true
}

impl Connector {
    pub fn usable(&self) -> bool {
        self.enabled && self.status == "connected"
    }

    /// Google services the owner chose (`config.services`); all when none are listed.
    pub fn services(&self) -> Vec<String> {
        let list: Vec<String> = self.config["services"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(String::from))
            .collect();
        if list.is_empty() {
            ["gmail", "drive", "calendar", "docs", "meet"]
                .map(String::from)
                .to_vec()
        } else {
            list
        }
    }

    pub fn label(&self) -> String {
        if self.account.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.account)
        }
    }
}

/// Whether the agent may use a tool freely, only with the owner's Approve, or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    On,
    Ask,
    Off,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::On => "on",
            Mode::Ask => "ask",
            Mode::Off => "off",
        }
    }
}

/// One tool of a connector.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// JSON schema of the arguments.
    #[serde(default)]
    pub input_schema: Value,
    /// Changes nothing (MCP `readOnlyHint`, or a read of a built-in connector).
    #[serde(default)]
    pub read_only: bool,
    /// Always waits for Approve, whatever the owner set (sends, invites, deletes, store changes).
    #[serde(default)]
    pub locked: bool,
}

impl ToolInfo {
    /// The owner's choice where allowed, else the default (reads free, the rest Approve).
    pub fn mode(&self, owner: Option<&str>) -> Mode {
        let default = if self.read_only { Mode::On } else { Mode::Ask };
        let chosen = match owner {
            Some("on") => Mode::On,
            Some("ask") => Mode::Ask,
            Some("off") => Mode::Off,
            _ => default,
        };
        if self.locked && chosen == Mode::On {
            Mode::Ask
        } else {
            chosen
        }
    }
}

/// What the worker gives the agent for one use: the address and a short-lived token.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Access {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub url: String,
    /// "Authorization" (the token is sent as "Bearer <token>") or a header that takes the token as it is.
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub expires: i64,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub status: String,
}

impl Access {
    /// The header to send, if any.
    pub fn auth_header(&self) -> Option<(String, String)> {
        if self.token.is_empty() {
            return None;
        }
        let name = if self.header.is_empty() {
            "Authorization"
        } else {
            &self.header
        };
        let value = if name.eq_ignore_ascii_case("authorization") {
            format!("Bearer {}", self.token)
        } else {
            self.token.clone()
        };
        Some((name.to_string(), value))
    }
}

/// A write call saved for the owner's Approve (D1 `edots_connector_call`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Call {
    #[serde(default)]
    pub id: String,
    pub connector: String,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub result: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(read_only: bool, locked: bool) -> ToolInfo {
        ToolInfo {
            name: "t".into(),
            description: String::new(),
            input_schema: Value::Null,
            read_only,
            locked,
        }
    }

    #[test]
    fn modes() {
        assert_eq!(tool(true, false).mode(None), Mode::On);
        assert_eq!(tool(false, false).mode(None), Mode::Ask);
        assert_eq!(tool(false, false).mode(Some("on")), Mode::On);
        assert_eq!(tool(false, true).mode(Some("on")), Mode::Ask);
        assert_eq!(tool(true, false).mode(Some("off")), Mode::Off);
        assert_eq!(tool(false, true).mode(Some("off")), Mode::Off);
    }

    #[test]
    fn headers() {
        let a = Access {
            header: "Authorization".into(),
            token: "x".into(),
            ..Default::default()
        };
        assert_eq!(
            a.auth_header(),
            Some(("Authorization".into(), "Bearer x".into()))
        );
        let s = Access {
            header: "X-Shopify-Access-Token".into(),
            token: "y".into(),
            ..Default::default()
        };
        assert_eq!(s.auth_header().map(|h| h.1), Some("y".into()));
        assert_eq!(Access::default().auth_header(), None);
    }
}
