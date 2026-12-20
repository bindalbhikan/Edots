//! The model a working asks for its short note (Python `ultron/core/llm.py` + `core/models.py`): chat completions
//! at whichever provider has a key (Anthropic, OpenAI, Google AI Studio, NVIDIA, Groq, each at its OpenAI-compatible
//! address) or the seller's Cloudflare worker (Workers AI). The model is picked as Python picks it: AGENT_MODEL /
//! AGENT_MODEL_TIER / AGENT_MODEL_ORDER, else the app's control panel (worker GET /api/settings), else agent.toml
//! [model]; each provider's best model of the tier from its model list (kept a day in <output>/agent/models.json);
//! keys from the environment first, then the ones added in the app (worker GET /api/keys). When one fails the next is
//! tried; a key at its limit (402 / 429) or refused (401 / 403) rests, and a key added in the app is told why.
//!
//! [`tidy`] and [`md`] are Python's `core/style.tidy` and `integrations/telegram.md`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Value, json};

use crate::config::env;

/// A provider: its OpenAI-compatible address ("" = the worker), its key variables, its model families by tier (best
/// first) and the model used when its list cannot be read.
pub struct Provider {
    pub name: &'static str,
    pub base_url: &'static str,
    pub key_envs: &'static [&'static str],
    pub smart: &'static [&'static str],
    pub fast: &'static [&'static str],
    pub known_smart: &'static str,
    pub known_fast: &'static str,
}

pub const PROVIDERS: [Provider; 6] = [
    Provider {
        name: "anthropic",
        base_url: "https://api.anthropic.com/v1/",
        key_envs: &["ANTHROPIC_API_KEY"],
        smart: &[r"^claude-opus-\d+(-\d+)?$", r"^claude-sonnet-\d+(-\d+)?$"],
        fast: &[r"^claude-haiku-\d+(-\d+)?$", r"^claude-sonnet-\d+(-\d+)?$"],
        known_smart: "claude-opus-5-5",
        known_fast: "claude-haiku-5-5",
    },
    Provider {
        name: "openai",
        base_url: "https://api.openai.com/v1",
        key_envs: &["OPENAI_API_KEY"],
        smart: &[r"^gpt-\d+(\.\d+)?$"],
        fast: &[r"^gpt-\d+(\.\d+)?-mini$"],
        known_smart: "gpt-5",
        known_fast: "gpt-5-mini",
    },
    Provider {
        name: "google",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai/",
        key_envs: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        smart: &[r"^(models/)?gemini-pro-latest$", r"^(models/)?gemini-\d+(\.\d+)?-pro$"],
        fast: &[r"^(models/)?gemini-\d+(\.\d+)?-flash$"],
        known_smart: "gemini-pro-latest",
        known_fast: "gemini-2.5-flash",
    },
    Provider {
        name: "nvidia",
        base_url: "https://integrate.api.nvidia.com/v1",
        key_envs: &["NVIDIA_API_KEY"],
        smart: &[r"^openai/gpt-oss-120b$", r"^nvidia/.*nemotron.*(ultra|super).*$"],
        fast: &[r"^openai/gpt-oss-20b$", r"^nvidia/.*nemotron.*nano.*$"],
        known_smart: "openai/gpt-oss-120b",
        known_fast: "openai/gpt-oss-20b",
    },
    Provider {
        name: "groq",
        base_url: "https://api.groq.com/openai/v1",
        key_envs: &["GROQ_API_KEY"],
        smart: &[r"^openai/gpt-oss-120b$"],
        fast: &[r"^openai/gpt-oss-20b$"],
        known_smart: "openai/gpt-oss-120b",
        known_fast: "openai/gpt-oss-20b",
    },
    Provider {
        name: "cloudflare",
        base_url: "",
        key_envs: &[],
        smart: &[r"^@cf/openai/gpt-oss-120b$", r"^@cf/nvidia/nemotron"],
        fast: &[r"^@cf/openai/gpt-oss-20b$"],
        known_smart: "@cf/openai/gpt-oss-120b",
        known_fast: "@cf/openai/gpt-oss-20b",
    },
];
pub const DEFAULT_ORDER: [&str; 6] = ["anthropic", "openai", "google", "nvidia", "groq", "cloudflare"];

static SKIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)preview|exp|embed|tts|audio|image|vision|realtime|transcribe|search|guard|reward|moderation|coder|-\d{8}$|\d{4}-\d{2}-\d{2}",
    )
    .expect("skip")
});
const LIST_HOURS: u64 = 24;
const LIMIT_REST: f64 = 3600.0;
const CALL_TIMEOUT: u64 = 180;

fn provider(name: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.name == name)
}

fn now_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// One model on one key ("env", an app key's id, or "worker").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub provider: String,
    pub model: String,
    pub key: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.provider, self.model)
    }
}

/// `models.parse`: "provider:model", or a Workers AI id ("@cf/..."); None for "auto" / "".
pub fn parse(spec: &str) -> Result<Option<Choice>> {
    let spec = spec.trim();
    if spec.is_empty() || spec == "auto" {
        return Ok(None);
    }
    if spec.starts_with("@cf/") {
        return Ok(Some(Choice {
            provider: "cloudflare".into(),
            model: spec.into(),
            key: String::new(),
        }));
    }
    match spec.split_once(':') {
        Some((p, m)) if provider(p).is_some() && !m.is_empty() => Ok(Some(Choice {
            provider: p.into(),
            model: m.into(),
            key: String::new(),
        })),
        _ => bail!(
            "model {spec:?}: write provider:model ({}) or auto",
            DEFAULT_ORDER.join(", ")
        ),
    }
}

/// `models.version`: the numbers in an id (its last part), for "newest".
pub fn version(model_id: &str) -> Vec<u64> {
    static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("num"));
    let last = model_id.rsplit('/').next().unwrap_or(model_id);
    NUM.find_iter(last).filter_map(|m| m.as_str().parse().ok()).collect()
}

/// `models.best`: the provider's best model of the tier among `ids`; its known one when none matches.
pub fn best(p: &Provider, tier: &str, ids: &[String]) -> String {
    let usable: Vec<&String> = ids
        .iter()
        .filter(|i| !SKIP.is_match(i.rsplit('/').next().unwrap_or(i)))
        .collect();
    let families = if tier == "fast" { p.fast } else { p.smart };
    for family in families {
        let re = Regex::new(family).expect("family");
        let found: Vec<&&String> = usable.iter().filter(|i| re.is_match(i)).collect();
        if !found.is_empty() {
            // Python max(key=(version, -len)): the first of equal keys wins
            let mut top = found[0];
            for i in &found[1..] {
                let (a, b) = ((version(i), -(i.len() as i64)), (version(top), -(top.len() as i64)));
                if a > b {
                    top = i;
                }
            }
            return top.strip_prefix("models/").unwrap_or(top).to_string();
        }
    }
    if tier == "fast" { p.known_fast } else { p.known_smart }.to_string()
}

/// agent.toml [worker] and [model] (core/config.py).
struct Settings {
    worker_url: String,
    worker_token: String,
    model: String,
    tier: String,
    order: Vec<String>,
}

