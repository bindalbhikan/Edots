//! Telegram messages (Bot API) for every bot (Python: `ultron/workings/core/telegram.py` and
//! `ultron/integrations/telegram.py`).
//!
//! `TELEGRAM_CHAT_ID` may hold several comma-separated chats. Long messages are cut on line boundaries and any HTML
//! tag still open at a cut (`<pre>`, `<b>` ...) is closed and reopened in the next part ([`split_html`], the same
//! cuts as Python). A part Telegram refuses as HTML is sent as plain text instead of being lost.
//!
//! One rule differs from Python on purpose (bug report of 12 Dec 2026): a send is a POST, so it is tried again only
//! when it provably never reached Telegram (no connection). Python also resends after a timeout or a dropped
//! connection, which can post the same message twice.
//!
//! A chat written as `report:<id>` (the app's report chat, Python `config.worker()`) is not ported yet: sending
//! there is an error, never a silent skip.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Result, bail};
use regex::Regex;
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::json;

use crate::config::{csv_list, env};
use crate::http::Request;
use crate::retry::{Policy, Waits};

/// Telegram's hard limit is 4096.
pub const MAX_LEN: usize = 4000;
pub const API: &str = "https://api.telegram.org";
/// Bot API: a photo up to 10 MB, a document up to 50 MB.
pub const PHOTO_MAX: u64 = 10 * 1024 * 1024;
pub const FILE_MAX: u64 = 50 * 1024 * 1024;

static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<(/?)(b|strong|i|em|u|s|code|pre|a)(\s[^>]*)?>").expect("tag pattern"));
static ANY_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("tag pattern"));
static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z]+);").expect("entity pattern"));

