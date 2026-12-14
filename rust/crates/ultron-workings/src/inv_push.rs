//! OMSGuru inventory push (workings/inv_push/pipeline.py) as a shadow: which channels get pushed and the
//! Telegram summary from each channel's outcome. It computes only: it never pushes inventory.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text};

/// An OMSGuru channel as Channel > List Channels shows it.
#[derive(Debug, Clone)]
pub struct Channel {
    pub id: String,
    pub channel: String,
    pub name: String,
    pub sync: bool,
}

/// The channels with inventory sync on that the skip list leaves in, in OMSGuru's order.
pub fn picked<'a>(channels: &'a [Channel], skip: &[String]) -> Vec<&'a Channel> {
    channels.iter().filter(|c| c.sync && !skip.contains(&c.id)).collect()
}

/// The summary after the pushes: `outcomes` is each picked channel's error (None = pushed), in the same order.
pub fn summary(picked: &[&Channel], outcomes: &[Option<String>]) -> String {
    let mut lines = Vec::new();
    let mut failed = 0;
    for (c, err) in picked.iter().zip(outcomes) {
        let label = format!("{} ({})", c.channel, if c.name.is_empty() { &c.id } else { &c.name });
        match err {
            None => lines.push(format!("✅ {}", esc(&label))),
            Some(e) => {
                failed += 1;
                let short: String = e.chars().take(150).collect();
                lines.push(format!("❌ {}: {}", esc(&label), esc(&short)));
            }
        }
    }
    let head = if failed > 0 {
        format!(
            "⚠️ <b>OMSGuru inventory push</b>: {failed} of {} channels failed",
            picked.len()
        )
    } else {
        format!("📦 <b>OMSGuru inventory push</b>: all {} channels pushed", picked.len())
    };
    format!("{head}\n\n{}", lines.join("\n"))
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        _ => true,
    }
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("inv-push");
    let channels: Vec<Channel> = b
        .get("channels")?
        .as_array()
        .context("channels")?
        .iter()
        .map(|c| Channel {
            id: as_text(&c["id"]),
            channel: as_text(&c["channel"]),
            name: if truthy(&c["name"]) {
                as_text(&c["name"])
            } else {
                String::new()
            },
            sync: truthy(&c["inventory_sync"]),
        })
        .collect();
    let skip: Vec<String> = b.get("skip")?.as_array().context("skip")?.iter().map(as_text).collect();
    let pick = picked(&channels, &skip);
    r.same_value(
        "channels to push",
        b.get("picked")?,
        &json!(pick.iter().map(|c| c.id.as_str()).collect::<Vec<_>>()),
    );
    if b.has("text") {
        let outcomes: Vec<Option<String>> = b
            .get("pushed")?
            .as_array()
            .context("pushed")?
            .iter()
            .map(|p| p["error"].as_str().map(str::to_string))
            .collect();
        r.same_text("telegram text", &b.text("text")?, &summary(&pick, &outcomes));
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: &str, name: &str, sync: bool) -> Channel {
        Channel {
            id: id.into(),
            channel: "Myntra".into(),
            name: name.into(),
            sync,
        }
    }

    #[test]
    fn picks_synced_channels_not_skipped() {
        let all = [ch("1", "A", true), ch("2", "B", false), ch("3", "", true)];
        let got: Vec<&str> = picked(&all, &["1".into()]).iter().map(|c| c.id.as_str()).collect();
        assert_eq!(got, ["3"]);
    }

    #[test]
    fn summary_counts_failures() {
        let all = [ch("1", "A", true), ch("3", "", true)];
        let pick = picked(&all, &[]);
        let text = summary(&pick, &[None, Some("timeout <x>".into())]);
        assert!(text.starts_with("⚠️ <b>OMSGuru inventory push</b>: 1 of 2 channels failed\n\n"));
        assert!(text.ends_with("❌ Myntra (3): timeout &lt;x&gt;"));
    }
}
