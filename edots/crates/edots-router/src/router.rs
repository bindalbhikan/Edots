//! The router (docs/edots/architecture.md, AI router): picks the provider for a step from the owner's order for its
//! tier, skips one without a key, switched off, resting or over budget, falls back on any failure and logs every
//! call.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use edots_core::{EdotsConfig, LlmCall, Store, Tier, WorkerClient};
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::chat::{ChatRequest, ChatResponse, Message};
use crate::providers::{PROVIDERS, ProviderDef, provider};

/// What a provider answered.
#[derive(Debug)]
pub enum Reply {
    /// HTTP status and JSON body.
    Http(u16, Value),
    /// No answer in time.
    Timeout,
    /// Could not connect.
    Failed(String),
}

/// Sends one chat-completions request. Tests use a scripted one.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn post(&self, url: &str, key: &str, body: &Value, timeout: Duration) -> Reply;
}

/// The real one, over HTTPS.
pub struct HttpTransport {
    http: reqwest::Client,
}

impl HttpTransport {
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder().user_agent("edots").build()?,
        })
    }
}

#[async_trait]
impl Transport for HttpTransport {
    async fn post(&self, url: &str, key: &str, body: &Value, timeout: Duration) -> Reply {
        let mut req = self.http.post(url).timeout(timeout).json(body);
        if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        match req.send().await {
            Ok(r) => {
                let status = r.status().as_u16();
                let text = r.text().await.unwrap_or_default();
                Reply::Http(
                    status,
                    serde_json::from_str(&text).unwrap_or(json!({"raw": text})),
                )
            }
            Err(e) if e.is_timeout() => Reply::Timeout,
            Err(e) => Reply::Failed(e.to_string()),
        }
    }
}

/// One key of a provider: where it came from ("env:GROQ_API_KEY:1", an app key id) and its value.
#[derive(Clone)]
pub struct Key {
    pub id: String,
    pub secret: String,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Key({})", self.id)
    }
}

/// Every key of every provider.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    pub by_provider: HashMap<String, Vec<Key>>,
    /// The worker (Workers AI) and the local llama-server: no key, an address.
    pub worker_base: Option<(String, String)>,
    pub local_base: Option<String>,
}

impl Keys {
    /// Keys from the environment: each provider's variables, several keys comma separated.
    pub fn from_env(cfg: &EdotsConfig) -> Self {
        let mut by_provider: HashMap<String, Vec<Key>> = HashMap::new();
        for p in &PROVIDERS {
            for var in p.key_envs {
                let Ok(v) = std::env::var(var) else { continue };
                for (i, k) in v
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .enumerate()
                {
                    by_provider.entry(p.name.into()).or_default().push(Key {
                        id: format!("env:{var}:{}", i + 1),
                        secret: k.into(),
                    });
                }
            }
        }
        let worker_url = std::env::var(&cfg.worker_url_env).unwrap_or_default();
        let worker_token = std::env::var(&cfg.worker_token_env).unwrap_or_default();
        Self {
            by_provider,
            worker_base: (!worker_url.is_empty() && !worker_token.is_empty()).then(|| {
                (
                    format!("{}/api", worker_url.trim_end_matches('/')),
                    worker_token,
                )
            }),
            local_base: std::env::var("LLAMA_SERVER_URL")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_string()),
        }
    }

    /// Adds the keys the owner saved in the app (worker GET /api/keys, decrypted only for the agent).
    pub async fn add_app_keys(&mut self, worker: &WorkerClient) {
        match worker.ok(reqwest::Method::GET, "/api/keys", None).await {
            Ok(v) => {
                for k in v["keys"].as_array().into_iter().flatten() {
                    let (Some(id), Some(p), Some(secret)) =
                        (k["id"].as_str(), k["provider"].as_str(), k["key"].as_str())
                    else {
                        continue;
                    };
                    self.by_provider.entry(p.into()).or_default().push(Key {
                        id: format!("app:{id}"),
                        secret: secret.into(),
                    });
                }
            }
            Err(e) => warn!("app keys not read: {e}"),
        }
    }

    /// Whether a provider can be called at all.
    pub fn has(&self, name: &str) -> bool {
        match name {
            "cloudflare" => self.worker_base.is_some(),
            "local" => self.local_base.is_some(),
            _ => self.by_provider.get(name).is_some_and(|k| !k.is_empty()),
        }
    }

    fn base_and_keys(&self, p: &ProviderDef) -> Option<(String, Vec<Key>)> {
        match p.name {
            "cloudflare" => self.worker_base.as_ref().map(|(b, t)| {
                (
                    b.clone(),
                    vec![Key {
                        id: "worker".into(),
                        secret: t.clone(),
                    }],
                )
            }),
            "local" => self.local_base.as_ref().map(|b| {
                let keys = self.by_provider.get("local").cloned().unwrap_or_default();
                let keys = if keys.is_empty() {
                    vec![Key {
                        id: "local".into(),
                        secret: String::new(),
                    }]
                } else {
                    keys
                };
                (format!("{b}/v1"), keys)
            }),
            _ => self
                .by_provider
                .get(p.name)
                .filter(|k| !k.is_empty())
                .map(|k| (p.base_url.to_string(), k.clone())),
        }
    }
}

