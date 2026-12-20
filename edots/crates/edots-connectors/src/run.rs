//! What `edots connector ...` does: run a call the owner approved, and save every connector's tool list for the app.

use std::path::Path;

use anyhow::{Result, bail};
use edots_tools::Ops;

use crate::hub::Hub;
use crate::model::Mode;

/// Runs a saved call once (after the owner's Approve started this run). Returns what happened, in one line.
pub async fn run_call(hub: &Hub, ops: &dyn Ops, id: &str, workdir: &Path) -> Result<String> {
    let call = hub.store.claim_call(id).await?;
    let outcome = async {
        let c = hub.find(&call.connector).await?;
        let (_t, mode) = hub.tool(&c, &call.tool).await?;
        if mode == Mode::Off {
            bail!(
                "{} {} was switched off by the owner after the approval: not run",
                c.id,
                call.tool
            );
        }
        hub.execute(&c, &call.tool, call.args.clone(), None, workdir)
            .await
    }
    .await;
    let (ok, text) = match outcome {
        Ok(out) => (true, out.text),
        Err(e) => (false, format!("{e:#}")),
    };
    hub.store.finish_call(id, ok, &text).await?;
    let head: String = text.chars().take(600).collect();
    let line = if ok {
        format!("✅ Done: {}\n{head}", call.summary)
    } else {
        format!("❌ Not done: {}\n{head}", call.summary)
    };
    if !call.chat.is_empty()
        && let Err(e) = ops.send_message(&call.chat, &line).await
    {
        tracing::warn!("the chat was not told: {e}");
    }
    if !ok {
        bail!("{line}");
    }
    Ok(line)
}

/// Reads every usable connector's tools and saves them for the app; one line per connector.
pub async fn refresh(hub: &Hub) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for c in hub.usable().await? {
        match hub.tools_of(&c, true).await {
            Ok(t) => out.push(format!("{}: {} tools", c.id, t.len())),
            Err(e) => out.push(format!("{}: tools not read ({e:#})", c.id)),
        }
    }
    Ok(out)
}
