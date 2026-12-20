//! `ultron run evening`: the 8 PM evening summary whole in Rust (workings/evening/pipeline.py). Today's units per
//! channel up to now against the same weekday last week up to the same time, today's cancels, the open lines due today
//! or overdue, every watched bot's runs today from GitHub, and the model's lines. Telegram only, nothing written.
//!
//! The rules are the shadow's (`ultron_workings::evening`); this file only reads (OMSGuru order list, GitHub run
//! lists, the model) and sends. A workflow GitHub does not answer for is left out, as Python leaves it out.

use std::collections::HashMap;

use anyhow::Result;
use chrono::{Local, NaiveDateTime, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::{env, num};
use ultron_portals::services::GitHub;
use ultron_workings::evening;
use ultron_workings::shadow_kit::time_text;
use ultron_workings::sla;

use crate::run::{Ctx, chans_for, model_note, omsguru, python_bundle, run_clock};

/// The repo whose runs are read: agent.toml [github] repo, else GITHUB_REPOSITORY (Python `config.get().repo`).
fn repo() -> String {
    let path = ultron_core::config::project_root().join("agent.toml");
    let from_toml = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str::<toml::Table>(&t).ok())
        .and_then(|c| {
            c.get("github")
                .and_then(|g| g.get("repo"))
                .and_then(|r| r.as_str())
                .map(String::from)
        })
        .filter(|r| !r.is_empty());
    from_toml.unwrap_or_else(|| env("GITHUB_REPOSITORY", ""))
}

/// GitHub's answer for each watched workflow (Python `runs_today` reads `github.runs(wf, 30)`): the fields the summary
/// reads, or None when the list was not read (a workflow not there yet, no repo, GitHub down).
fn github_runs(bots: &[(String, String)]) -> Vec<(String, Option<Vec<Value>>)> {
    let repo = repo();
    let gh = if repo.is_empty() {
        eprintln!("WARNING no GitHub repo ([github] repo in agent.toml or GITHUB_REPOSITORY): runs not read");
        None
    } else {
        match ultron_core::wire::Live::new() {
            Ok(w) => {
                let wire: std::sync::Arc<dyn ultron_core::wire::Wire> = std::sync::Arc::new(w);
                Some(GitHub::new(
                    &wire,
                    &repo,
                    &GitHub::token_from_env(),
                    *Local::now().offset(),
                ))
            }
            Err(e) => {
                eprintln!("WARNING GitHub not reached: {e:#}");
                None
            }
        }
    };
    bots.iter()
        .map(|(wf, _)| {
            let got = gh.as_ref().and_then(|g| match g.runs(wf, 30) {
                Ok(runs) => Some(
                    runs.iter()
                        .map(|r| {
                            json!({"started": r["started"], "status": r["status"],
                                   "conclusion": r["conclusion"], "url": r["url"]})
                        })
                        .collect(),
                ),
                Err(e) => {
                    eprintln!("WARNING {wf}: runs not read ({e:#})");
                    None
                }
            });
            (wf.clone(), got)
        })
        .collect()
}

/// An order list line as the summary reads it (Python LINE_FIELDS), recorded as the Python run records it.
fn line_of(l: &ultron_portals::omsguru::lines::Line) -> evening::Line {
    let raw = json!({
        "day": l.day.format("%Y-%m-%d").to_string(),
        "ordered": time_text(&l.ordered),
        "channel": l.channel,
        "order": l.order,
        "qty": l.qty,
        "status": l.status,
        "sla": l.sla.as_ref().map(time_text),
    });
    evening::Line {
        day: l.day,
        ordered: l.ordered,
        channel: l.channel.clone(),
        qty: l.qty,
        status: l.status.clone(),
        sla: l.sla,
        raw,
    }
}

/// What the summary works out from what it read (Python `run` between the reads and the send).
pub struct Summary {
    pub table: String,
    pub total: i64,
    pub cancel: i64,
    /// the open lines due today or overdue, as the Python run records them
    pub risk: Vec<Value>,
    pub over: usize,
    pub bots: Vec<evening::BotRuns>,
    /// the model's input
    pub facts: String,
}