/// Resting keys and the circuit breaker.
#[derive(Default)]
struct Health {
    resting: HashMap<String, Instant>,
    failures: HashMap<String, VecDeque<Instant>>,
    open_until: HashMap<String, Instant>,
}

const BREAKER_FAILS: usize = 3;
const BREAKER_WINDOW: Duration = Duration::from_secs(300);
/// A call that took this long and still gave no answer counts as slow.
const SLOW_MS: u64 = 20_000;
const BREAKER_REST: Duration = Duration::from_secs(600);
const LIMIT_REST: Duration = Duration::from_secs(3600);
const REFUSED_REST: Duration = Duration::from_secs(86_400);
const PRIORITY_CACHE: Duration = Duration::from_secs(60);

impl Health {
    fn key_ok(&self, id: &str) -> bool {
        self.resting.get(id).is_none_or(|t| Instant::now() >= *t)
    }
    fn provider_ok(&self, p: &str) -> bool {
        self.open_until.get(p).is_none_or(|t| Instant::now() >= *t)
    }
    /// One slow failure (a timeout, or a broken answer after 20 s) rests the provider at once.
    fn rest(&mut self, p: &str) {
        warn!("{p}: slow without an answer, skipped for 10 minutes");
        self.open_until
            .insert(p.into(), Instant::now() + BREAKER_REST);
    }
    fn fail(&mut self, p: &str) {
        let now = Instant::now();
        let q = self.failures.entry(p.into()).or_default();
        q.push_back(now);
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) > BREAKER_WINDOW)
        {
            q.pop_front();
        }
        if q.len() >= BREAKER_FAILS {
            warn!("{p}: {BREAKER_FAILS} failures in 5 minutes, skipped for 10 minutes");
            self.open_until.insert(p.into(), now + BREAKER_REST);
            q.clear();
        }
    }
}

/// How one provider's turn ended.
enum Outcome {
    Answer(ChatResponse),
    /// Try the next provider; the reason, for the error when every one fails.
    Next(String),
}

/// The router.
pub struct Router {
    cfg: Arc<EdotsConfig>,
    store: Arc<dyn Store>,
    transport: Arc<dyn Transport>,
    keys: Keys,
    health: Mutex<Health>,
    priority: Mutex<HashMap<Tier, (Instant, Vec<String>)>>,
    /// Providers never used by this process (shadow runs leave the Python agent's free quota alone).
    skip: Vec<String>,
}

impl Router {
    /// Never use these providers in this process.
    pub fn skipping(mut self, providers: &[String]) -> Self {
        self.skip = providers.to_vec();
        self
    }

    pub fn new(
        cfg: Arc<EdotsConfig>,
        store: Arc<dyn Store>,
        transport: Arc<dyn Transport>,
        keys: Keys,
    ) -> Self {
        Self {
            cfg,
            store,
            transport,
            keys,
            health: Mutex::new(Health::default()),
            priority: Mutex::new(HashMap::new()),
            skip: Vec::new(),
        }
    }

