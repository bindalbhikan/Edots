//! Returns SMS catch-up (scripts/phone/rework_sms.py, `.github/workflows/sms-catchup.yml`) as a shadow: which courier
//! SMS of the SMS sheet are worked again (sender, day, pending note), each SMS's POD link and what its download made
//! of the answer (PDF, Shadowfax's HTML sheet, an HTTP error, not a PDF), the fields sent to the sheet's web app, the
//! lines printed, the Telegram text of the SMS still failing and the exit code.
//!
//! The sheet, the POD downloads (and PDFium's text of a PDF) and the web app's answers are replayed from the
//! recording: the shadow never downloads, files an SMS or tells Telegram.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use chrono::{Duration, NaiveDateTime};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text, num_i64};

static COURIERS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)DLHVRY|SFX|XPBEES|EKART"));
static LINK: LazyLock<Regex> = LazyLock::new(|| re(r"https?://\S+"));
static EXPIRED: LazyLock<Regex> = LazyLock::new(|| re(r"HTTP 4\d\d|not a PDF"));
static WORK: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)https?://|\bOTP\b|\bcode\b"));
static NOT_DOWNLOADED: LazyLock<Regex> = LazyLock::new(|| re(r"POD not downloaded(?: \(([^)]*)\))?"));

#[allow(clippy::unwrap_used)] // fixed patterns, checked by the tests
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

/// A row of the SMS sheet (A: ?, B: sender, C: body, D: time, E: SIM, F: the Agent note), every cell as text.
pub type Row = Vec<String>;

/// Python's `str.strip()`: Unicode white space and the separators \x1c-\x1f.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// The first `n` characters (Python's `s[:n]`).
pub fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A row the catch-up works again: never worked (no note), failed (`error...`), or its POD missed for a passing
/// reason (not an HTTP 4xx answer nor a link that is not a PDF).
pub fn pending(note: &str) -> bool {
    let note = py_strip(note);
    if note.is_empty() || note.starts_with("error") {
        return true;
    }
    match NOT_DOWNLOADED.captures(note) {
        None => false,
        Some(c) => !EXPIRED.is_match(c.get(1).map_or("", |m| m.as_str())),
    }
}