/// The rules on what was read: the sale table, the cancels, the lines at risk, each bot's runs today and the model's
/// input. `order` is a table order for channels with equal units (empty: the order the lines came in).
pub fn summary(
    now: NaiveDateTime,
    lines: &[evening::Line],
    chans: &HashMap<String, String>,
    order: &[String],
    github: &[(String, Option<Vec<Value>>)],
) -> Summary {
    let today = now.date();
    let before = today - TimeDelta::days(7);
    let (table, total, cancel) = evening::sale_table(lines, chans, today, before, now, order);
    // sla.at_risk on the same lines (each line carries its place in `skus`, to find it again)
    let carriers: Vec<sla::Line> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| sla::Line {
            channel: l.channel.clone(),
            order: l.raw["order"].clone(),
            awb: Value::Null,
            status: l.status.clone(),
            sla: l.sla,
            qty: json!(l.qty),
            skus: json!(i),
        })
        .collect();
    let risk: Vec<&evening::Line> = sla::at_risk(&carriers, now)
        .iter()
        .filter_map(|c| c.skus.as_u64().and_then(|i| lines.get(usize::try_from(i).ok()?)))
        .collect();
    let over = risk.iter().filter(|l| l.sla.is_some_and(|s| s < now)).count();
    let bots = evening::runs_today(&watched(), github, today);
    let facts = evening::facts(&table, cancel, risk.len(), over, &bots);
    Summary {
        table,
        total,
        cancel,
        risk: risk.iter().map(|l| l.raw.clone()).collect(),
        over,
        bots,
        facts,
    }
}

impl Summary {
    /// The Telegram text with the model's lines (HTML, "" for none).
    pub fn text(&self, now: NaiveDateTime, note_html: &str) -> String {
        evening::text(
            now,
            &self.table,
            self.total,
            self.cancel,
            self.risk.len(),
            self.over,
            &self.bots,
            note_html,
        )
    }
}

/// The workflows watched (evening/pipeline.py BOTS).
fn watched() -> Vec<(String, String)> {
    evening::BOTS
        .iter()
        .map(|(w, n)| ((*w).to_string(), (*n).to_string()))
        .collect()
}

