//! The bots' small outward calls, on the wire (refused while the live switch is off; replayed in the tests):
//!
//! * the dashboard push (Python `workings/core/dashboard.py` `publish`)
//! * the ULTRON app's Agent mode phone jobs through the Telegram worker (`workings/core/phone.py`)
//! * the WhatsApp alert through CallMeBot (`integrations/whatsapp.py`)
//! * the Myntra portal login kept on the Telegram worker (`portals/myntra.py` `from_worker` / `save_to_worker`)
//! * GitHub Actions runs: lists, one run, its jobs, starting a workflow, running failed jobs again, and a run's
//!   encrypted output downloaded and unpacked (`integrations/github.py`, `integrations/crypto.py`)
//!
//! Each call says what Python says and returns what Python returns; a failure that never stops a Python run
//! (the dashboard, WhatsApp, the worker's login copy) is a `false` or an empty answer here too.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use chrono::{DateTime, FixedOffset, NaiveDateTime};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::config::env;
use ultron_core::wire::{self, Session, Wire};

use crate::util::{status_error, truthy};

fn session(wire: &Arc<dyn Wire>, timeout: u64) -> Session {
    Session::new(wire.clone(), Duration::from_secs(timeout))
}

/// The Telegram worker's address and token (DASHBOARD_URL / DASHBOARD_TOKEN).
#[derive(Clone, Debug, Default)]
pub struct Worker {
    pub url: String,
    pub token: String,
}

impl Worker {
    pub fn from_env() -> Self {
        Self {
            url: env("DASHBOARD_URL", ""),
            token: env("DASHBOARD_TOKEN", ""),
        }
    }
    fn set(&self) -> bool {
        !self.url.is_empty() && !self.token.is_empty()
    }
    fn base(&self) -> &str {
        self.url.trim_end_matches('/')
    }
    fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }
}

// ------------------------------------------------------------------------------------------------ dashboard

/// Posts a bot's latest numbers to the dashboard (worker /api/push/<key>), with `published_at`. Never fails a
/// run: false without the settings or on any error.
pub fn publish(wire: &Arc<dyn Wire>, w: &Worker, key: &str, data: &Value, now: NaiveDateTime) -> bool {
    if !w.set() {
        eprintln!("INFO Dashboard not configured (DASHBOARD_URL / DASHBOARD_TOKEN) - {key} not published");
        return false;
    }
    let mut body: Map<String, Value> = data.as_object().cloned().unwrap_or_default();
    body.insert(
        "published_at".into(),
        json!(now.format("%Y-%m-%dT%H:%M:%S").to_string()),
    );
    let s = session(wire, 30);
    let sent = s
        .post(&format!("{}/api/push/{key}", w.base()))
        .json(Value::Object(body))
        .headers(&[("authorization", &w.bearer()), ("content-type", "application/json")])
        .send();
    match sent {
        Ok(r) if r.status < 400 => true,
        Ok(r) => {
            eprintln!("WARNING Dashboard push {key} failed: HTTP {}", r.status);
            false
        }
        Err(e) => {
            eprintln!("WARNING Dashboard push {key} failed: {e}");
            false
        }
    }
}

// ------------------------------------------------------------------------------------------------ phone

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    /// Python PhoneUnavailable
    #[error("{0}")]
    Unavailable(String),
    /// an HTTP failure or an answer that is not JSON (Python catches these while it waits)
    #[error("{0}")]
    Call(String),
    #[error("{0}")]
    Other(String),
}

/// The time a wait has used: the real time, or the pauses taken when a replay does not wait.
struct Clock {
    start: Instant,
    slept: Duration,
}

impl Clock {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            slept: Duration::ZERO,
        }
    }
    fn elapsed(&self) -> f64 {
        self.start.elapsed().max(self.slept).as_secs_f64()
    }
    fn sleep(&mut self, s: &Session, secs: f64) {
        let d = Duration::from_secs_f64(secs.max(0.0));
        self.slept += d;
        s.sleep(d);
    }
}

pub struct Phone {
    s: Session,
    w: Worker,
}

impl Phone {
    pub fn new(wire: &Arc<dyn Wire>, w: Worker) -> Self {
        Self {
            s: session(wire, 60),
            w,
        }
    }

