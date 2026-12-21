//! eDots's coordinator and sub-agents (docs/edots/plan.md, How one task runs): one loop for every task.
//!
//! 1. Understand: a known command goes straight to its action, no model.
//! 2. Open a task, then plan (smart tier, a JSON plan saved as the first step).
//! 3. Delegate: each sub-agent gets a stand-alone brief; at most `parallel_per_task` at once, `total` in all.
//! 4. Work: sub-agents call their own tools (fast tier); every call is a step.
//! 5. Report, check (every figure from a tool result), answer.
//!
//! Sub-agents cannot write memory, message the owner or approve: they have no such tools, and `propose` only asks.

pub mod check;
mod prompts;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use edots_core::{
    AgentProfile, EdotsConfig, Source, StepKind, Store, Task, TaskStatus, Tier, Turn,
};
use edots_router::{ChatRequest, Message, Router};
use edots_tools::{Ops, Registry, ToolCtx};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Semaphore;
use tracing::{info, warn};

/// A message to eDots.
#[derive(Clone, Debug)]
pub struct Incoming {
    pub text: String,
    pub source: Source,
    pub chat: String,
    /// Continue this task (a follow-up), if known.
    pub task_id: Option<String>,
}

/// eDots's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub task_id: String,
    pub text: String,
    pub status: TaskStatus,
    /// Files the agents made, to send with the answer.
    pub files: Vec<PathBuf>,
}

/// What one sub-agent brought back.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub agent: String,
    pub text: String,
    pub files: Vec<PathBuf>,
    pub tokens: u64,
    pub cost_usd: f64,
    pub stopped: Option<String>,
}

/// The plan the coordinator writes.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub title: String,
    /// A short question when the message can be read two ways that lead to different actions.
    #[serde(default)]
    pub question: Option<String>,
    /// A reply with no figures and no tools needed (a greeting, what eDots can do).
    #[serde(default)]
    pub reply: Option<String>,
    #[serde(default)]
    pub subtasks: Vec<Subtask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Subtask {
    pub agent: String,
    pub brief: String,
    #[serde(default)]
    pub result: String,
}

/// Everything the loop uses.
pub struct Engine {
    pub cfg: Arc<EdotsConfig>,
    pub store: Arc<dyn Store>,
    pub router: Arc<Router>,
    pub tools: Arc<Registry>,
    pub ops: Arc<dyn Ops>,
    /// Each task gets `<workroot>/<task id>/` for its files.
    pub workroot: PathBuf,
}

/// Tool results of one task: what the self-check accepts figures from.
type Evidence = Arc<Mutex<Vec<String>>>;

impl Engine {
    /// The agents for this task: agent.toml's built-in ones with the owner's D1 rows on top (an edit replaces,
    /// a switched-off one is left out).
    pub async fn agents(&self) -> Vec<AgentProfile> {
        let mut by_name: BTreeMap<String, AgentProfile> = self
            .cfg
            .agents
            .iter()
            .map(|a| (a.name.clone(), a.clone()))
            .collect();
        match self.store.profiles().await {
            Ok(rows) => {
                for p in rows {
                    by_name.insert(p.name.clone(), p);
                }
            }
            Err(e) => warn!("the owner's agent rows not read ({e}); the built-in agents are used"),
        }
        by_name.into_values().filter(|p| p.enabled).collect()
    }

