//! Runners and approvals: the actions of agent.toml [actions] (each a GitHub workflow running a working).

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use edots_core::{Approval, RunRecord, StepKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Tool, ToolCtx, ToolOutput, args, schema};

/// No arguments.
#[derive(Deserialize, JsonSchema)]
pub struct NoArgs {}

pub struct ListActions;

#[async_trait]
impl Tool for ListActions {
    fn name(&self) -> &'static str {
        "list_actions"
    }
    fn description(&self) -> &'static str {
        "The actions (workings) you may start, with their inputs and whether they run at once (auto) or need the owner's approval."
    }
    fn parameters(&self) -> Value {
        schema::<NoArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput> {
        let lines: Vec<String> = ctx
            .cfg
            .actions
            .iter()
            .filter(|(name, _)| ctx.may_use_action(name))
            .map(|(name, a)| {
                format!(
                    "{name} [{}] inputs: {} - {}",
                    if a.auto { "auto" } else { "needs approval" },
                    if a.inputs.is_empty() {
                        "none".into()
                    } else {
                        a.inputs.join(", ")
                    },
                    a.about
                )
            })
            .collect();
        Ok(ToolOutput::text(if lines.is_empty() {
            "no actions".into()
        } else {
            lines.join("\n")
        }))
    }
}

/// An action and its inputs.
#[derive(Deserialize, JsonSchema)]
pub struct ActionArgs {
    /// The action's name, from list_actions.
    pub action: String,
    /// Its inputs, by name (only the ones list_actions shows).
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

fn check_inputs(ctx: &ToolCtx, a: &ActionArgs) -> Result<&'static str> {
    let Some(action) = ctx.cfg.actions.get(&a.action) else {
        bail!("unknown action {}: call list_actions", a.action);
    };
    if !ctx.may_use_action(&a.action) {
        bail!("the action {} is not one of yours", a.action);
    }
    for k in a.inputs.keys() {
        if !action.inputs.iter().any(|i| i == k) {
            bail!(
                "input {k} is not allowed for {} (allowed: {})",
                a.action,
                action.inputs.join(", ")
            );
        }
    }
    if a.inputs.values().any(|v| v.len() > 1000) {
        bail!("an input is too long");
    }
    Ok(if action.auto { "auto" } else { "approval" })
}

pub struct StartRunner;

#[async_trait]
impl Tool for StartRunner {
    fn name(&self) -> &'static str {
        "start_runner"
    }
    fn description(&self) -> &'static str {
        "Start an action that only makes a report (marked auto). Returns at once; then use run_status or wait_run. \
         For any other action use propose."
    }
    fn parameters(&self) -> Value {
        schema::<ActionArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: ActionArgs = args(v)?;
        if check_inputs(ctx, &a)? != "auto" {
            bail!(
                "{} changes something outside Ultron: use propose so the owner can approve it",
                a.action
            );
        }
        let inputs = json!(a.inputs);
        let def = &ctx.cfg.actions[&a.action];
        let workflow = def.workflow.clone();
        let said = if def.own {
            ctx.ops.dispatch(&workflow, &inputs).await?
        } else {
            ctx.ops.run_action(&a.action, &inputs, &ctx.chat).await?
        };
        let run = RunRecord {
            id: edots_core::new_id(),
            task_id: ctx.task_id.clone(),
            action: a.action.clone(),
            workflow: workflow.clone(),
            inputs,
            github_run_id: None,
            status: if ctx.ops.is_shadow() {
                "shadow".into()
            } else {
                "queued".into()
            },
            started: edots_core::now(),
            finished: None,
        };
        if let Err(e) = ctx.store.put_run(&run).await {
            tracing::warn!("run not saved: {e}");
        }
        Ok(ToolOutput::text(format!(
            "started {} ({workflow}). {said}. Use wait_run with workflow {workflow} to wait for it.",
            a.action
        )))
    }
}

/// An action for the owner to approve.
#[derive(Deserialize, JsonSchema)]
pub struct ProposeArgs {
    pub action: String,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    /// What it will do and touch, in plain words (for example "raises 37 SPF claims on AJIO").
    pub summary: String,
}

pub struct Propose;

#[async_trait]
impl Tool for Propose {
    fn name(&self) -> &'static str {
        "propose"
    }
    fn description(&self) -> &'static str {
        "Ask the owner to approve an action that changes something outside Ultron. The owner gets Approve / Reject; \
         only their tap starts it. Never say it ran: say it waits for approval."
    }
    fn parameters(&self) -> Value {
        schema::<ProposeArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let p: ProposeArgs = args(v)?;
        let a = ActionArgs {
            action: p.action.clone(),
            inputs: p.inputs.clone(),
        };
        check_inputs(ctx, &a)?;
        if p.summary.trim().is_empty() {
            bail!("say in the summary what it will do");
        }
        let inputs = json!(p.inputs);
        let id = ctx
            .ops
            .propose(&p.action, &inputs, &p.summary, &ctx.chat)
            .await?;
        let approval = Approval {
            id: id.clone(),
            task_id: ctx.task_id.clone(),
            action: p.action.clone(),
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
            format!("approval {id} sent for {}", p.action),
        )
        .await;
        Ok(ToolOutput::text(format!(
            "approval card sent for {} (id {id}); nothing runs until the owner taps Approve",
            p.action
        )))
    }
}