/// Python's `html.escape`: & < > " ' as entities.
pub fn esc(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// Text without its tags and with entities read back (Python `_plain`). Numeric entities and the common named
/// ones are read; a rare named entity stays as written.
pub fn plain(text: &str) -> String {
    let bare = ANY_TAG.replace_all(text, "");
    ENTITY
        .replace_all(&bare, |c: &regex::Captures| {
            let name = &c[1];
            let ch = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = name.strip_prefix('#') {
                dec.parse().ok().and_then(char::from_u32)
            } else {
                match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    _ => None,
                }
            };
            ch.map(String::from).unwrap_or_else(|| c[0].to_string())
        })
        .into_owned()
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// Last char index < `end` where `c` stands, or -1 (Python `str.rfind(c, 0, end)`).
fn rfind(piece: &[char], c: char, end: usize) -> isize {
    piece[..end.min(piece.len())]
        .iter()
        .rposition(|&x| x == c)
        .map(|i| i as isize)
        .unwrap_or(-1)
}

/// Cut `text` into parts of at most `limit` characters without breaking HTML tags (Python `split_html`).
pub fn split_html(text: &str, limit: usize) -> Vec<String> {
    if chars(text) <= limit {
        return vec![text.to_string()];
    }
    let mut parts = Vec::new();
    let mut open: Vec<(String, String)> = Vec::new(); // (name, opening tag text)
    let mut current = String::new();

    let closing =
        |open: &[(String, String)]| -> String { open.iter().rev().map(|(name, _)| format!("</{name}>")).collect() };
    let reopening = |open: &[(String, String)]| -> String { open.iter().map(|(_, tag)| tag.as_str()).collect() };
    let track = |open: &mut Vec<(String, String)>, piece: &str| {
        for m in TAG.captures_iter(piece) {
            let name = m[2].to_lowercase();
            if !m[1].is_empty() {
                if let Some(i) = open.iter().rposition(|(n, _)| *n == name) {
                    open.remove(i);
                }
            } else {
                open.push((name, m[0].to_string()));
            }
        }
    };

    let lines: Vec<&str> = text.split('\n').collect();
    for (n, line) in lines.iter().enumerate() {
        let mut piece: Vec<char> = line.chars().collect();
        if n < lines.len() - 1 {
            piece.push('\n');
        }
        // one line longer than a whole message: cut it outside entities (&amp;) and tags
        while piece.len() > limit / 2 {
            let mut cut = (limit / 2) as isize;
            let (amp, lt) = (rfind(&piece, '&', cut as usize), rfind(&piece, '<', cut as usize));
            if amp > rfind(&piece, ';', cut as usize) {
                cut = amp;
            }
            if lt > rfind(&piece, '>', cut.max(0) as usize) {
                cut = lt;
            }
            let cut = if cut <= 0 { limit / 2 } else { cut as usize };
            let head: String = piece[..cut].iter().collect();
            piece.drain(..cut);
            if chars(&current) + chars(&head) + chars(&closing(&open)) > limit {
                parts.push(format!("{current}{}", closing(&open)));
                current = reopening(&open);
            }
            current.push_str(&head);
            track(&mut open, &head);
        }
        let piece: String = piece.into_iter().collect();
        if !current.is_empty() && chars(&current) + chars(&piece) + chars(&closing(&open)) > limit {
            parts.push(format!("{current}{}", closing(&open)));
            current = reopening(&open);
        }
        current.push_str(&piece);
        track(&mut open, &piece);
    }
    if !current.trim().is_empty() {
        parts.push(format!("{current}{}", closing(&open)));
    }
    parts
}

/// The bot token and chats from the environment.
pub struct Telegram {
    token: String,
    chats: Vec<String>,
    http: Client,
}

impl Telegram {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            token: env("TELEGRAM_BOT_TOKEN", ""),
            chats: csv_list("TELEGRAM_CHAT_ID", ""),
            http: crate::http::client(Duration::from_secs(120))?,
        })
    }

    pub fn configured(&self) -> bool {
        !self.token.is_empty() && !self.chats.is_empty()
    }

    fn report_chat(&self) -> Result<()> {
        if self.chats.iter().any(|c| c.starts_with("report:")) {
            bail!("TELEGRAM_CHAT_ID is an app report chat (report:...): not ported to Rust yet, use python run.py");
        }
        Ok(())
    }

    /// One Bot API POST: tried again (waiting 5, 10 s) only when it never reached Telegram. None when not sent.
    fn post(&self, method: &str, build: impl Fn(RequestBuilder) -> RequestBuilder) -> Option<(u16, String)> {
        let url = format!("{API}/bot{}/{method}", self.token);
        let policy = Policy {
            tries: 3,
            wait: |n, _| Duration::from_secs(5 * u64::from(n)),
            waits: Waits::Fixed(vec![]),
        };
        let request = Request {
            client: &self.http,
            method: reqwest::Method::POST,
            url: &url,
            safe: None,
            policy,
            build,
        };
        match request.send() {
            Ok(r) => {
                let status = r.status().as_u16();
                Some((status, r.text().unwrap_or_default()))
            }
            Err(crate::http::HttpError::Status { status, body }) => Some((status, body)),
            Err(e) => {
                // the token is part of the URL: never print a transport error's URL
                eprintln!(
                    "ERROR Telegram {method} failed: {}",
                    e.to_string().replace(&self.token, "***")
                );
                None
            }
        }
    }

    /// Send to every chat; false when a part was not sent. Unconfigured: printed instead.
    pub fn send(&self, text: &str) -> Result<bool> {
        self.report_chat()?;
        if self.configured() && !crate::wire::live_on() {
            bail!(crate::wire::SwitchOff("Telegram sendMessage".into()));
        }
        if !self.configured() {
            eprintln!(
                "WARNING Telegram not configured (TELEGRAM_BOT_TOKEN / TELEGRAM_CHAT_ID) - message printed instead"
            );
            println!("{text}");
            return Ok(false);
        }
        let mut ok = true;
        for chat in &self.chats {
            for part in split_html(text, MAX_LEN) {
                let html =
                    json!({"chat_id": chat, "text": part, "parse_mode": "HTML", "disable_web_page_preview": true});
                let mut answer = self.post("sendMessage", |b| b.json(&html));
                if let Some((400, body)) = &answer
                    && body.to_lowercase().contains("parse")
                {
                    eprintln!("WARNING Telegram refused the HTML; sending as plain text");
                    let text: String = plain(&part).chars().take(4096).collect();
                    let flat = json!({"chat_id": chat, "text": text, "disable_web_page_preview": true});
                    answer = self.post("sendMessage", |b| b.json(&flat));
                }
                if !matches!(answer, Some((s, _)) if s < 400) {
                    ok = false;
                    if let Some((s, body)) = answer {
                        eprintln!(
                            "ERROR Telegram send to {chat} failed: {s} {}",
                            body.chars().take(300).collect::<String>()
                        );
                    }
                }
            }
        }
        Ok(ok)
    }

    /// Send a file to every chat as a document (a picture of at most 10 MB as a photo).
    pub fn send_file(&self, path: &Path, caption: &str) -> Result<bool> {
        self.report_chat()?;
        if self.configured() && !crate::wire::live_on() {
            bail!(crate::wire::SwitchOff("Telegram sendDocument".into()));
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !self.configured() {
            eprintln!("WARNING Telegram not configured - {name} not sent");
            return Ok(false);
        }
        let size = std::fs::metadata(path)?.len();
        if size > FILE_MAX {
            eprintln!("ERROR Telegram: {name} is {size} bytes, over the 50 MB limit");
            return Ok(false);
        }
        let caption = if caption.is_empty() {
            String::new()
        } else {
            split_html(caption, 1000).remove(0)
        };
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let photo = ["png", "jpg", "jpeg", "webp"].contains(&ext.as_str()) && size <= PHOTO_MAX;
        let (method, field) = if photo {
            ("sendPhoto", "photo")
        } else {
            ("sendDocument", "document")
        };
        let body = std::fs::read(path)?;
        let mut ok = true;
        for chat in &self.chats {
            let answer = self.post(method, |b| {
                let part = reqwest::blocking::multipart::Part::bytes(body.clone()).file_name(name.clone());
                let form = reqwest::blocking::multipart::Form::new()
                    .text("chat_id", chat.clone())
                    .text("caption", caption.clone())
                    .text("parse_mode", "HTML")
                    .part(field, part);
                b.multipart(form)
            });
            if !matches!(answer, Some((s, _)) if s < 400) {
                ok = false;
                if let Some((s, body)) = answer {
                    eprintln!(
                        "ERROR Telegram {method} to {chat} failed: {s} {}",
                        body.chars().take(300).collect::<String>()
                    );
                }
            }
        }
        Ok(ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_part() {
        assert_eq!(split_html("<b>hi</b>", 10), ["<b>hi</b>"]);
    }

    #[test]
    fn tags_are_closed_and_reopened() {
        let text = "<pre>aaaa\nbbbb\ncccc</pre>";
        // Python gives the same four parts, the last an empty <pre></pre> (a line over half the limit is cut
        // before its closing tag); tests/core_parity.rs checks many more cases against Python itself
        let parts = split_html(text, 16);
        assert_eq!(
            parts,
            [
                "<pre>aaaa\n</pre>",
                "<pre>bbbb\n</pre>",
                "<pre>cccc</pre>",
                "<pre></pre>"
            ]
        );
    }

    #[test]
    fn plain_text() {
        assert_eq!(
            plain("<b>a &amp; b</b> &#x27;c&#39; &lt;d&gt; &bogus;"),
            "a & b 'c' <d> &bogus;"
        );
        assert_eq!(esc("a<b>&'\""), "a&lt;b&gt;&amp;&#x27;&quot;");
    }
}