    /// Handles one message from start to answer.
    pub async fn handle(&self, msg: Incoming) -> Result<Answer> {
        let now = edots_core::now();
        let existing = match &msg.task_id {
            Some(id) => self.store.task(id).await.ok().map(|p| p.task),
            None => None,
        };
        let mut task = match existing {
            Some(t) => t,
            None => {
                let t = self.new_task(&msg, now);
                self.store.create_task(&t).await?;
                t
            }
        };
        let ctx = self.ctx(&task, None, &msg.chat);
        let evidence: Evidence = Arc::new(Mutex::new(Vec::new()));

        // 1. a known command: no model
        if let Some((action, inputs)) = self.command(&msg.text) {
            let auto = self.cfg.actions.get(&action).is_some_and(|a| a.auto);
            let (tool, args) = if auto {
                (
                    "start_runner",
                    serde_json::json!({"action": action, "inputs": inputs}),
                )
            } else {
                (
                    "propose",
                    serde_json::json!({"action": action, "inputs": inputs, "summary": msg.text}),
                )
            };
            let args = args.to_string();
            ctx.step(StepKind::ToolCall, format!("{tool} {args}")).await;
            let out = self.tools.call(&ctx, tool, &args).await;
            ctx.step(StepKind::ToolResult, &out.text).await;
            let status = if auto {
                TaskStatus::Done
            } else {
                TaskStatus::WaitingYou
            };
            return self
                .finish(&mut task, &msg, out.text, status, Vec::new())
                .await;
        }

        // 2. plan
        let agents = self.agents().await;
        let turns = self
            .store
            .turns(&edots_tools::conversation(&msg.chat), 6)
            .await
            .unwrap_or_default();
        let rules = self.store.rules().await.unwrap_or_default();
        let plan = match self.plan(&mut task, &msg, &agents, &turns, &rules).await {
            Ok(p) => p,
            Err(e) => {
                ctx.step(StepKind::Error, format!("no plan: {e}")).await;
                let text = format!("I could not work on this right now: {e}");
                return self
                    .finish(&mut task, &msg, text, TaskStatus::Failed, Vec::new())
                    .await;
            }
        };
        if !plan.title.trim().is_empty() {
            task.title = plan.title.chars().take(120).collect();
        }
        if let Some(q) = plan.question.clone().filter(|q| !q.trim().is_empty()) {
            return self
                .finish(&mut task, &msg, q, TaskStatus::WaitingYou, Vec::new())
                .await;
        }

        // 3-5. delegate and work, or let the coordinator do a small job itself
        let reports: Vec<Report> = if plan.subtasks.is_empty() {
            if let Some(r) = plan.reply.clone().filter(|r| !r.trim().is_empty())
                && check::unchecked(&r, &[], &msg.text).is_empty()
            {
                return self
                    .finish(&mut task, &msg, r, TaskStatus::Done, Vec::new())
                    .await;
            }
            let brief = format!("The owner wrote: {}", msg.text);
            vec![
                self.run_agent(&task, None, &brief, "", &msg.chat, evidence.clone())
                    .await,
            ]
        } else {
            self.delegate(&task, &plan.subtasks, &agents, &msg.chat, evidence.clone())
                .await
        };
        for r in &reports {
            task.tokens += r.tokens;
            task.cost_usd += r.cost_usd;
        }
        // the owner pressed Stop: cancel what it started and say so, nothing more
        if edots_tools::stopped(&ctx).await {
            let n =
                edots_tools::cancel_runs(self.store.as_ref(), self.ops.as_ref(), &task.id).await;
            let text = if n == 0 {
                "Stopped, as you asked.".to_string()
            } else {
                format!("Stopped, as you asked. I cancelled {n} run(s) it had started.")
            };
            return self
                .finish(&mut task, &msg, text, TaskStatus::Stopped, Vec::new())
                .await;
        }

        // answer and check
        let files: Vec<PathBuf> = reports.iter().flat_map(|r| r.files.clone()).collect();
        let text = match self.answer(&mut task, &msg, &reports, &rules).await {
            Ok((text, provider)) => self.check(&mut task, &msg, text, provider, &evidence).await,
            Err(e) => {
                ctx.step(StepKind::Error, format!("no answer: {e}")).await;
                let joined: Vec<String> = reports
                    .iter()
                    .filter(|r| !r.text.is_empty())
                    .map(|r| format!("{}: {}", r.agent, r.text))
                    .collect();
                if joined.is_empty() {
                    format!("I could not finish this: {e}")
                } else {
                    // the reports as the agents wrote them, still checked
                    self.check(
                        &mut task,
                        &msg,
                        joined.join("\n\n"),
                        String::new(),
                        &evidence,
                    )
                    .await
                }
            }
        };
        let waiting = self
            .store
            .approvals("pending")
            .await
            .unwrap_or_default()
            .iter()
            .any(|a| a.task_id == task.id);
        let failed = reports
            .iter()
            .all(|r| r.stopped.is_some() && r.text.is_empty());
        let status = if waiting {
            TaskStatus::WaitingYou
        } else if failed {
            TaskStatus::Failed
        } else {
            TaskStatus::Done
        };
        self.finish(&mut task, &msg, text, status, files).await
    }