    fn health(&self) -> std::sync::MutexGuard<'_, Health> {
        self.health.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The order for a tier: the owner's saved order (switched-off providers left out), else agent.toml's; kept a
    /// minute.
    pub async fn order(&self, tier: Tier) -> Vec<String> {
        if let Some((at, list)) = self
            .priority
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&tier)
            .cloned()
            && at.elapsed() < PRIORITY_CACHE
        {
            return list;
        }
        let list = match self.store.priority(tier).await {
            Ok(Some(p)) => p
                .providers
                .into_iter()
                .filter(|s| s.on)
                .map(|s| s.name)
                .collect(),
            Ok(None) => self.cfg.priority.get(&tier).cloned().unwrap_or_default(),
            Err(e) => {
                warn!("owner's model order not read ({e}); agent.toml's is used");
                self.cfg.priority.get(&tier).cloned().unwrap_or_default()
            }
        };
        self.priority
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tier, (Instant::now(), list.clone()));
        list
    }

    /// The model a provider uses for a tier: agent.toml's fixed one, else the built-in one.
    pub fn model_for(&self, p: &ProviderDef, tier: Tier) -> Option<String> {
        self.cfg
            .models
            .get(p.name)
            .and_then(|m| m.get(tier.as_str()))
            .cloned()
            .or_else(|| p.model(tier).map(String::from))
    }

    /// Per provider: has a key, free, model per tier (for `edots check` and the app's AI priority screen).
    pub fn status(&self) -> Vec<Value> {
        PROVIDERS
            .iter()
            .map(|p| {
                json!({"provider": p.name, "key": self.keys.has(p.name), "free": p.free,
                       "models": Tier::ALL.iter().map(|t| (t.as_str(), self.model_for(p, *t)))
                           .collect::<HashMap<_, _>>()})
            })
            .collect()
    }

    fn timeout(tier: Tier) -> Duration {
        match tier {
            // a free reasoning model on a long report needs more than 30 s
            // a free model that has not answered in a minute rarely does; the next provider is faster
            Tier::Tiny | Tier::Fast => Duration::from_secs(60),
            Tier::Smart => Duration::from_secs(60),
            Tier::Strong => Duration::from_secs(180),
        }
    }

    fn price(&self, model: &str, tin: u64, tout: u64) -> f64 {
        self.cfg.prices.get(model).map_or(0.0, |[i, o]| {
            (tin as f64 * i + tout as f64 * o) / 1_000_000.0
        })
    }

    /// One model call, falling back across providers.
    pub async fn complete(&self, req: &ChatRequest) -> Result<ChatResponse> {
        let order = self.order(req.tier).await;
        let budget = self.cfg.limits.daily_budget_usd;
        let mut paid_allowed = budget > 0.0;
        if paid_allowed {
            match self.store.spent_today().await {
                Ok(spent) if spent >= budget => {
                    warn!("daily model budget of ${budget:.2} reached: free providers only");
                    paid_allowed = false;
                }
                Ok(_) => {}
                Err(e) => {
                    warn!("today's spend not read ({e}): free providers only");
                    paid_allowed = false;
                }
            }
        }
        let need = req.approx_tokens();
        let mut tried: Vec<String> = Vec::new();
        let mut rested: Vec<String> = Vec::new();
        // a resting provider is tried again only when every other one has failed: better slow than no answer
        for (pass, list) in [(0, order.clone()), (1, Vec::new())] {
            let list = if pass == 0 {
                list
            } else {
                std::mem::take(&mut rested)
            };
            for name in &list {
                let Some(p) = provider(name) else {
                    tried.push(format!("{name} (unknown provider)"));
                    continue;
                };
                if req.avoid.as_deref() == Some(p.name) || self.skip.iter().any(|s| s == p.name) {
                    continue;
                }
                if !p.free && !paid_allowed {
                    continue;
                }
                if pass == 0 && !self.health().provider_ok(p.name) {
                    tried.push(format!("{} (resting after failures)", p.name));
                    rested.push(p.name.to_string());
                    continue;
                }
                let Some(model) = self.model_for(p, req.tier) else {
                    continue;
                };
                if need > p.max_request_tokens {
                    tried.push(format!("{} (request too long)", p.name));
                    continue;
                }
                let Some((base, keys)) = self.keys.base_and_keys(p) else {
                    continue;
                };
                match self.try_provider(p, &model, &base, &keys, req).await {
                    Outcome::Answer(r) => {
                        if !tried.is_empty() {
                            info!(
                                "{}:{} answered after {}",
                                r.provider,
                                r.model,
                                tried.join("; ")
                            );
                        }
                        return Ok(r);
                    }
                    Outcome::Next(why) => tried.push(format!("{} ({why})", p.name)),
                }
            }
        }
        if tried.is_empty() {
            return Err(anyhow!(
                "no model provider is usable for the {} tier: add a key (GROQ_API_KEY, GEMINI_API_KEY, OPENROUTER_API_KEY) \
                 or the worker address",
                req.tier.as_str()
            ));
        }
        Err(anyhow!("every model failed: {}", tried.join("; ")))
    }

    async fn try_provider(
        &self,
        p: &ProviderDef,
        model: &str,
        base: &str,
        keys: &[Key],
        req: &ChatRequest,
    ) -> Outcome {
        let url = format!("{}/chat/completions", base.trim_end_matches('/'));
        // every message carries a text content, "" with tool calls (Workers AI refuses a missing one)
        let messages: Vec<Message> = req
            .messages
            .iter()
            .map(|m| {
                let mut m = m.clone();
                m.content.get_or_insert_with(String::new);
                for call in &mut m.tool_calls {
                    call.extra_content = signed(p.name, call.extra_content.take());
                }
                m
            })
            .collect();
        let mut body = json!({"model": model, "messages": messages, "max_tokens": req.max_tokens});
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(req.tools.iter().map(|t| t.to_openai()).collect());
        }
        if req.json && req.tools.is_empty() {
            body["response_format"] = json!({"type": "json_object"});
        }
        let mut last = String::from("no usable key");
        for key in keys {
            if !self.health().key_ok(&key.id) {
                last = "every key resting".into();
                continue;
            }
            // a 5xx or timeout gets one more try after a short wait; a broken answer one repair try
            let mut attempts = 0;
            loop {
                attempts += 1;
                let started = Instant::now();
                let reply = self
                    .transport
                    .post(&url, &key.secret, &body, Self::timeout(req.tier))
                    .await;
                let ms = started.elapsed().as_millis() as u64;
                let (outcome, retry, why) = match reply {
                    Reply::Http(200, v) => match parse_answer(&v, !req.tools.is_empty()) {
                        Ok((message, tin, tout)) => {
                            let cost = if p.free {
                                0.0
                            } else {
                                self.price(model, tin, tout)
                            };
                            self.log(req, p.name, model, &key.id, tin, tout, cost, ms, "ok")
                                .await;
                            return Outcome::Answer(ChatResponse {
                                message,
                                provider: p.name.into(),
                                model: model.into(),
                                tokens_in: tin,
                                tokens_out: tout,
                                cost_usd: cost,
                            });
                        }
                        // a broken answer gets one repair try only when it came back fast
                        Err(why) => ("bad_output", attempts < 2 && ms < SLOW_MS, why),
                    },
                    Reply::Http(s @ (402 | 429), v) => {
                        self.health()
                            .resting
                            .insert(key.id.clone(), Instant::now() + LIMIT_REST);
                        ("rate_limited", false, format!("HTTP {s} {}", short(&v)))
                    }
                    Reply::Http(s @ (401 | 403), v) => {
                        self.health()
                            .resting
                            .insert(key.id.clone(), Instant::now() + REFUSED_REST);
                        ("refused", false, format!("HTTP {s} {}", short(&v)))
                    }
                    Reply::Http(s, v) if s >= 500 => {
                        ("error", attempts < 2, format!("HTTP {s} {}", short(&v)))
                    }
                    Reply::Http(s, v) => ("error", false, format!("HTTP {s} {}", short(&v))),
                    // a timeout is not tried again: the next provider answers sooner
                    Reply::Timeout => ("timeout", false, "timeout".into()),
                    Reply::Failed(e) => ("error", attempts < 2, e.chars().take(120).collect()),
                };
                self.log(req, p.name, model, &key.id, 0, 0, 0.0, ms, outcome)
                    .await;
                last = why;
                if retry {
                    tokio::time::sleep(Duration::from_millis(if outcome == "bad_output" {
                        0
                    } else {
                        1500
                    }))
                    .await;
                    continue;
                }
                match outcome {
                    // the next key of the same provider
                    "rate_limited" | "refused" => break,
                    _ => {
                        if outcome == "timeout" || (outcome == "bad_output" && ms >= SLOW_MS) {
                            // slow and no answer: this provider rests for the rest of the task
                            self.health().rest(p.name);
                        } else {
                            self.health().fail(p.name);
                        }
                        return Outcome::Next(last);
                    }
                }
            }
        }
        Outcome::Next(last)
    }

    #[allow(clippy::too_many_arguments)]
    async fn log(
        &self,
        req: &ChatRequest,
        provider: &str,
        model: &str,
        key_id: &str,
        tin: u64,
        tout: u64,
        cost: f64,
        ms: u64,
        outcome: &str,
    ) {
        let call = LlmCall {
            task_id: req.task_id.clone(),
            agent: req.agent.clone(),
            provider: provider.into(),
            model: model.into(),
            key_id: key_id.into(),
            tier: req.tier,
            tokens_in: tin,
            tokens_out: tout,
            cost_usd: cost,
            ms,
            outcome: outcome.into(),
            at: edots_core::now(),
        };
        if let Err(e) = self.store.log_call(&call).await {
            warn!("model call not logged: {e}");
        }
    }
}