/// workings/evening/pipeline.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    // a rehearsal takes the Python run's clock, so the same lines fall before the same cut
    let now = run_clock(ctx);
    let days = evening::order_days(now.date(), num("SLA_ORDER_DAYS", 8));
    ctx.fact(
        "days",
        json!(
            days.iter()
                .map(|d| d.format("%Y-%m-%d").to_string())
                .collect::<Vec<_>>()
        ),
    );
    let client = omsguru()?;
    let (oms, names) = client.order_lines(&days, 80)?;
    let lines: Vec<evening::Line> = oms.iter().map(line_of).collect();
    let chans: HashMap<String, String> = chans_for(lines.iter().map(|l| &l.channel), &names)?;
    ctx.fact("chans", json!(chans));
    // channels with equal units: Python lists them in a set's order, which changes from run to run; a rehearsal takes
    // the Python run's table order for those ties, so only a real difference shows
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let order = bundle
        .as_ref()
        .and_then(|b| b["table"].as_str())
        .map(evening::table_order)
        .unwrap_or_default();
    let watched = watched();
    ctx.fact(
        "bots",
        json!(watched.iter().map(|(w, n)| json!([w, n])).collect::<Vec<_>>()),
    );
    let github = github_runs(&watched);
    ctx.fact(
        "github",
        json!(github.iter().map(|(w, r)| json!([w, r])).collect::<Vec<_>>()),
    );
    let s = summary(now, &lines, &chans, &order, &github);
    ctx.fact("table", json!(s.table));
    ctx.fact("total", json!(s.total));
    ctx.fact("cancel", json!(s.cancel));
    ctx.fact("risk", Value::Array(s.risk.clone()));
    ctx.fact("facts", json!(s.facts));
    let note = model_note(ctx, crate::prompts::EVENING, &s.facts, 1500);
    let note_html = if note.is_empty() {
        String::new()
    } else {
        ultron_core::llm::md(&note)
    };
    let text = s.text(now, &note_html);
    // the model's lines are never the same twice: a rehearsal asks no model and compares its text with the Python
    // run's lines put in, so every other line is compared
    let compared = match &bundle {
        Some(b) => s.text(now, b["note_html"].as_str().unwrap_or_default()),
        None => text.clone(),
    };
    ctx.fact("text", json!(compared));
    let failed: usize = s.bots.iter().map(|b| b.3.len()).sum();
    println!(
        "Evening: {} units today, {} due not RTS, {} bots, {failed} failed runs",
        s.total,
        s.risk.len(),
        s.bots.len()
    );
    ctx.send(&text)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_workings::shadow_kit::{parse_date, parse_time};

    /// The three Python runs of the evening shadow's goldens (OMSGuru, GitHub and the model faked): the lines as the
    /// portal reader gives them, recorded and summed up as the Python run did, word for word.
    #[test]
    fn same_as_the_python_runs() {
        let dir = ultron_core::config::project_root().join("rust/fixtures/golden/shadow");
        for name in ["evening", "evening_quiet", "evening_midnight"] {
            let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).expect("golden");
            let b: Value = serde_json::from_str(&text).expect("json");
            let now = parse_time(b["now"].as_str().expect("now")).expect("time");
            let n = b["env"]["SLA_ORDER_DAYS"]
                .as_str()
                .and_then(|t| t.parse().ok())
                .unwrap_or(8);
            let days: Vec<String> = evening::order_days(now.date(), n)
                .iter()
                .map(|d| d.format("%Y-%m-%d").to_string())
                .collect();
            assert_eq!(json!(days), b["days"], "{name}: days");
            let bots: Vec<Value> = watched().iter().map(|(w, n)| json!([w, n])).collect();
            assert_eq!(json!(bots), b["bots"], "{name}: the workflows watched");
            let lines: Vec<evening::Line> = b["lines"]
                .as_array()
                .expect("lines")
                .iter()
                .map(|v| {
                    let t = |k: &str| v[k].as_str().and_then(parse_time);
                    line_of(&ultron_portals::omsguru::lines::Line {
                        day: parse_date(v["day"].as_str().expect("day")).expect("day"),
                        ordered: t("ordered").expect("ordered"),
                        channel: v["channel"].as_str().expect("channel").into(),
                        order: v["order"].as_str().expect("order").into(),
                        qty: v["qty"].as_i64().expect("qty"),
                        status: v["status"].as_str().expect("status").into(),
                        awb: String::new(),
                        skus: Vec::new(),
                        value: 0.0,
                        sla: t("sla"),
                        packed: None,
                    })
                })
                .collect();
            for (l, v) in lines.iter().zip(b["lines"].as_array().expect("lines")) {
                assert_eq!(&l.raw, v, "{name}: a line as recorded");
            }
            let chans: HashMap<String, String> = b["chans"]
                .as_object()
                .expect("chans")
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect();
            let github: Vec<(String, Option<Vec<Value>>)> = b["github"]
                .as_array()
                .expect("github")
                .iter()
                .map(|p| (p[0].as_str().unwrap_or_default().to_string(), p[1].as_array().cloned()))
                .collect();
            let order = evening::table_order(b["table"].as_str().expect("table"));
            let s = summary(now, &lines, &chans, &order, &github);
            assert_eq!(json!(s.table), b["table"], "{name}: table");
            assert_eq!(json!([s.total, s.cancel]), json!([b["total"], b["cancel"]]), "{name}");
            assert_eq!(Value::Array(s.risk.clone()), b["risk"], "{name}: risk");
            assert_eq!(json!(s.facts), b["facts"], "{name}: facts");
            let note = b["note_html"].as_str().unwrap_or_default();
            assert_eq!(json!(s.text(now, note)), b["text"], "{name}: text");
        }
    }
}