    fn call(
        &self,
        action: &str,
        params: &[(&str, &str)],
        body: Option<Value>,
    ) -> std::result::Result<Value, PhoneError> {
        if !self.w.set() {
            return Err(PhoneError::Unavailable(
                "DASHBOARD_URL / DASHBOARD_TOKEN not set".into(),
            ));
        }
        let mut call = self
            .s
            .post(&format!("{}/api/phone/{action}", self.w.base()))
            .query(params)
            .header("authorization", &self.w.bearer());
        if let Some(b) = body {
            call = call.json(b);
        }
        let r = call.send().map_err(|e| {
            if e.downcast_ref::<wire::SwitchOff>().is_some() || e.downcast_ref::<wire::ReplayMiss>().is_some() {
                PhoneError::Other(e.to_string())
            } else {
                PhoneError::Call(e.to_string())
            }
        })?;
        if let Some(msg) = status_error(&r) {
            return Err(PhoneError::Call(msg));
        }
        r.json().map_err(|e| PhoneError::Call(e.to_string()))
    }

    /// When the phone last asked for work: {at (epoch ms), device, battery, version}, {} if never.
    pub fn status(&self) -> std::result::Result<Value, PhoneError> {
        self.call("status", &[], None)
    }

    pub fn online(&self, now_ms: f64, minutes: f64) -> std::result::Result<bool, PhoneError> {
        let st = self.status()?;
        let at = st.get("at").and_then(Value::as_f64).unwrap_or(0.0);
        Ok(now_ms - at < minutes * 60.0 * 1000.0)
    }

    /// Queue a job for the phone and wait for its answers (item -> answer). `job_suffix` is the job id's random
    /// part ([`job_suffix`]); `now_ms` the clock of the phone's last ask at the start (epoch ms, moving with the wait).
    pub fn run_job(
        &self,
        kind: &str,
        items: &Value,
        wait_minutes: f64,
        poll_seconds: f64,
        suffix: &str,
        now_ms: f64,
    ) -> std::result::Result<Value, PhoneError> {
        if wait_minutes <= 0.0 || poll_seconds <= 0.0 {
            return Err(PhoneError::Other(
                "phone wait and poll intervals must be positive".into(),
            ));
        }
        let budget = wait_minutes * 60.0;
        let mut clock = Clock::new();
        let mut logged = false;
        loop {
            let ready = match self.online(now_ms + clock.elapsed() * 1000.0, 20.0) {
                Ok(r) => r,
                Err(PhoneError::Call(_)) => false,
                Err(e) => return Err(e),
            };
            let remaining = budget - clock.elapsed();
            if remaining <= 0.0 {
                return Err(PhoneError::Unavailable(format!(
                    "the phone did not reconnect within {wait_minutes:.0} minutes (check Agent mode and its connection)"
                )));
            }
            if ready {
                break;
            }
            if !logged {
                eprintln!(
                    "WARNING Agent mode phone is offline; waiting within the {wait_minutes:.0} minute job budget"
                );
                logged = true;
            }
            clock.sleep(&self.s, poll_seconds.min(remaining));
        }
        let job = format!("{kind}-{suffix}");
        self.call("job", &[], Some(json!({"id": job, "kind": kind, "items": items})))?;
        let mut taken = false;
        loop {
            let remaining = budget - clock.elapsed();
            if remaining <= 0.0 {
                break;
            }
            clock.sleep(&self.s, poll_seconds.min(remaining));
            let got = match self.call("collect", &[("job", &job)], None) {
                Ok(g) => g,
                Err(PhoneError::Call(e)) => {
                    eprintln!("WARNING Phone job {job}: collect failed ({e}), trying again");
                    continue;
                }
                Err(e) => return Err(e),
            };
            if got.get("missing").is_some_and(truthy) {
                return Err(PhoneError::Unavailable(format!(
                    "phone job {job} is gone from the worker"
                )));
            }
            if got.get("taken").is_some_and(truthy) {
                taken = true;
            }
            if got.get("done").is_some_and(truthy) {
                let results = got.get("results").cloned().filter(truthy).unwrap_or_else(|| json!({}));
                return Ok(results);
            }
        }
        Err(PhoneError::Unavailable(format!(
            "phone job {job} not finished in {wait_minutes:.0} minutes{}",
            if taken { "" } else { " (never taken)" }
        )))
    }
}

/// Ten hex digits for a phone job's id (Python `uuid4().hex[:10]`).
pub fn job_suffix() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{:010x}", (n ^ u128::from(std::process::id())) & 0xff_ffff_ffff)
}