/// The rows worked again, oldest first (stable on equal times): a courier sender, a time from `since`, and with
/// `--pending` an SMS with something to file (a link, an OTP, a code) and a pending note.
pub fn todo(rows: &[Row], since: &str, pending_only: bool) -> Vec<Row> {
    let mut out: Vec<Row> = rows
        .iter()
        .filter(|r| {
            r.len() > 4
                && COURIERS.is_match(&r[1])
                && r[3].as_str() >= since
                && (!pending_only || (WORK.is_match(&r[2]) && pending(r.get(5).map_or("", String::as_str))))
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| a[3].cmp(&b[3]));
    out
}

/// `--since`, else with `--pending` the day `days` before now, else "" (every SMS).
pub fn since(arg: &str, pending_only: bool, days: i64, now: Option<NaiveDateTime>) -> Result<String> {
    if !arg.is_empty() {
        return Ok(arg.to_string());
    }
    if !pending_only {
        return Ok(String::new());
    }
    let now = now.context("a --pending run without --since records its clock")?;
    Ok((now - Duration::days(days)).format("%Y-%m-%d").to_string())
}

/// The POD link of an SMS as the download asks it (trailing `.`, `,` and `)` cut).
pub fn link(body: &str) -> Option<String> {
    LINK.find(body)
        .map(|m| m.as_str().trim_end_matches(['.', ',', ')']).to_string())
}

/// What the download made of the answer: the POD fields sent with the SMS.
#[derive(Debug, Clone, PartialEq)]
pub enum Pod {
    /// No link in the SMS: nothing sent.
    None,
    /// A PDF (sent with its text, PDFium's).
    Pdf,
    /// Shadowfax's HTML sheet: the web app saves it as a PDF.
    Html,
    /// The reason noted on the row.
    Error(String),
}

/// A download as recorded: its error (any step), else its HTTP status and the first 512 bytes of the answer.
pub fn pod_of(fetch: &Map<String, Value>) -> Result<Pod> {
    if let Some(err) = fetch.get("error") {
        return Ok(Pod::Error(head(&as_text(err), 80)));
    }
    if !fetch.contains_key("link") {
        return Ok(Pod::None);
    }
    let status = fetch.get("status").and_then(num_i64).context("download status")?;
    if status != 200 {
        return Ok(Pod::Error(format!("HTTP {status}")));
    }
    let bytes = unbase64(fetch.get("head").and_then(Value::as_str).context("download head")?)?;
    if bytes.starts_with(b"%PDF-") {
        return Ok(Pod::Pdf);
    }
    let start = bytes
        .iter()
        .position(|b| !b" \t\n\r\x0b\x0c".contains(b))
        .unwrap_or(bytes.len());
    let lower = bytes[start..].to_ascii_lowercase();
    if lower.starts_with(b"<") && lower.windows(4).any(|w| w == b"html") {
        return Ok(Pod::Html);
    }
    Ok(Pod::Error("link is not a PDF".into()))
}

/// The fields sent to the web app (the key and the file bytes left out) and the names of every field but the key.
pub fn fields(r: &Row, pod: &Pod) -> (Value, Vec<String>) {
    let mut f = Map::new();
    for (k, v) in [("from", &r[1]), ("body", &r[2]), ("time", &r[3]), ("sim", &r[4])] {
        f.insert(k.into(), json!(v));
    }
    f.insert("rework".into(), json!("1"));
    let mut keys: BTreeSet<String> = ["from", "body", "time", "sim", "rework"]
        .iter()
        .map(|k| k.to_string())
        .collect();
    match pod {
        Pod::None => {}
        Pod::Pdf => {
            keys.insert("pdf".into());
            keys.insert("pdftext".into());
        }
        Pod::Html => {
            keys.insert("html".into());
        }
        Pod::Error(e) => {
            f.insert("pdferror".into(), json!(e));
            keys.insert("pdferror".into());
        }
    }
    (Value::Object(f), keys.into_iter().collect())
}

/// The web app's answer as the run reads it: its text stripped and cut at 60, or the failed call's error.
pub fn answer(sent: &Value) -> Result<String> {
    if let Some(name) = sent.get("failed").and_then(Value::as_str) {
        return Ok(format!("error: {name}"));
    }
    let text = sent.get("answer").and_then(Value::as_str).context("web app answer")?;
    Ok(head(py_strip(text), 60))
}

/// The line printed for one SMS: `time  sender(12)  POD(18)  answer`.
pub fn line(r: &Row, pod: &Pod, answer: &str) -> String {
    let got = match pod {
        Pod::Pdf => "POD".to_string(),
        Pod::Html => "POD (html)".to_string(),
        Pod::Error(e) => e.clone(),
        Pod::None => "-".to_string(),
    };
    format!("{}  {:<12}  {:<18}  {answer}", r[3], r[1], got)
}

/// The SMS still failing after the retry: those the web app did not answer "ok", then the worked rows whose note
/// (read again) starts with "error". Python's tuple of B, C and D is read before the key test, so a row shorter
/// than 4 cells stops the run (IndexError).
pub fn still_failing(todo: &[Row], answers: &[String], after: &[Row]) -> Result<Vec<String>> {
    let mut failed: Vec<String> = todo
        .iter()
        .zip(answers)
        .filter(|(_, a)| a.as_str() != "ok")
        .map(|(r, a)| format!("{} {}: {a}", r[3], r[1]))
        .collect();
    let keys: BTreeSet<(&str, &str, &str)> = todo
        .iter()
        .map(|r| (r[1].as_str(), r[2].as_str(), r[3].as_str()))
        .collect();
    for r in after {
        if r.len() < 4 {
            bail!("IndexError: list index out of range");
        }
        if keys.contains(&(r[1].as_str(), r[2].as_str(), r[3].as_str())) && r.len() > 5 && r[5].starts_with("error") {
            failed.push(format!("{} {}: {}", r[3], r[1], head(&r[5], 100)));
        }
    }
    Ok(failed)
}

/// The Telegram text of the SMS still failing (the first 20).
pub fn telegram_text(failed: &[String]) -> String {
    let lines: Vec<String> = failed.iter().take(20).map(|f| esc(f)).collect();
    format!(
        "⚠️ <b>Returns SMS catch-up</b>\n<i>still failing after a retry</i>\n\n{}",
        lines.join("\n")
    )
}

fn rows_of(v: &Value) -> Result<Vec<Row>> {
    v.as_array()
        .context("sheet rows")?
        .iter()
        .map(|r| Ok(r.as_array().context("sheet row")?.iter().map(as_text).collect()))
        .collect()
}

/// Standard base64 (the answer's first bytes).
fn unbase64(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => bail!("not base64: {:?}", ch as char),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("sms-catchup");
    let args = b.get("args")?;
    let pending_only = args["pending"].as_bool().unwrap_or(false);
    let mut log: Vec<String> = Vec::new();
    let mut code = 1;
    // where Python stopped outside the rules (the sheet or the web app call raised): compared up to there
    let mut outside = None;
    if !b.value("webapp").as_bool().unwrap_or(false) {
        log.push("SMS_WEBAPP_URL / SMS_WEBAPP_KEY not set".into());
    } else if !b.has("rows") {
        outside = Some("the SMS sheet was not read");
    } else {
        let now = if b.has("now") { Some(b.time("now")?) } else { None };
        let days = num_i64(&args["days"]).context("days")?;
        let since = since(&as_text(&args["since"]), pending_only, days, now)?;
        r.same_value("since", b.get("since")?, &json!(since));
        let rows = rows_of(b.get("rows")?)?;
        let todo = todo(&rows, &since, pending_only);
        r.same_value("SMS worked again", b.value("todo"), &json!(todo));
        log.push(format!("{} courier SMS", todo.len()));
        let sent = b.value("sent").as_array().cloned().unwrap_or_default();
        let (mut links, mut py_links, mut posted, mut py_posted, mut answers) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (i, row) in todo.iter().enumerate() {
            let Some(s) = sent.get(i) else {
                outside = Some("python sent fewer SMS");
                break;
            };
            let fetch = s["fetch"].as_object().cloned().unwrap_or_default();
            links.push(json!(link(&row[2])));
            py_links.push(fetch.get("link").cloned().unwrap_or(Value::Null));
            let pod = pod_of(&fetch)?;
            let (f, keys) = fields(row, &pod);
            posted.push(json!({"fields": f, "keys": keys}));
            py_posted.push(json!({"fields": s["fields"], "keys": s["keys"]}));
            if s.get("answer").is_none() && s.get("failed").is_none() {
                outside = Some("the web app call raised");
                break;
            }
            let a = answer(s)?;
            log.push(line(row, &pod, &a));
            answers.push(a);
        }
        if sent.len() > todo.len() {
            r.add(
                "SMS sent",
                false,
                format!("python {}, rust {}", sent.len(), todo.len()),
                Value::Null,
            );
        }
        r.same_value("POD links asked", &json!(py_links), &json!(links));
        r.same_value("fields sent", &json!(py_posted), &json!(posted));
        if outside.is_none() {
            let mut failed: Vec<String> = todo
                .iter()
                .zip(&answers)
                .filter(|(_, a)| a.as_str() != "ok")
                .map(|(row, a)| format!("{} {}: {a}", row[3], row[1]))
                .collect();
            let mut text = None;
            if pending_only && !todo.is_empty() {
                if !b.has("rows_after") {
                    outside = Some("the SMS sheet was not read again");
                } else {
                    match still_failing(&todo, &answers, &rows_of(b.get("rows_after")?)?) {
                        Ok(f) => {
                            failed = f;
                            text = (!failed.is_empty()).then(|| telegram_text(&failed));
                        }
                        Err(e) => {
                            r.same_value("run stopped", b.value("crash"), &json!(format!("{e:#}")));
                            r.same_text("printed lines", &printed(b).join("\n"), &log.join("\n"));
                            return Ok(r);
                        }
                    }
                }
            }
            if outside.is_none() {
                r.same_value(
                    "telegram text",
                    b.value("text"),
                    &text.map_or(Value::Null, Value::String),
                );
                code = i64::from(!failed.is_empty());
            }
        }
    }
    r.same_text("printed lines", &printed(b).join("\n"), &log.join("\n"));
    match outside {
        // Python's own failure, not a rule: the run stopped there in both (the crash is recorded)
        Some(why) => r.add(
            "run stopped",
            b.has("crash"),
            format!("python stopped outside the rules: {why}"),
            json!({"python": b.value("crash")}),
        ),
        None if b.has("crash") => r.add(
            "run stopped",
            false,
            "python stopped where rust did not".into(),
            json!({"python": b.value("crash")}),
        ),
        None => {
            r.same_value("exit code", b.get("exit")?, &json!(code));
        }
    }
    Ok(r)
}

fn printed(b: &Bundle) -> Vec<String> {
    b.value("log")
        .as_array()
        .map(|a| a.iter().map(as_text).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(sender: &str, body: &str, time: &str, note: &str) -> Row {
        ["1", sender, body, time, "SIM1", note]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn pending_notes() {
        assert!(pending(""));
        assert!(pending("  "));
        assert!(pending("error: timeout"));
        assert!(pending("POD not downloaded"));
        assert!(pending("POD not downloaded (timeout)"));
        assert!(!pending("POD not downloaded (HTTP 410)"));
        assert!(!pending("POD not downloaded (link is not a PDF)"));
        assert!(!pending("filed: 2 AWBs"));
    }

    #[test]
    fn picks_courier_sms_oldest_first() {
        let rows = vec![
            row("VM-SFXPOD", "OTP 1234", "2026-12-14 10:00", ""),
            row("AD-DLHVRY", "your code 9", "2026-12-13 09:00", "error: x"),
            row("JIO", "OTP 1", "2026-12-14 08:00", ""),
            row("VM-xpbees", "picked up", "2026-12-14 07:00", ""),
            row("VM-EKART", "https://x.in/a.pdf", "2026-12-12 07:00", ""),
        ];
        let got: Vec<String> = todo(&rows, "2026-12-13", true).iter().map(|r| r[3].clone()).collect();
        assert_eq!(got, ["2026-12-13 09:00", "2026-12-14 10:00"]);
        assert_eq!(todo(&rows, "", false).len(), 4);
    }

    #[test]
    fn link_and_download() {
        assert_eq!(link("see https://sfx.in/p/1).").as_deref(), Some("https://sfx.in/p/1"));
        assert_eq!(link("no link"), None);
        let mut f = Map::new();
        f.insert("link".into(), json!("x"));
        f.insert("status".into(), json!(200));
        f.insert("head".into(), json!("ICA8SFRNTD4="));
        assert_eq!(pod_of(&f).ok(), Some(Pod::Html));
        f.insert("head".into(), json!("JVBERi0xLjQ="));
        assert_eq!(pod_of(&f).ok(), Some(Pod::Pdf));
        f.insert("status".into(), json!(410));
        assert_eq!(pod_of(&f).ok(), Some(Pod::Error("HTTP 410".into())));
    }

    #[test]
    fn text_lists_twenty() {
        let failed: Vec<String> = (0..25).map(|i| format!("t{i} <s>")).collect();
        let t = telegram_text(&failed);
        assert_eq!(t.lines().count(), 3 + 20);
        assert!(t.ends_with("t19 &lt;s&gt;"));
    }
}