    fn new_task(&self, msg: &Incoming, now: i64) -> Task {
        Task {
            id: edots_core::new_id(),
            title: msg
                .text
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect(),
            source: msg.source,
            chat: msg.chat.clone(),
            status: TaskStatus::Working,
            created: now,
            updated: now,
            result: String::new(),
            tokens: 0,
            cost_usd: 0.0,
        }
    }

    fn ctx(&self, task: &Task, profile: Option<&AgentProfile>, chat: &str) -> ToolCtx {
        ToolCtx {
            cfg: self.cfg.clone(),
            store: self.store.clone(),
            ops: self.ops.clone(),
            task_id: task.id.clone(),
            agent: profile.map_or_else(|| "coordinator".to_string(), |p| p.name.clone()),
            profile: profile.cloned(),
            chat: chat.into(),
            workdir: self.workroot.join(&task.id),
        }
    }

    /// A known command (agent.toml [edots.commands]): the whole message is one of its phrases.
    fn command(&self, text: &str) -> Option<(String, BTreeMap<String, String>)> {
        let t = text.trim().trim_start_matches('/').to_lowercase();
        self.cfg
            .commands
            .iter()
            .find(|c| c.words.iter().any(|w| w.to_lowercase() == t))
            .filter(|c| self.cfg.actions.contains_key(&c.action))
            .map(|c| (c.action.clone(), c.inputs.clone()))
    }

    async fn plan(
        &self,
        task: &mut Task,
        msg: &Incoming,
        agents: &[AgentProfile],
        turns: &[Turn],
        rules: &[edots_core::Rule],
    ) -> Result<Plan> {
        let mut messages = vec![Message::system(prompts::coordinator_plan(
            &self.cfg, agents, rules,
        ))];
        for t in turns {
            messages.push(Message::user(&t.q));
            messages.push(Message::assistant(&t.a));
        }
        messages.push(Message::user(&msg.text));
        let req = ChatRequest::new(Tier::Smart, messages)
            .json()
            .max_tokens(4000)
            .for_task(&task.id, "coordinator");
        let r = self.router.complete(&req).await?;
        task.tokens += r.tokens_in + r.tokens_out;
        task.cost_usd += r.cost_usd;
        let mut plan = parse_plan(r.message.text()).unwrap_or_else(|| {
            warn!("plan not JSON; the coordinator works on it itself");
            Plan::default()
        });
        // only agents that exist, at most `total`
        plan.subtasks
            .retain(|s| agents.iter().any(|a| a.name == s.agent) && !s.brief.trim().is_empty());
        plan.subtasks.truncate(self.cfg.limits.total.max(1));
        let shown = serde_json::json!({
            "title": plan.title, "question": plan.question, "reply": plan.reply,
            "subtasks": plan.subtasks.iter()
                .map(|s| serde_json::json!({"agent": s.agent, "brief": s.brief, "result": s.result}))
                .collect::<Vec<_>>(),
            "model": format!("{}:{}", r.provider, r.model)});
        self.ctx(task, None, &msg.chat)
            .step(StepKind::Plan, shown.to_string())
            .await;
        Ok(plan)
    }