// ------------------------------------------------------------------------------------------------ WhatsApp

pub const WHATSAPP_API: &str = "https://api.callmebot.com/whatsapp.php";
pub const WHATSAPP_MAX: usize = 1000;

/// One WhatsApp alert to the owner's number (CALLMEBOT_PHONE / CALLMEBOT_APIKEY); false when not set up or not sent.
pub fn whatsapp(wire: &Arc<dyn Wire>, phone: &str, key: &str, text: &str) -> bool {
    if phone.is_empty() || key.is_empty() {
        return false;
    }
    let text = if text.chars().count() > WHATSAPP_MAX {
        let head: String = text.chars().take(WHATSAPP_MAX - 20).collect();
        format!("{}\n... (see Telegram)", head.trim_end())
    } else {
        text.to_string()
    };
    let r = session(wire, 30)
        .get(WHATSAPP_API)
        .query(&[("phone", phone), ("text", &text), ("apikey", key)])
        .send();
    match r {
        Ok(r) if r.status < 400 && !r.text().to_lowercase().contains("invalid") => true,
        Ok(r) => {
            eprintln!("WARNING WhatsApp alert not sent: HTTP {}", r.status);
            false
        }
        Err(_) => {
            eprintln!("WARNING WhatsApp alert not sent");
            false
        }
    }
}

// ------------------------------------------------------------------------------------------------ Myntra login copy

/// The account's Myntra portal login last saved on the worker ("" when none or not set up).
pub fn myntra_session_read(wire: &Arc<dyn Wire>, w: &Worker, account: &str) -> String {
    if !w.set() {
        return String::new();
    }
    let r = session(wire, 30)
        .post(&format!("{}/api/myntra-session/read", w.base()))
        .query(&[("account", &account.to_lowercase())])
        .header("authorization", &w.bearer())
        .send();
    match r {
        Ok(r) if r.status == 200 => r.text(),
        Ok(r) => {
            eprintln!("INFO No Myntra session on the worker (HTTP {})", r.status);
            String::new()
        }
        Err(e) => {
            eprintln!("WARNING Myntra session not read from the worker: {e}");
            String::new()
        }
    }
}

/// Stores the account's renewed cookies on the worker after a run, quietly.
pub fn myntra_session_save(
    wire: &Arc<dyn Wire>,
    w: &Worker,
    cookies: &[Value],
    account: &str,
    now: NaiveDateTime,
) -> bool {
    if !w.set() || cookies.is_empty() {
        return false;
    }
    let body = json!({"savedAt": now.format("%Y-%m-%dT%H:%M:%S").to_string(), "source": "bot", "cookies": cookies});
    let r = session(wire, 30)
        .post(&format!("{}/api/myntra-session", w.base()))
        .query(&[("account", &account.to_lowercase())])
        .json(body)
        .headers(&[("authorization", &w.bearer()), ("content-type", "application/json")])
        .send();
    match r {
        Ok(r) if r.status < 400 => true,
        Ok(r) => {
            eprintln!("WARNING Renewed Myntra session not saved: HTTP {}", r.status);
            false
        }
        Err(e) => {
            eprintln!("WARNING Renewed Myntra session not saved: {e}");
            false
        }
    }
}

// ------------------------------------------------------------------------------------------------ GitHub

pub struct GitHub {
    s: Session,
    /// https://api.github.com/repos/<owner>/<repo>
    pub api: String,
    pub token: String,
    /// the seller's time zone, for `started_local`
    pub tz: FixedOffset,
}

impl GitHub {
    pub fn new(wire: &Arc<dyn Wire>, repo: &str, token: &str, tz: FixedOffset) -> Self {
        Self {
            s: session(wire, 60),
            api: format!("https://api.github.com/repos/{repo}"),
            token: token.into(),
            tz,
        }
    }