fn agent_toml() -> toml::Table {
    let path = crate::config::project_root().join("agent.toml");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

/// The model calls of one run: the keys, the resting ones and the clients (Python keeps them per process).
pub struct Llm {
    http: reqwest::blocking::Client,
    resting: Mutex<HashMap<String, f64>>,
    keys_cache: Mutex<Option<Vec<Value>>>,
    output: PathBuf,
}

impl Llm {
    pub fn new() -> Result<Self> {
        let output = std::env::var("ULTRON_OUTPUT").map_or_else(|_| PathBuf::from("output"), PathBuf::from);
        Ok(Self {
            http: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(CALL_TIMEOUT))
                .build()?,
            resting: Mutex::new(HashMap::new()),
            keys_cache: Mutex::new(None),
            output,
        })
    }

    fn worker(&self) -> (String, String) {
        let cfg = agent_toml();
        let w = cfg.get("worker").and_then(|v| v.as_table());
        let name = |k: &str, d: &str| {
            w.and_then(|t| t.get(k))
                .and_then(|v| v.as_str())
                .unwrap_or(d)
                .to_string()
        };
        (
            env(&name("url_env", "AGENT_WORKER_URL"), "")
                .trim_end_matches('/')
                .to_string(),
            env(&name("token_env", "AGENT_WORKER_TOKEN"), ""),
        )
    }

    fn worker_get(&self, path: &str) -> Option<Value> {
        let (url, token) = self.worker();
        if url.is_empty() || token.is_empty() {
            return None;
        }
        let r = self
            .http
            .get(format!("{url}{path}"))
            .bearer_auth(token)
            .timeout(Duration::from_secs(10))
            .send()
            .ok()?;
        if !r.status().is_success() {
            return None;
        }
        r.json().ok()
    }

    fn worker_send(&self, method: &str, path: &str, body: &Value) {
        let (url, token) = self.worker();
        if url.is_empty() || token.is_empty() || !crate::wire::live_on() {
            return;
        }
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::POST);
        let _ = self
            .http
            .request(m, format!("{url}{path}"))
            .bearer_auth(token)
            .json(body)
            .timeout(Duration::from_secs(10))
            .send();
    }

    fn settings(&self) -> Settings {
        let (worker_url, worker_token) = self.worker();
        let cfg = agent_toml();
        let m = cfg.get("model").and_then(|v| v.as_table());
        let toml_str = |k: &str, d: &str| {
            m.and_then(|t| t.get(k))
                .and_then(|v| v.as_str())
                .unwrap_or(d)
                .to_string()
        };
        let saved = self
            .worker_get("/api/settings")
            .filter(Value::is_object)
            .unwrap_or(Value::Null);
        let saved_str = |k: &str| {
            saved
                .get(k)
                .filter(|v| !v.is_null())
                .map(|v| v.as_str().map_or(v.to_string(), String::from))
        };
        let env_order: Vec<String> = env("AGENT_MODEL_ORDER", "")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        let saved_order: Vec<String> = saved
            .get("order")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let toml_order: Vec<String> = m
            .and_then(|t| t.get("order"))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_else(|| DEFAULT_ORDER.iter().map(|s| (*s).to_string()).collect());
        let order = if !env_order.is_empty() {
            env_order
        } else if !saved_order.is_empty() {
            saved_order
        } else {
            toml_order
        };
        let model = env(
            "AGENT_MODEL",
            &saved_str("model")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| toml_str("name", "auto")),
        );
        let tier = env(
            "AGENT_MODEL_TIER",
            &saved_str("tier")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| toml_str("tier", "smart")),
        );
        Settings {
            worker_url,
            worker_token,
            model,
            tier,
            order,
        }
    }

    /// `keys`: provider -> [(key id, secret)], the env key first, then the app's; the app's resting keys noted.
    fn keys(&self) -> HashMap<String, Vec<(String, String)>> {
        let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for p in &PROVIDERS {
            if p.name == "cloudflare" {
                continue;
            }
            if let Some(k) = p.key_envs.iter().map(|e| env(e, "")).find(|k| !k.is_empty()) {
                out.entry(p.name.into()).or_default().push(("env".into(), k));
            }
        }
        let app = {
            let mut cache = self.keys_cache.lock().expect("keys");
            if cache.is_none() {
                *cache = Some(
                    self.worker_get("/api/keys")
                        .and_then(|v| v.get("keys").and_then(Value::as_array).cloned())
                        .unwrap_or_default(),
                );
            }
            cache.clone().unwrap_or_default()
        };
        let now_ms = now_s() * 1000.0;
        for k in app {
            let (Some(p), Some(id), Some(secret)) = (
                k["provider"].as_str(),
                k.get("id").map(|v| v.as_str().map_or(v.to_string(), String::from)),
                k["key"].as_str(),
            ) else {
                continue;
            };
            if provider(p).is_none() || secret.is_empty() {
                continue;
            }
            let until = k["restingUntil"].as_f64().unwrap_or(0.0);
            if until > now_ms {
                let mut r = self.resting.lock().expect("resting");
                let e = r.entry(format!("{p}|{id}")).or_insert(0.0);
                *e = e.max(until / 1000.0);
            }
            out.entry(p.into()).or_default().push((id, secret.into()));
        }
        out
    }

    fn is_resting(&self, c: &Choice) -> bool {
        self.resting
            .lock()
            .expect("resting")
            .get(&format!("{}|{}", c.provider, c.key))
            .copied()
            .unwrap_or(0.0)
            > now_s()
    }

    fn rest(&self, c: &Choice, status: &str, error: &str, until: f64) {
        self.resting
            .lock()
            .expect("resting")
            .insert(format!("{}|{}", c.provider, c.key), until);
        if !["", "env", "worker"].contains(&c.key.as_str()) {
            let err: String = error.chars().take(200).collect();
            self.worker_send(
                "POST",
                "/api/keys/report",
                &json!({"id": c.key, "status": status, "error": err, "until": (until * 1000.0) as i64}),
            );
        }
    }

    fn base_and_secret(
        &self,
        c: &Choice,
        keys: &HashMap<String, Vec<(String, String)>>,
        s: &Settings,
    ) -> (String, String) {
        if c.provider == "cloudflare" {
            return (format!("{}/api", s.worker_url), s.worker_token.clone());
        }
        let found = keys.get(&c.provider).cloned().unwrap_or_default();
        let secret = found
            .iter()
            .find(|(k, _)| *k == c.key)
            .or_else(|| found.first())
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        (provider(&c.provider).map_or("", |p| p.base_url).to_string(), secret)
    }

    /// `ModelLists.ids`: a provider's model ids, read once a day.
    fn list_ids(&self, name: &str, keys: &HashMap<String, Vec<(String, String)>>, s: &Settings) -> Vec<String> {
        let path = self.output.join("agent").join("models.json");
        let mut saved: serde_json::Map<String, Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let entry = saved.get(name).cloned().unwrap_or(Value::Null);
        let old: Vec<String> = entry["ids"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if entry["at"].as_f64().unwrap_or(0.0) > now_s() - (LIST_HOURS * 3600) as f64 && !old.is_empty() {
            return old;
        }
        let usable = keys
            .get(name)
            .and_then(|ks| {
                ks.iter()
                    .find(|(k, _)| {
                        !self.is_resting(&Choice {
                            provider: name.into(),
                            model: String::new(),
                            key: k.clone(),
                        })
                    })
                    .map(|(k, _)| k.clone())
            })
            .unwrap_or_default();
        let c = Choice {
            provider: name.into(),
            model: String::new(),
            key: usable,
        };
        let (base, secret) = self.base_and_secret(&c, keys, s);
        let fetch = || -> Result<Vec<String>> {
            if !crate::wire::live_on() {
                bail!(crate::wire::SwitchOff(format!("{name} model list")));
            }
            let url = format!("{}/models", base.trim_end_matches('/'));
            let v: Value = self
                .http
                .get(url)
                .bearer_auth(secret)
                .timeout(Duration::from_secs(30))
                .send()?
                .error_for_status()?
                .json()?;
            let mut ids: Vec<String> = v["data"]
                .as_array()
                .map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect())
                .unwrap_or_default();
            ids.sort();
            Ok(ids)
        };
        match fetch() {
            Ok(ids) => {
                saved.insert(name.into(), json!({"at": now_s() as i64, "ids": ids}));
                self.worker_send("PUT", "/api/models", &json!({name: ids}));
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&path, Value::Object(saved).to_string());
                ids
            }
            Err(_) => old,
        }
    }

    /// `choices`: the models to try now, best first; a resting key goes last.
    pub fn choices(&self) -> Result<Vec<Choice>> {
        let s = self.settings();
        let keys = self.keys();
        if !["smart", "fast"].contains(&s.tier.as_str()) {
            bail!("[model] tier must be one of smart, fast");
        }
        let worker_ready = !s.worker_url.is_empty() && !s.worker_token.is_empty();
        let on_keys = |p: &str, m: &str| -> Vec<Choice> {
            if p == "cloudflare" {
                return vec![Choice {
                    provider: p.into(),
                    model: m.into(),
                    key: "worker".into(),
                }];
            }
            keys.get(p)
                .map(|ks| {
                    ks.iter()
                        .map(|(k, _)| Choice {
                            provider: p.into(),
                            model: m.into(),
                            key: k.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut out: Vec<Choice> = match parse(&s.model)? {
            Some(pin) => on_keys(&pin.provider, &pin.model),
            None => Vec::new(),
        };
        let mut seen = Vec::new();
        for name in &s.order {
            let Some(p) = provider(name) else {
                bail!("[model] order: unknown provider {name:?}")
            };
            let ok = if p.name == "cloudflare" {
                worker_ready
            } else {
                keys.get(p.name).is_some_and(|k| !k.is_empty())
            };
            if !ok || seen.contains(name) {
                continue;
            }
            seen.push(name.clone());
            let ids = self.list_ids(name, &keys, &s);
            let mut models = vec![best(p, &s.tier, &ids)];
            if p.name == "cloudflare" {
                models.push(p.known_smart.into());
                models.push(p.known_fast.into());
            }
            for m in models {
                for c in on_keys(name, &m) {
                    if !out.contains(&c) {
                        out.push(c);
                    }
                }
            }
        }
        // sorted(found, key=resting): stable, the resting ones last
        let (fresh, tired): (Vec<Choice>, Vec<Choice>) = out.into_iter().partition(|c| !self.is_resting(c));
        Ok(fresh.into_iter().chain(tired).collect())
    }

    /// `chat`: one chat-completions answer (OpenAI shape, "model" = "provider:model"); the next model when one fails.
    pub fn chat(&self, messages: &Value, max_tokens: u32) -> Result<Value> {
        if !crate::wire::live_on() {
            bail!(crate::wire::SwitchOff("model call".into()));
        }
        let tried = self.choices()?;
        if tried.is_empty() {
            bail!(
                "no model: set a key (ANTHROPIC_API_KEY, OPENAI_API_KEY, GEMINI_API_KEY, NVIDIA_API_KEY, GROQ_API_KEY) \
                 or the worker"
            );
        }
        let s = self.settings();
        let keys = self.keys();
        let mut failed = Vec::new();
        for c in tried {
            let (base, secret) = self.base_and_secret(&c, &keys, &s);
            let body = json!({"model": c.model, "messages": messages, "max_tokens": max_tokens});
            let url = format!("{}/chat/completions", base.trim_end_matches('/'));
            let why = match self.http.post(url).bearer_auth(secret).json(&body).send() {
                Ok(r) => {
                    let status = r.status().as_u16();
                    if status >= 400 {
                        let wait = r
                            .headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from);
                        let text: String = r.text().unwrap_or_default().chars().take(200).collect();
                        let why = format!("HTTP {status} {text}");
                        if status == 402 || status == 429 {
                            let rest = wait.and_then(|w| w.parse::<f64>().ok()).unwrap_or(LIMIT_REST);
                            self.rest(&c, "limit", &why, now_s() + rest);
                        } else if status == 401 || status == 403 {
                            self.rest(&c, "bad", &why, now_s() + 24.0 * 3600.0);
                        }
                        why
                    } else {
                        match r.json::<Value>() {
                            Ok(mut data) if data["choices"].as_array().is_some_and(|a| !a.is_empty()) => {
                                if !failed.is_empty() {
                                    eprintln!("WARNING model: {c} answered after {}", failed.join("; "));
                                }
                                data["model"] = json!(c.to_string());
                                return Ok(data);
                            }
                            Ok(data) => {
                                format!("no answer: {}", data.to_string().chars().take(200).collect::<String>())
                            }
                            Err(e) => format!("APIError: {}", e.to_string().chars().take(200).collect::<String>()),
                        }
                    }
                }
                Err(e) => format!(
                    "APIConnectionError: {}",
                    e.to_string().chars().take(200).collect::<String>()
                ),
            };
            failed.push(format!("{c} ({why})"));
        }
        Err(anyhow!("every model failed: {}", failed.join("; ")))
    }
}

/// `core/style.tidy`: the model's answer as plain phone text.
pub fn tidy(text: &str) -> String {
    static DASHES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[\u{2010}\u{2011}\u{2012}\u{2013}\u{2014}\u{2212}]").expect("dashes"));
    static SPACES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[\u{00a0}\u{2007}\u{2009}\u{202f}]").expect("spaces"));
    static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").expect("bold"));
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s{0,3}#{1,6}\s*").expect("head"));
    let t = SPACES.replace_all(&DASHES.replace_all(text, "-"), " ").into_owned();
    let t = BOLD.replace_all(&t, "$1").into_owned();
    let t = HEAD.replace_all(&t, "").into_owned();
    let mut out: Vec<&str> = Vec::new();
    for ln in t.trim().lines().map(str::trim_end) {
        if !ln.is_empty() || out.last().is_some_and(|l| !l.is_empty()) {
            out.push(ln);
        }
    }
    out.join("\n").trim().to_string()
}

/// `integrations/telegram.md`: light markdown as Telegram HTML, one line at a time.
pub fn md(text: &str) -> String {
    static SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\|?[\s:|-]*-[\s:|-]*\|?\s*$").expect("sep"));
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s{0,3}#{1,6}\s*(.+)$").expect("head"));
    static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)[-*]\s+").expect("bullet"));
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]+)`").expect("code"));
    static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").expect("bold"));
    let mut out = Vec::new();
    for line in crate::telegram::esc(text).lines() {
        if SEP.is_match(line) {
            continue;
        }
        let mut line = line.to_string();
        if line.trim().starts_with('|') {
            line = line
                .trim()
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
        }
        let line = HEAD.replace(&line, "<b>$1</b>").into_owned();
        let line = BULLET.replace(&line, "${1}• ").into_owned();
        let line = CODE.replace_all(&line, "<code>$1</code>").into_owned();
        out.push(BOLD.replace_all(&line, "<b>$1</b>").trim_end().to_string());
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_model_of_a_list() {
        let ids: Vec<String> = [
            "claude-opus-4-1",
            "claude-opus-5-5",
            "claude-opus-5-5-20260101",
            "claude-haiku-5-5",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        assert_eq!(best(&PROVIDERS[0], "smart", &ids), "claude-opus-5-5");
        assert_eq!(best(&PROVIDERS[0], "fast", &ids), "claude-haiku-5-5");
        assert_eq!(best(&PROVIDERS[1], "smart", &[]), "gpt-5");
        let g: Vec<String> = vec!["models/gemini-2.5-flash".into(), "models/gemini-3-flash".into()];
        assert_eq!(best(&PROVIDERS[2], "fast", &g), "gemini-3-flash");
    }

    #[test]
    fn tidy_and_md_as_python() {
        assert_eq!(tidy("## Head\n\n\n**a** \u{2014} b  \nc"), "Head\n\na - b\nc");
        assert_eq!(md("- **x** <y>\n|a|b|\n|---|---|"), "• <b>x</b> &lt;y&gt;\na · b");
        assert!(parse("auto").unwrap_or_default().is_none());
        assert!(parse("nobody:x").is_err());
    }
}