    async fn delegate(
        &self,
        task: &Task,
        subtasks: &[Subtask],
        agents: &[AgentProfile],
        chat: &str,
        evidence: Evidence,
    ) -> Vec<Report> {
        let gate = Arc::new(Semaphore::new(self.cfg.limits.parallel_per_task.max(1)));
        let deadline = Duration::from_secs(self.cfg.limits.task_seconds.max(30));
        let work: Vec<_> = subtasks
            .iter()
            .map(|s| {
                let gate = gate.clone();
                let profile = agents.iter().find(|a| a.name == s.agent).cloned();
                let evidence = evidence.clone();
                async move {
                    let Ok(_permit) = gate.acquire().await else {
                        return Report {
                            agent: s.agent.clone(),
                            stopped: Some("not started".into()),
                            ..Report::default()
                        };
                    };
                    self.run_agent(task, profile.as_ref(), &s.brief, &s.result, chat, evidence)
                        .await
                }
            })
            .collect();
        match tokio::time::timeout(deadline, join_all(work)).await {
            Ok(r) => r,
            Err(_) => {
                warn!(
                    "task {} ran past {}s; answering from what came back",
                    task.id,
                    deadline.as_secs()
                );
                vec![Report {
                    agent: "coordinator".into(),
                    stopped: Some(format!(
                        "the sub-agents did not finish within {} seconds",
                        deadline.as_secs()
                    )),
                    ..Report::default()
                }]
            }
        }
    }

    /// One agent's tool loop (a sub-agent, or the coordinator itself for a small job).
    async fn run_agent(
        &self,
        task: &Task,
        profile: Option<&AgentProfile>,
        brief: &str,
        result_shape: &str,
        chat: &str,
        evidence: Evidence,
    ) -> Report {
        let ctx = self.ctx(task, profile, chat);
        let specs: Vec<_> = self
            .tools
            .for_agent(profile)
            .iter()
            .map(|t| t.spec())
            .collect();
        let tier = profile.map_or(Tier::Fast, |p| p.tier);
        let mut report = Report {
            agent: ctx.agent.clone(),
            ..Report::default()
        };
        // shadow runs count apart, so tests never use up the calls the owner's real messages need
        let quota_key = if ctx.chat.starts_with("edots-shadow:") {
            format!("shadow:agent:{}", ctx.agent)
        } else {
            format!("agent:{}", ctx.agent)
        };
        let daily = profile.map_or(1000, |p| p.daily_calls);
        let ask = if result_shape.is_empty() {
            brief.to_string()
        } else {
            format!("{brief}\n\nBring back: {result_shape}")
        };
        let mut messages = vec![
            Message::system(prompts::agent(&self.cfg, profile)),
            Message::user(ask),
        ];
        if profile.is_some() {
            ctx.step(StepKind::Thought, format!("brief: {brief}")).await;
        }
        let steps = self.cfg.limits.steps_per_agent.max(1);
        let mut nudged = false;
        let mut avoid: Option<String> = None;
        for i in 0..=steps {
            if edots_tools::stopped(&ctx).await {
                report.stopped = Some("the owner stopped the task".into());
                ctx.step(StepKind::Thought, "stopped by the owner").await;
                break;
            }
            let last = i == steps || report.tokens >= self.cfg.limits.tokens_per_agent;
            match self.store.claim_quota(&quota_key, daily).await {
                Ok(true) => {}
                Ok(false) => {
                    report.stopped = Some(format!(
                        "{} reached its {daily} model calls for today",
                        ctx.agent
                    ));
                    break;
                }
                Err(e) => warn!("quota not checked: {e}"),
            }
            let mut req = ChatRequest::new(tier, compact(&messages))
                .for_task(&task.id, &ctx.agent)
                .avoid(avoid.take())
                .max_tokens(6000);
            if last {
                req.messages.push(Message::user(
                    "Stop using tools now. Write your short report from what you have, and say what you could not check.",
                ));
            } else if !specs.is_empty() {
                req = req.tools(specs.clone());
            }
            let r = match self.router.complete(&req).await {
                Ok(r) => r,
                Err(e) => {
                    let why = format!("no model answered: {e}");
                    ctx.step(StepKind::Error, &why).await;
                    report.stopped = Some(why);
                    break;
                }
            };
            report.tokens += r.tokens_in + r.tokens_out;
            report.cost_usd += r.cost_usd;
            if r.message.tool_calls.is_empty() || last {
                report.text = r.message.text().trim().to_string();
                // a model that answers with nothing (some free ones only think) gets one more try elsewhere
                if report.text.is_empty() && !nudged {
                    nudged = true;
                    avoid = Some(r.provider.clone());
                    ctx.step(
                        StepKind::Thought,
                        format!("{} gave an empty answer; asking another model", r.provider),
                    )
                    .await;
                    messages.push(Message::user(
                        "Your last answer was empty. Write your short report now from the tool results above.",
                    ));
                    continue;
                }
                ctx.step(StepKind::Report, &report.text).await;
                break;
            }
            messages.push(r.message.clone());
            for call in &r.message.tool_calls {
                ctx.step(
                    StepKind::ToolCall,
                    format!("{} {}", call.function.name, call.function.arguments),
                )
                .await;
                let out = self
                    .tools
                    .call(&ctx, &call.function.name, &call.function.arguments)
                    .await;
                let shown: String = out.text.chars().take(6000).collect();
                ctx.step(
                    StepKind::ToolResult,
                    shown.chars().take(2000).collect::<String>(),
                )
                .await;
                evidence
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(out.text.clone());
                report.files.extend(out.files);
                messages.push(Message::tool(&call.id, shown));
            }
        }
        if report.text.is_empty() && report.stopped.is_none() {
            report.stopped = Some("no report".into());
        }
        info!("{} done: {} tokens", report.agent, report.tokens);
        report
    }