    /// GITHUB_TOKEN or GH_TOKEN, else the local git credential for github.com ("" when none).
    pub fn token_from_env() -> String {
        let t = env("GITHUB_TOKEN", "");
        let t = if t.is_empty() { env("GH_TOKEN", "") } else { t };
        if !t.is_empty() {
            return t;
        }
        let out = std::process::Command::new("git")
            .args(["credential", "fill"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                if let Some(mut i) = c.stdin.take() {
                    i.write_all(b"protocol=https\nhost=github.com\n\n")?;
                }
                c.wait_with_output()
            });
        out.ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .find_map(|l| l.strip_prefix("password=").map(String::from))
            })
            .unwrap_or_default()
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![("accept", "application/vnd.github+json".to_string())];
        if !self.token.is_empty() {
            h.push(("authorization", format!("Bearer {}", self.token)));
        }
        h
    }

    fn get(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{}{path}", self.api)
        };
        let h = self.headers();
        let pairs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let r = self.s.get(&url).query(params).headers(&pairs).send()?;
        if let Some(msg) = status_error(&r) {
            bail!(msg);
        }
        r.json()
    }

    fn local_time(&self, utc: Option<&str>) -> Value {
        let Some(t) = utc.filter(|t| !t.is_empty()) else {
            return Value::Null;
        };
        DateTime::parse_from_rfc3339(&t.replace('Z', "+00:00"))
            .map(|d| json!(d.with_timezone(&self.tz).format("%Y-%m-%d %H:%M %z").to_string()))
            .unwrap_or(Value::Null)
    }

    /// A run as the bots show it (Python `brief`).
    pub fn brief(&self, run: &Value) -> Value {
        let s = |k: &str| run.get(k).cloned().unwrap_or(Value::Null);
        let minutes = (|| {
            let a = DateTime::parse_from_rfc3339(&run.get("run_started_at")?.as_str()?.replace('Z', "+00:00")).ok()?;
            let b = DateTime::parse_from_rfc3339(&run.get("updated_at")?.as_str()?.replace('Z', "+00:00")).ok()?;
            let m = (b - a).num_milliseconds() as f64 / 60_000.0;
            Some(json!((m * 10.0).round_ties_even() / 10.0))
        })()
        .unwrap_or(Value::Null);
        let sha: String = run
            .get("head_sha")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(7)
            .collect();
        let attempt = run
            .get("run_attempt")
            .filter(|v| truthy(v))
            .and_then(Value::as_i64)
            .unwrap_or(1);
        json!({"id": s("id"), "workflow": s("name"), "status": s("status"), "conclusion": s("conclusion"),
               "event": s("event"), "started": s("run_started_at"),
               "started_local": self.local_time(run.get("run_started_at").and_then(Value::as_str)),
               "minutes": minutes, "commit": sha, "url": s("html_url"), "attempt": attempt})
    }

    /// Workflow file -> name.
    pub fn workflows(&self) -> Result<Map<String, Value>> {
        let d = self.get("/actions/workflows", &[("per_page", "100")])?;
        let mut out = Map::new();
        for w in d["workflows"].as_array().cloned().unwrap_or_default() {
            let path = w["path"].as_str().unwrap_or_default();
            let file = path.rsplit('/').next().unwrap_or_default().to_string();
            out.insert(file, w["name"].clone());
        }
        Ok(out)
    }

    pub fn runs(&self, workflow_file: &str, count: usize) -> Result<Vec<Value>> {
        let per = count.min(100).to_string();
        let d = self.get(
            &format!("/actions/workflows/{workflow_file}/runs"),
            &[("per_page", &per)],
        )?;
        Ok(d.get("workflow_runs")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|r| self.brief(r)).collect())
            .unwrap_or_default())
    }

    pub fn run(&self, run_id: i64) -> Result<Value> {
        let r = self.get(&format!("/actions/runs/{run_id}"), &[])?;
        let mut b = self.brief(&r);
        let path = r.get("path").and_then(Value::as_str).unwrap_or_default();
        b["workflow_file"] = json!(path.rsplit('/').next().unwrap_or_default());
        Ok(b)
    }

    pub fn jobs(&self, run_id: i64) -> Result<Value> {
        let d = self.get(&format!("/actions/runs/{run_id}/jobs"), &[])?;
        Ok(d.get("jobs").cloned().unwrap_or_else(|| json!([])))
    }

    /// Starts a workflow (workflow_dispatch), every input as text.
    pub fn dispatch(&self, workflow_file: &str, inputs: &Map<String, Value>, git_ref: &str) -> Result<()> {
        if self.token.is_empty() {
            bail!("no GitHub token (GITHUB_TOKEN / GH_TOKEN) to start a workflow");
        }
        let inputs: Map<String, Value> = inputs
            .iter()
            .map(|(k, v)| (k.clone(), json!(crate::util::py_str(v))))
            .collect();
        let h = self.headers();
        let pairs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let r = self
            .s
            .post(&format!("{}/actions/workflows/{workflow_file}/dispatches", self.api))
            .json(json!({"ref": git_ref, "inputs": inputs}))
            .headers(&pairs)
            .send()?;
        if r.status != 204 {
            bail!(
                "GitHub said {}: {}",
                r.status,
                r.text().chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let h = self.headers();
        let pairs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let r = self.s.get(url).headers(&pairs).send()?;
        if let Some(msg) = status_error(&r) {
            bail!(msg);
        }
        Ok(r.body)
    }

    /// The run's decrypted output (run.log + files) under `base`/<run id> (Python: output/agent/run-output); None
    /// when the run kept no encrypted output. One artifact: that artifact's output folder; several: a folder with one
    /// subfolder per artifact, named as the artifact. Each artifact is downloaded once; a finished run is kept whole
    /// (`<run id>.done`). `key`: ARTIFACT_KEY.
    pub fn output(&self, run_id: i64, base: &Path, key: &str) -> Result<Option<PathBuf>> {
        let dest = base.join(run_id.to_string());
        let done = base.join(format!("{run_id}.done"));
        let pick = |names: &[String]| -> Option<PathBuf> {
            match names {
                [] => None,
                [one] => Some(dest.join(one)),
                _ => Some(dest.clone()),
            }
        };
        if done.is_file() {
            let text = std::fs::read_to_string(&done)?;
            let names: Vec<String> = text.split('\n').filter(|n| !n.is_empty()).map(String::from).collect();
            return Ok(pick(&names));
        }
        let d = self.get(&format!("/actions/runs/{run_id}/artifacts"), &[("per_page", "100")])?;
        let arts = d
            .get("artifacts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut names: Vec<String> = vec![];
        for (index, art) in arts.iter().enumerate() {
            let name = artifact_dir(art.get("name").and_then(Value::as_str).unwrap_or(""), index);
            if !dest.join(&name).is_dir() {
                if key.is_empty() {
                    bail!("ARTIFACT_KEY not set: the run's output cannot be read");
                }
                let url = art
                    .get("archive_download_url")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let blob = self.get_bytes(url)?;
                let mut z = zip::ZipArchive::new(std::io::Cursor::new(blob))?;
                let member = z
                    .file_names()
                    .filter_map(|n| n.ok().map(|n| n.into_owned()))
                    .find(|n| n.ends_with("output.tar.gz.enc"));
                let Some(member) = member else {
                    continue; // an artifact that is not a run's encrypted output
                };
                let mut enc = vec![];
                std::io::Read::read_to_end(&mut z.by_name(&member)?, &mut enc)?;
                let data = crate::artifact::decrypt(&enc, key)?;
                let tmp = dest.join(format!(".{name}.part"));
                let _ = std::fs::remove_dir_all(&tmp);
                std::fs::create_dir_all(&tmp)?;
                crate::artifact::untar_gz(&data, &tmp)?;
                let inner = tmp.join("output");
                let from = if inner.is_dir() { inner } else { tmp.clone() };
                std::fs::rename(&from, dest.join(&name))?;
                let _ = std::fs::remove_dir_all(&tmp);
            }
            names.push(name);
        }
        if !names.is_empty() && self.run(run_id)?.get("status").and_then(Value::as_str) == Some("completed") {
            std::fs::write(&done, names.join("\n"))?;
        }
        Ok(pick(&names))
    }

    /// Runs the failed jobs of a finished run again (same run id, next attempt).
    pub fn rerun_failed(&self, run_id: i64) -> Result<()> {
        if self.token.is_empty() {
            bail!("no GitHub token (GITHUB_TOKEN / GH_TOKEN) to rerun a workflow");
        }
        let h = self.headers();
        let pairs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let r = self
            .s
            .post(&format!("{}/actions/runs/{run_id}/rerun-failed-jobs", self.api))
            .headers(&pairs)
            .send()?;
        if r.status != 201 {
            bail!(
                "GitHub said {}: {}",
                r.status,
                r.text().chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }
}

static PLAIN_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,120}$").expect("artifact name regex"));

/// A folder name for an artifact: its own name when it is a plain one, else its place in the list.
pub fn artifact_dir(name: &str, index: usize) -> String {
    if PLAIN_NAME.is_match(name) {
        name.to_string()
    } else {
        format!("artifact-{}", index + 1)
    }
}
