//! Seller portals that Ultron reaches with its own sessions (no OAuth): Myntra (four seller accounts), AJIO and
//! Flipkart. Their login state comes from the 8 AM login check; their tools are Ultron's workings of that portal
//! (agent.toml [actions]): an `auto` one runs at once, any other goes on the Approve card as itself.
//!
//! Meesho and Nykaa have no Ultron client yet. Adding one means: a read-only client in Rust (orders, returns,
//! payments) on the same session design, a login check line (so the row shows logged in / ended), the session
//! capture on the PC, and its workings listed in [`workings`]. Until then their rows show "coming" and have no tools.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use async_trait::async_trait;
use edots_core::model::{Approval, StepKind};
use edots_tools::{ToolOutput, args, schema};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::builtin::{Builtin, Env, info};
use crate::model::{Access, Connector, ToolInfo};

pub struct Portal;

/// Ultron's workings of a portal (agent.toml action names).
pub fn workings(kind: &str) -> &'static [&'static str] {
    match kind {
        "myntra" => &[
            "vms",
            "myntraspf",
            "myntratat",
            "myntraads",
            "myntraexp",
            "myntrapay",
            "myntrareports",
            "myntrazerotd",
            "myntrahistory",
            "grouping",
            "mycalc",
        ],
        "ajio" => &["ajiotat", "ajiospf", "ajioads", "ticketfollowup"],
        "flipkart" => &["fktat", "fkprice", "fklisting", "fkcalc"],
        _ => &[],
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct NoArgs {}

#[derive(Deserialize, JsonSchema)]
pub struct WorkingArgs {
    /// The working (portal_status lists them).
    pub working: String,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    /// For a working that changes something on the portal: what it will do, in plain words (shown on the Approve card).
    #[serde(default)]
    pub summary: String,
}

fn status_text(c: &Connector) -> String {
    let when = match (
        c.checked
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0)),
        chrono::FixedOffset::east_opt(19_800),
    ) {
        (Some(t), Some(ist)) => t
            .with_timezone(&ist)
            .format("%d %b %I:%M %p IST")
            .to_string(),
        _ => "not checked yet".into(),
    };
    let state = match c.status.as_str() {
        "connected" => "logged in",
        "ended" => {
            "login ended: the owner has to reconnect it (ULTRON app > eDots > Connectors > Reconnect)"
        }
        "coming" => "no Ultron client yet",
        "needs_auth" => "not checked yet",
        _ => "could not be checked",
    };
    let mut s = format!("{}: {state} (last check: {when})", c.label());
    if !c.last_error.is_empty() {
        s.push_str(&format!("\n{}", c.last_error));
    }
    let w = workings(&c.kind);
    if !w.is_empty() {
        s.push_str(&format!("\nWorkings: {}", w.join(", ")));
    }
    s
}

#[async_trait]
impl Builtin for Portal {
    fn tools(&self, c: &Connector) -> Vec<ToolInfo> {
        if workings(&c.kind).is_empty() {
            return Vec::new();
        }
        vec![
            info(
                "portal_status",
                "Whether this seller account's portal login works (from the daily login check), and its workings.",
                schema::<NoArgs>(),
                true,
                false,
            ),
            info(
                "portal_working",
                "Run one of Ultron's workings of this portal. A report runs at once; a working that changes something on the portal is sent to the owner's Approve card. Never say it ran before it did.",
                schema::<WorkingArgs>(),
                true,
                false,
            ),
        ]
    }

    async fn call(
        &self,
        c: &Connector,
        _a: &Access,
        tool: &str,
        v: Value,
        env: &Env<'_>,
    ) -> Result<ToolOutput> {
        match tool {
            "portal_status" => Ok(ToolOutput::text(status_text(c))),
            "portal_working" => {
                let p: WorkingArgs = args(v)?;
                let Some(ctx) = env.ctx else {
                    bail!("a working is started only by the agent")
                };
                if !workings(&c.kind).contains(&p.working.as_str()) {
                    bail!(
                        "{} is not a working of {} (portal_status lists them)",
                        p.working,
                        c.kind
                    );
                }
                let Some(action) = ctx.cfg.actions.get(&p.working) else {
                    bail!("the working {} is not in agent.toml", p.working);
                };
                if !ctx.may_use_action(&p.working) {
                    bail!("the working {} is not one of yours", p.working);
                }
                for k in p.inputs.keys() {
                    if !action.inputs.iter().any(|i| i == k) {
                        bail!(
                            "input {k} is not allowed for {} (allowed: {})",
                            p.working,
                            action.inputs.join(", ")
                        );
                    }
                }
                if p.inputs.values().any(|x| x.len() > 1000) {
                    bail!("an input is too long");
                }
                let inputs = json!(p.inputs);
                if action.auto {
                    let said = ctx.ops.run_action(&p.working, &inputs, &ctx.chat).await?;
                    ctx.step(
                        StepKind::ToolResult,
                        format!("{} started: {said}", p.working),
                    )
                    .await;
                    return Ok(ToolOutput::text(format!(
                        "{} started ({said}); use run_status / wait_run for its result",
                        p.working
                    )));
                }
                if p.summary.trim().is_empty() {
                    bail!(
                        "{} changes something on the portal: say in summary what it will do",
                        p.working
                    );
                }
                let id = ctx
                    .ops
                    .propose(&p.working, &inputs, &p.summary, &ctx.chat)
                    .await?;
                let approval = Approval {
                    id: id.clone(),
                    task_id: ctx.task_id.clone(),
                    action: p.working.clone(),
                    inputs,
                    summary: p.summary.clone(),
                    status: "pending".into(),
                    expires: edots_core::now() + 24 * 3600,
                };
                if let Err(e) = ctx.store.put_approval(&approval).await {
                    tracing::warn!("approval not saved on the task: {e}");
                }
                ctx.step(
                    StepKind::ToolResult,
                    format!("approval {id} sent for {}", p.working),
                )
                .await;
                Ok(ToolOutput::text(format!(
                    "approval card sent for {} (id {id}); nothing runs until the owner taps Approve",
                    p.working
                )))
            }
            _ => bail!("the {} connector has no tool {tool}", c.kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status() {
        let c = Connector {
            kind: "myntra".into(),
            name: "Myntra seller (DBCC)".into(),
            status: "ended".into(),
            last_error: "Session expired".into(),
            checked: Some(1_766_200_000),
            ..Default::default()
        };
        let t = status_text(&c);
        assert!(
            t.contains("login ended")
                && t.contains("IST")
                && t.contains("Session expired")
                && t.contains("myntraspf")
        );
        assert!(
            Portal
                .tools(&Connector {
                    kind: "meesho".into(),
                    ..Default::default()
                })
                .is_empty()
        );
        assert_eq!(
            Portal
                .tools(&Connector {
                    kind: "ajio".into(),
                    ..Default::default()
                })
                .len(),
            2
        );
    }
}