    async fn answer(
        &self,
        task: &mut Task,
        msg: &Incoming,
        reports: &[Report],
        rules: &[edots_core::Rule],
    ) -> Result<(String, String)> {
        let mut body = format!("The owner wrote: {}\n\nReports:\n", msg.text);
        for r in reports {
            body.push_str(&format!("\n[{}]\n{}\n", r.agent, r.text));
            if let Some(s) = &r.stopped {
                body.push_str(&format!("(stopped: {s})\n"));
            }
            for f in &r.files {
                let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
                body.push_str(&format!("(file made: {name})\n"));
            }
        }
        let req = ChatRequest::new(
            Tier::Smart,
            vec![
                Message::system(prompts::coordinator_answer(&self.cfg, rules)),
                Message::user(body),
            ],
        )
        .max_tokens(4000)
        .for_task(&task.id, "coordinator");
        let r = self.router.complete(&req).await?;
        task.tokens += r.tokens_in + r.tokens_out;
        task.cost_usd += r.cost_usd;
        Ok((r.message.text().trim().to_string(), r.provider))
    }

    /// Every figure must come from a tool: one rewrite (by another provider) with the unmatched ones named, then
    /// any still unmatched are flagged in the answer.
    async fn check(
        &self,
        task: &mut Task,
        msg: &Incoming,
        text: String,
        writer: String,
        evidence: &Evidence,
    ) -> String {
        let ev = evidence.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ctx = self.ctx(task, None, &msg.chat);
        let missing = check::unchecked(&text, &ev, &msg.text);
        if missing.is_empty() {
            ctx.step(StepKind::Check, "every figure is in a tool result")
                .await;
            return text;
        }
        ctx.step(
            StepKind::Check,
            format!("figures not in any tool result: {}", missing.join(", ")),
        )
        .await;
        let results: Vec<String> = ev.iter().map(|e| e.chars().take(3000).collect()).collect();
        let fix = ChatRequest::new(
            Tier::Smart,
            vec![
                Message::system(
                    "Rewrite the answer so that it keeps only figures that appear in the tool results below. Remove \
                     any other figure, or say it could not be checked. Change nothing else.",
                ),
                Message::user(format!(
                    "Answer:\n{text}\n\nFigures not found in any tool result: {}\n\nTool results:\n{}",
                    missing.join(", "),
                    results.join("\n---\n")
                )),
            ],
        )
        .avoid((!writer.is_empty()).then_some(writer))
        .max_tokens(4000)
        .for_task(&task.id, "coordinator");
        let fixed = match self.router.complete(&fix).await {
            Ok(r) if !r.message.text().trim().is_empty() => {
                task.tokens += r.tokens_in + r.tokens_out;
                task.cost_usd += r.cost_usd;
                let fixed = r.message.text().trim().to_string();
                // a rewrite that drops a figure the tools gave is refused: the answer stays, with the note below
                let lost = check::lost(&text, &fixed, &missing);
                if lost.is_empty() {
                    fixed
                } else {
                    ctx.step(
                        StepKind::Check,
                        format!(
                            "rewrite refused: it dropped checked figures {}",
                            lost.join(", ")
                        ),
                    )
                    .await;
                    text
                }
            }
            _ => text,
        };
        let still = check::unchecked(&fixed, &ev, &msg.text);
        if still.is_empty() {
            ctx.step(
                StepKind::Check,
                "fixed: every figure is now in a tool result",
            )
            .await;
            fixed
        } else {
            ctx.step(
                StepKind::Check,
                format!("still not in a tool result: {}", still.join(", ")),
            )
            .await;
            format!(
                "{fixed}\n\n(Not checked against a tool result: {})",
                still.join(", ")
            )
        }
    }