fn short(v: &Value) -> String {
    let s = v
        .get("error")
        .map(|e| {
            e.get("message")
                .and_then(Value::as_str)
                .map_or_else(|| e.to_string(), String::from)
        })
        .unwrap_or_else(|| v.to_string());
    s.chars().take(160).collect()
}

/// The first choice's message and the token counts; an answer whose tool arguments are not JSON is refused.
fn parse_answer(v: &Value, tools: bool) -> Result<(Message, u64, u64), String> {
    let choice = v["choices"]
        .as_array()
        .and_then(|a| a.first())
        .ok_or_else(|| format!("no answer: {}", short(v)))?;
    let mut message: Message = serde_json::from_value(choice["message"].clone())
        .map_err(|e| format!("answer not readable: {e}"))?;
    // some providers put the text in reasoning only, or send null content with tool calls
    if message.content.as_deref().is_none_or(str::is_empty)
        && message.tool_calls.is_empty()
        && let Some(r) = choice["message"]["reasoning_content"].as_str()
        && !r.is_empty()
    {
        return Err("only reasoning, no answer".into());
    }
    if message.content.as_deref().is_none_or(str::is_empty) && message.tool_calls.is_empty() {
        return Err("empty answer".into());
    }
    if !tools && !message.tool_calls.is_empty() {
        message.tool_calls.clear();
    }
    for (i, call) in message.tool_calls.iter_mut().enumerate() {
        if call.id.is_empty() {
            call.id = format!("call_{i}");
        }
        let args = if call.function.arguments.trim().is_empty() {
            "{}"
        } else {
            &call.function.arguments
        };
        if serde_json::from_str::<Value>(args).is_err() {
            return Err(format!(
                "tool {} arguments are not JSON",
                call.function.name
            ));
        }
        call.function.arguments = args.to_string();
    }
    message.role = "assistant".into();
    let tin = v["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
    let tout = v["usage"]["completion_tokens"].as_u64().unwrap_or(0);
    Ok((message, tin, tout))
}

/// A tool call's extras as one provider takes them. Gemini refuses a function call in the history without a thought
/// signature (HTTP 400), and calls another provider made have none: those get Google's documented placeholder.
/// Other providers get no extras, since a strict one refuses a field it does not know.
pub fn signed(provider: &str, extra: Option<serde_json::Value>) -> Option<serde_json::Value> {
    if provider != "google" {
        return None;
    }
    let has = extra
        .as_ref()
        .and_then(|e| e.pointer("/google/thought_signature"))
        .is_some();
    if has {
        extra
    } else {
        Some(json!({"google": {"thought_signature": "skip_thought_signature_validator"}}))
    }
}

#[cfg(test)]
mod signed_tests {
    use super::*;

    #[test]
    fn gemini_gets_a_signature_others_none() {
        let own = Some(json!({"google": {"thought_signature": "abc"}}));
        assert_eq!(signed("google", own.clone()), own);
        assert_eq!(
            signed("google", None),
            Some(json!({"google": {"thought_signature": "skip_thought_signature_validator"}}))
        );
        assert_eq!(signed("groq", own), None);
    }
}