/// Which run to look at.
#[derive(Deserialize, JsonSchema)]
pub struct RunArgs {
    /// The workflow file (for example sale.yml) or the action name.
    #[serde(default)]
    pub workflow: Option<String>,
    /// A run id, if known.
    #[serde(default)]
    pub run_id: Option<u64>,
    /// How many recent runs (default 3, at most 10).
    #[serde(default)]
    pub limit: Option<usize>,
}

fn workflow_of(ctx: &ToolCtx, w: &str) -> String {
    ctx.cfg
        .actions
        .get(w)
        .map_or_else(|| w.to_string(), |a| a.workflow.clone())
}

fn show(r: &crate::RunInfo) -> String {
    format!(
        "run {} of {}: {}{} (started {}, by {})",
        r.id,
        r.workflow,
        r.status,
        r.conclusion
            .as_deref()
            .map(|c| format!(", {c}"))
            .unwrap_or_default(),
        r.created_at,
        r.event
    )
}

pub struct RunStatus;

#[async_trait]
impl Tool for RunStatus {
    fn name(&self) -> &'static str {
        "run_status"
    }
    fn description(&self) -> &'static str {
        "The state of recent runs of a workflow (or one run by id): queued, in progress, success or failure."
    }
    fn parameters(&self) -> Value {
        schema::<RunArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: RunArgs = args(v)?;
        if let Some(id) = a.run_id {
            return Ok(ToolOutput::text(show(&ctx.ops.run(id).await?)));
        }
        let w = a
            .workflow
            .ok_or_else(|| anyhow!("give a workflow or a run_id"))?;
        let runs = ctx
            .ops
            .runs(&workflow_of(ctx, &w), a.limit.unwrap_or(3).min(10))
            .await?;
        Ok(ToolOutput::text(if runs.is_empty() {
            format!("no runs of {w} found")
        } else {
            runs.iter().map(show).collect::<Vec<_>>().join("\n")
        }))
    }
}

/// Wait for the newest run of a workflow (or a run id) to finish.
#[derive(Deserialize, JsonSchema)]
pub struct WaitArgs {
    #[serde(default)]
    pub workflow: Option<String>,
    #[serde(default)]
    pub run_id: Option<u64>,
    /// At most this many minutes (default 10, at most 20).
    #[serde(default)]
    pub minutes: Option<u64>,
}

pub struct WaitRun {
    pub every: Duration,
}

impl Default for WaitRun {
    fn default() -> Self {
        Self {
            every: Duration::from_secs(20),
        }
    }
}

#[async_trait]
impl Tool for WaitRun {
    fn name(&self) -> &'static str {
        "wait_run"
    }
    fn description(&self) -> &'static str {
        "Wait until a run finishes (the newest run of a workflow, or a run id); returns its result. A started run \
         is not a finished one."
    }
    fn parameters(&self) -> Value {
        schema::<WaitArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: WaitArgs = args(v)?;
        if ctx.ops.is_shadow() && a.run_id.is_none() {
            return Ok(ToolOutput::text(
                "shadow run: nothing was started, so there is nothing to wait for",
            ));
        }
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(60 * a.minutes.unwrap_or(10).min(20));
        let since = edots_core::now() - 120;
        loop {
            let run = match (a.run_id, &a.workflow) {
                (Some(id), _) => Some(ctx.ops.run(id).await?),
                (None, Some(w)) => ctx
                    .ops
                    .runs(&workflow_of(ctx, w), 1)
                    .await?
                    .into_iter()
                    .next(),
                (None, None) => bail!("give a workflow or a run_id"),
            };
            if let Some(r) = &run
                && r.status == "completed"
                && (a.run_id.is_some() || started_after(&r.created_at, since))
            {
                return Ok(ToolOutput::text(format!("finished: {}", show(r))));
            }
            if crate::stopped(ctx).await {
                return Ok(ToolOutput::text("the owner stopped the task: stop waiting"));
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(ToolOutput::text(match run {
                    Some(r) => format!("still not finished: {}", show(&r)),
                    None => "no run found yet".into(),
                }));
            }
            tokio::time::sleep(self.every).await;
        }
    }
}

/// Whether an ISO time ("2026-12-20T10:00:00Z") is at or after `since` (unix seconds); true when unreadable.
fn started_after(iso: &str, since: i64) -> bool {
    chrono_like(iso).is_none_or(|t| t >= since)
}

fn chrono_like(iso: &str) -> Option<i64> {
    // YYYY-MM-DDTHH:MM:SSZ, UTC
    let b = iso.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |s: &str| s.parse::<i64>().ok();
    let (y, mo, d) = (n(&iso[0..4])?, n(&iso[5..7])?, n(&iso[8..10])?);
    let (h, mi, s) = (n(&iso[11..13])?, n(&iso[14..16])?, n(&iso[17..19])?);
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + s)
}

#[cfg(test)]
pub(crate) fn iso_to_unix(iso: &str) -> Option<i64> {
    chrono_like(iso)
}