    async fn finish(
        &self,
        task: &mut Task,
        msg: &Incoming,
        text: String,
        status: TaskStatus,
        files: Vec<PathBuf>,
    ) -> Result<Answer> {
        let text = tidy(&text);
        task.status = status;
        task.result = text.chars().take(4000).collect();
        task.updated = edots_core::now();
        self.ctx(task, None, &msg.chat)
            .step(StepKind::Answer, &text)
            .await;
        if let Err(e) = self.store.update_task(task).await {
            warn!("task not updated: {e}");
        }
        let turn = Turn {
            at: task.updated,
            q: msg.text.chars().take(1500).collect(),
            a: text.chars().take(2500).collect(),
        };
        if let Err(e) = self
            .store
            .add_turn(&edots_tools::conversation(&msg.chat), &turn)
            .await
        {
            warn!("turn not saved: {e}");
        }
        Ok(Answer {
            task_id: task.id.clone(),
            text,
            status,
            files,
        })
    }
}

/// The messages for the next model call: the two newest tool results whole, older ones cut to their first 1,500
/// characters (the model already read them), so a few report reads do not outgrow a free model's speed.
pub fn compact(messages: &[Message]) -> Vec<Message> {
    const KEEP: usize = 2;
    const CUT: usize = 1500;
    let tool_idx: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "tool")
        .map(|(i, _)| i)
        .collect();
    let old: std::collections::HashSet<usize> = tool_idx.iter().rev().skip(KEEP).copied().collect();
    messages
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut m = m.clone();
            if old.contains(&i) && m.text().chars().count() > CUT {
                let short: String = m.text().chars().take(CUT).collect();
                m.content = Some(format!(
                    "{short}\n... (older result cut; call the tool again for the rest)"
                ));
            }
            m
        })
        .collect()
}

/// The plan JSON, also when the model wrapped it in a code fence or text.
pub fn parse_plan(text: &str) -> Option<Plan> {
    let t = text.trim();
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    let v: Value = serde_json::from_str(t.get(start..=end)?).ok()?;
    serde_json::from_value(v).ok()
}

/// The answer as plain phone text: no markdown headings or bold, no long dashes, no blank-line runs.
pub fn tidy(text: &str) -> String {
    let t = text
        .replace(['\u{2013}', '\u{2014}'], "-")
        .replace("**", "");
    let mut out: Vec<&str> = Vec::new();
    for l in t
        .lines()
        .map(|l| l.trim_start_matches('#').trim_start().trim_end())
    {
        if !(l.is_empty() && out.last().is_none_or(|p| p.is_empty())) {
            out.push(l);
        }
    }
    out.join("\n").trim().to_string()
}

/// Runs futures side by side and keeps their order (a small join_all, no extra crate).
async fn join_all<F: std::future::Future<Output = Report>>(futs: Vec<F>) -> Vec<Report> {
    let mut set: Vec<_> = futs.into_iter().map(Box::pin).collect();
    let mut out: Vec<Option<Report>> = (0..set.len()).map(|_| None).collect();
    let mut pending: Vec<usize> = (0..set.len()).collect();
    std::future::poll_fn(|cx| {
        pending.retain(|&i| match set[i].as_mut().poll(cx) {
            std::task::Poll::Ready(r) => {
                out[i] = Some(r);
                false
            }
            std::task::Poll::Pending => true,
        });
        if pending.is_empty() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
    out.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests;
