//! Login check (`python run.py login-check`, 8 AM; workings/login_check/pipeline.py): does every portal login still
//! work. The checks themselves (one sign-in or question per portal) stay Python's; the shadow reruns what the run
//! made of them: each failed check judged by the known causes (failures.rs), and the Telegram message.

use anyhow::Result;
use chrono::NaiveDateTime;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::failures::explain;
use crate::shadow_kit::{Bundle, Report};

pub const OK: &str = "ok";
pub const SOON: &str = "soon";
pub const ENDED: &str = "ended";
pub const UNSURE: &str = "unsure";
pub const INFO: &str = "info";

/// One login's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub name: String,
    pub state: String,
    pub detail: String,
    pub todo: String,
}

impl Login {
    pub fn of(v: &Value) -> Self {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Login {
            name: s("name"),
            state: s("state"),
            detail: s("detail"),
            todo: s("todo"),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"name": self.name, "state": self.state, "detail": self.detail, "todo": self.todo})
    }
}

fn icon(state: &str) -> &'static str {
    match state {
        ENDED => "❌",
        SOON => "⚠️",
        UNSURE => "❔",
        INFO => "ℹ️",
        _ => "✅",
    }
}

/// `judged`: a failed check (its exception's type and message). A known cause the owner must fix is ENDED; a missing
/// setting, a portal that did not answer or anything not known is UNSURE.
pub fn judged(name: &str, kind: &str, message: &str) -> Login {
    let text = format!("{kind}: {message}");
    let login = |state: &str, detail: String, todo: String| Login {
        name: name.into(),
        state: state.into(),
        detail,
        todo,
    };
    match explain(&text) {
        Some(k) if k.owner && !k.again && !k.cause.contains("setting the run needs") => login(ENDED, k.cause, k.todo),
        Some(k) => login(UNSURE, k.cause, k.todo),
        None => login(
            UNSURE,
            format!(
                "could not be checked ({kind}: {})",
                message.chars().take(150).collect::<String>()
            ),
            "Look again later; if the day's runs of this portal fail too, its site may be down".into(),
        ),
    }
}

/// The Telegram message: "" when every login works; else the logins that need the owner, then the rest.
pub fn message(logins: &[Login], now: NaiveDateTime) -> String {
    let order = [ENDED, SOON, UNSURE];
    let mut need: Vec<&Login> = logins.iter().filter(|x| order.contains(&x.state.as_str())).collect();
    if need.is_empty() {
        return String::new();
    }
    let ended = need.iter().filter(|x| x.state == ENDED).count();
    let soon = need.iter().filter(|x| x.state == SOON).count();
    let unsure = need.len() - ended - soon;
    let head: Vec<String> = [
        (ended, format!("{ended} ended")),
        (soon, format!("{soon} run out soon")),
        (unsure, format!("{unsure} not checked")),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(_, p)| p)
    .collect();
    let mut lines = vec![
        format!("🔐 <b>Portal logins · {}</b>", now.format("%d %b, %I:%M %p")),
        format!("<i>{}</i>", head.join(", ")),
        String::new(),
    ];
    need.sort_by_key(|x| order.iter().position(|s| *s == x.state));
    for x in need {
        lines.push(format!(
            "{} <b>{}</b>: {}",
            icon(&x.state),
            esc(&x.name),
            esc(&x.detail)
        ));
        if !x.todo.is_empty() {
            lines.push(format!("👉 {}", esc(&x.todo)));
        }
        lines.push(String::new());
    }
    let fine: Vec<&str> = logins
        .iter()
        .filter(|x| x.state == OK)
        .map(|x| x.name.as_str())
        .collect();
    if !fine.is_empty() {
        lines.push(format!("✅ <i>Working: {}</i>", esc(&fine.join(", "))));
    }
    for x in logins.iter().filter(|x| x.state == INFO) {
        lines.push(format!("ℹ️ <i>{}: {}</i>", esc(&x.name), esc(&x.detail)));
    }
    lines.join("\n").trim_end().to_string()
}

/// The shadow compare of one run's bundle.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("login-check");
    let judged_list = b.value("judged").as_array().cloned().unwrap_or_default();
    let python: Vec<Value> = judged_list.iter().map(|j| j["login"].clone()).collect();
    let rust: Vec<Value> = judged_list
        .iter()
        .map(|j| {
            judged(
                j["name"].as_str().unwrap_or(""),
                j["type"].as_str().unwrap_or(""),
                j["message"].as_str().unwrap_or(""),
            )
            .to_json()
        })
        .collect();
    r.same_value("failed checks judged", &Value::Array(python), &Value::Array(rust));
    let logins: Vec<Login> = b
        .value("logins")
        .as_array()
        .into_iter()
        .flatten()
        .map(Login::of)
        .collect();
    r.same_text("telegram text", &b.text("text")?, &message(&logins, b.time("now")?));
    Ok(r)
}
