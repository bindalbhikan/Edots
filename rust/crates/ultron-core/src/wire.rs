//! The wire under every portal client: one request at a time, each hop of a redirect on its own, cookies kept by
//! the [`Session`] (not by the HTTP library), so the same client code runs on three wires:
//!
//! * [`Live`]: the real network, through reqwest. **Off unless `ULTRON_RUST_LIVE=1`**: until the owner turns it
//!   on, Python stays production for every login, download, upload and post, because a Rust login can end a
//!   bot's portal session and an upload or a post cannot be undone or shadowed. With the switch off, a Live send
//!   fails with [`SwitchOff`] before anything leaves the machine.
//! * [`Replay`]: a recording of the same calls made by the Python client (rust/tools/golden_wire.py, which records
//!   at httpx's transport, so each redirect hop and the cookies sent are in it). Each request is checked against
//!   the recording (method, URL, headers, body) and answered with Python's recorded answer: a dry run of the Rust
//!   client that builds every request and sends none.
//! * any other [`Wire`] a test brings.
//!
//! [`Session`] copies httpx's ways that change what goes out: default headers, the cookie jar, redirects followed
//! (a 301/302/303 after a POST turns into a GET without its body; Authorization dropped when the host changes).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

/// The environment variable that lets Rust send anything to the network.
pub const LIVE_SWITCH: &str = "ULTRON_RUST_LIVE";

/// Whether the owner turned Rust's own network calls on (`ULTRON_RUST_LIVE=1`).
pub fn live_on() -> bool {
    std::env::var(LIVE_SWITCH).is_ok_and(|v| v.trim() == "1")
}

/// Whether a request to this URL may go out: the switch is on, or it goes to this machine (a test's own server).
pub fn may_send_to(url: &str) -> bool {
    live_on()
        || host_path(url).is_some_and(|(h, _)| matches!(h.split(':').next(), Some("127.0.0.1" | "localhost" | "[::1]")))
}

/// A send refused because the live switch is off.
#[derive(Debug, thiserror::Error)]
#[error("not sent: Rust network calls are off ({LIVE_SWITCH} is not 1); {0}")]
pub struct SwitchOff(pub String);

/// A request the replay has no recording of: the Rust client made a call Python did not.
#[derive(Debug, thiserror::Error)]
#[error("replay: Python made no {0}")]
pub struct ReplayMiss(pub String);

/// Whether a failed send may be tried again (Python's `http.resend_on`): never after the switch refused it or the
/// replay had no such call; a safe request after any network failure; a request that changes something only when
/// it never reached the server (no connection was made).
pub fn may_resend(err: &anyhow::Error, safe: bool) -> bool {
    if err.is::<SwitchOff>() || err.is::<ReplayMiss>() {
        return false;
    }
    match err.downcast_ref::<reqwest::Error>() {
        Some(e) => safe || e.is_connect(),
        None => false,
    }
}

/// Whether a failed send surely never reached the server (switch off, replay miss, no connection).
pub fn never_sent(err: &anyhow::Error) -> bool {
    err.is::<SwitchOff>()
        || err.is::<ReplayMiss>()
        || err
            .downcast_ref::<reqwest::Error>()
            .is_some_and(reqwest::Error::is_connect)
}

/// A request body.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Empty,
    /// application/x-www-form-urlencoded, in order
    Form(Vec<(String, String)>),
    /// JSON (sent compact, as httpx's `json=`)
    Json(Value),
    /// bytes as given, with their content type when the caller sets one
    Raw(Vec<u8>),
    /// multipart/form-data
    Multipart(Vec<Part>),
}

/// One part of a multipart body.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

/// One hop as it goes on the wire: the URL with its query, every header (names lower-case), the body.
#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
    pub timeout: Duration,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_str())
    }
}

/// One answer.
#[derive(Clone, Debug, Default)]
pub struct Resp {
    pub status: u16,
    /// the URL this answer came from (the last hop when redirects were followed)
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn header_all(&self, name: &str) -> Vec<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .filter(|(k, _)| k.to_ascii_lowercase() == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }
    /// The body as text (UTF-8, bad bytes replaced; httpx reads a page with no charset as UTF-8).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.body).with_context(|| {
            format!(
                "not JSON (HTTP {}): {}",
                self.status,
                self.text().chars().take(200).collect::<String>()
            )
        })
    }
    pub fn ok(&self) -> bool {
        self.status < 400
    }
    pub fn is_redirect(&self) -> bool {
        matches!(self.status, 301 | 302 | 303 | 307 | 308) && self.header("location").is_some()
    }
}

/// Where requests go.
pub trait Wire: Send + Sync {
    /// Sends one hop and gives its answer (no redirects followed here).
    fn exchange(&self, req: &Req) -> Result<Resp>;
    /// Waits between tries (a replay does not wait).
    fn sleep(&self, wait: Duration) {
        std::thread::sleep(wait);
    }
    /// Whether `sleep` really waits (a replay's clock moves only by the waits asked for).
    fn waits(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------------------------------------ live

/// The real network, refused while the live switch is off.
pub struct Live {
    client: reqwest::blocking::Client,
}

impl Live {
    pub fn new() -> Result<Self> {
        // httpx always sends its own name; reqwest sends none, and some APIs refuse a request without one (GitHub's
        // REST API answers 403). A request that sets its own User-Agent keeps it.
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("ultron-rust/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { client })
    }
}

impl Wire for Live {
    fn exchange(&self, req: &Req) -> Result<Resp> {
        if !live_on() {
            return Err(SwitchOff(format!("{} {}", req.method, crate::http::short(&req.url))).into());
        }
        let method = reqwest::Method::from_bytes(req.method.as_bytes())?;
        let mut b = self.client.request(method, &req.url).timeout(req.timeout);
        for (k, v) in &req.headers {
            b = b.header(k, v);
        }
        b = match &req.body {
            Body::Empty => b,
            Body::Form(pairs) => b.body(encode_form(pairs)),
            Body::Json(v) => b.body(serde_json::to_vec(v)?),
            Body::Raw(data) => b.body(data.clone()),
            Body::Multipart(parts) => {
                let mut form = reqwest::blocking::multipart::Form::new();
                for p in parts {
                    let mut part = reqwest::blocking::multipart::Part::bytes(p.data.clone());
                    if let Some(f) = &p.filename {
                        part = part.file_name(f.clone());
                    }
                    if let Some(t) = &p.content_type {
                        part = part.mime_str(t)?;
                    }
                    form = form.part(p.name.clone(), part);
                }
                b.multipart(form)
            }
        };
        let r = b.send()?;
        let status = r.status().as_u16();
        let url = r.url().to_string();
        let headers = r
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        let body = r.bytes()?.to_vec();
        Ok(Resp {
            status,
            url,
            headers,
            body,
        })
    }
}

/// The real network with Chrome's TLS and HTTP/2 fingerprint (Python's curl_cffi `impersonate="chrome"`), for the
/// sites behind a bot manager that turns plain clients away (the Myntra partner portal, some couriers). Chrome's own
/// default headers go first and the request's own headers replace them; bodies come back decompressed as curl_cffi
/// gives them. Refused while the live switch is off, like [`Live`].
#[cfg(not(windows))]
pub struct Chrome {
    client: wreq::Client,
    rt: tokio::runtime::Runtime,
}

#[cfg(not(windows))]
impl Chrome {
    pub fn new() -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let client = {
            let _in = rt.enter();
            wreq::Client::builder()
                .emulation(wreq_util::Emulation::Chrome147)
                .redirect(wreq::redirect::Policy::none())
                .build()?
        };
        Ok(Self { client, rt })
    }
}

#[cfg(not(windows))]
impl Wire for Chrome {
    fn exchange(&self, req: &Req) -> Result<Resp> {
        if !live_on() {
            return Err(SwitchOff(format!("{} {}", req.method, crate::http::short(&req.url))).into());
        }
        let method = wreq::Method::from_bytes(req.method.as_bytes())?;
        let mut b = self.client.request(method, &req.url).timeout(req.timeout);
        for (k, v) in &req.headers {
            b = b.header(k.as_str(), v.as_str());
        }
        b = match &req.body {
            Body::Empty => b,
            Body::Form(pairs) => b.body(encode_form(pairs)),
            Body::Json(v) => b.body(serde_json::to_vec(v)?),
            Body::Raw(data) => b.body(data.clone()),
            Body::Multipart(parts) => {
                let mut form = wreq::multipart::Form::new();
                for p in parts {
                    let mut part = wreq::multipart::Part::bytes(p.data.clone());
                    if let Some(f) = &p.filename {
                        part = part.file_name(f.clone());
                    }
                    if let Some(t) = &p.content_type {
                        part = part.mime_str(t)?;
                    }
                    form = form.part(p.name.clone(), part);
                }
                b.multipart(form)
            }
        };
        self.rt.block_on(async move {
            let r = b.send().await?;
            let status = r.status().as_u16();
            let url = r.uri().to_string();
            let headers = r
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().to_string(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let body = r.bytes().await?.to_vec();
            Ok(Resp {
                status,
                url,
                headers,
                body,
            })
        })
    }
}

/// The wire for a site that checks the client at the TLS level: [`Chrome`], or plain [`Live`] on Windows, where the
/// Chrome transport is not built (those sites then refuse the owner's PC runs as they would any plain client).
pub fn chrome() -> Result<Arc<dyn Wire>> {
    #[cfg(not(windows))]
    {
        Ok(Arc::new(Chrome::new()?))
    }
    #[cfg(windows)]
    {
        Ok(Arc::new(Live::new()?))
    }
}

// ------------------------------------------------------------------------------------------------ replay

/// A recorded exchange of the Python client.
#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    url: String,
    headers: BTreeMap<String, String>,
    body: Value,
    answer: Resp,
}

/// Python's recorded calls, answered in Python's words; every request checked against the one it recorded.
pub struct Replay {
    calls: Mutex<Vec<(Recorded, bool)>>,
    differences: Mutex<Vec<Value>>,
    sent: Mutex<usize>,
}

/// Headers httpx adds on its own that say nothing about the request: not compared.
const NOT_COMPARED: [&str; 4] = ["host", "content-length", "accept-encoding", "connection"];

impl Replay {
    /// From the golden's `calls`: [{method, url, headers, body, answer: {status, url, headers, body_b64}}].
    pub fn new(calls: &Value) -> Result<Self> {
        let mut list = vec![];
        for c in calls.as_array().context("calls")? {
            let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let a = &c["answer"];
            let answer = Resp {
                status: u16::try_from(a["status"].as_u64().unwrap_or(200)).unwrap_or(200),
                url: s(a, "url"),
                headers: a["headers"]
                    .as_array()
                    .map(|h| {
                        h.iter()
                            .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
                            .collect()
                    })
                    .unwrap_or_default(),
                body: crate::wire::unbase64(a["body_b64"].as_str().unwrap_or_default())?,
            };
            let headers = c["headers"]
                .as_object()
                .map(|h| {
                    h.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                        .collect()
                })
                .unwrap_or_default();
            list.push((
                Recorded {
                    method: s(c, "method"),
                    url: s(c, "url"),
                    headers,
                    body: c["body"].clone(),
                    answer,
                },
                false,
            ));
        }
        Ok(Self {
            calls: Mutex::new(list),
            differences: Mutex::new(vec![]),
            sent: Mutex::new(0),
        })
    }

    /// Every request that differed from Python's, and every recorded call the Rust client never made.
    pub fn differences(&self) -> Vec<Value> {
        let mut out = self.differences.lock().map(|d| d.clone()).unwrap_or_default();
        if let Ok(calls) = self.calls.lock() {
            for (c, used) in calls.iter() {
                if !used {
                    out.push(json!({"not made by Rust": format!("{} {}", c.method, c.url)}));
                }
            }
        }
        out
    }

    pub fn requests_made(&self) -> usize {
        self.sent.lock().map(|n| *n).unwrap_or(0)
    }
}

fn cookie_set(v: &str) -> Vec<String> {
    let mut parts: Vec<String> = v
        .split(';')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    parts.sort();
    parts
}

impl Wire for Replay {
    fn exchange(&self, req: &Req) -> Result<Resp> {
        if let Ok(mut n) = self.sent.lock() {
            *n += 1;
        }
        let body = body_json(req)?;
        let mut calls = self.calls.lock().map_err(|_| anyhow!("replay lock"))?;
        let same_call = |c: &Recorded| c.method == req.method && c.url == req.url;
        let at = calls
            .iter()
            .position(|(c, used)| !used && same_call(c) && c.body == body)
            .or_else(|| calls.iter().position(|(c, used)| !used && same_call(c)));
        let Some(at) = at else {
            let d = json!({"made by Rust only": format!("{} {}", req.method, req.url), "body": body});
            self.differences.lock().map_err(|_| anyhow!("replay lock"))?.push(d);
            return Err(ReplayMiss(format!("{} {}", req.method, req.url)).into());
        };
        calls[at].1 = true;
        let rec = calls[at].0.clone();
        drop(calls);
        let mut diffs = vec![];
        if rec.body != body {
            diffs.push(json!({"body": {"python": rec.body, "rust": body}}));
        }
        let mine: BTreeMap<String, String> = req
            .headers
            .iter()
            .filter(|(k, _)| !NOT_COMPARED.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let theirs: BTreeMap<String, String> = rec
            .headers
            .iter()
            .filter(|(k, v)| {
                !NOT_COMPARED.contains(&k.as_str()) && !(k.as_str() == "user-agent" && v.starts_with("python-httpx/"))
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for k in mine
            .keys()
            .chain(theirs.keys())
            .collect::<std::collections::BTreeSet<_>>()
        {
            if k == "user-agent" && !theirs.contains_key(k) {
                continue; // Python sent httpx's own name; Rust's own name is no difference
            }
            if k == "content-type" && matches!(req.body, Body::Multipart(_)) {
                // the boundary differs every time
                let strip = |v: Option<&String>| v.map(|v| v.split(';').next().unwrap_or_default().trim().to_string());
                if strip(mine.get(k)) != strip(theirs.get(k)) {
                    diffs.push(json!({"header": k, "python": theirs.get(k), "rust": mine.get(k)}));
                }
                continue;
            }
            let (a, b) = (theirs.get(k), mine.get(k));
            let same = if k == "cookie" {
                a.map(|v| cookie_set(v)) == b.map(|v| cookie_set(v))
            } else {
                a == b
            };
            if !same {
                diffs.push(json!({"header": k, "python": a, "rust": b}));
            }
        }
        if !diffs.is_empty() {
            self.differences
                .lock()
                .map_err(|_| anyhow!("replay lock"))?
                .push(json!({"call": format!("{} {}", req.method, req.url), "differences": diffs}));
        }
        let mut answer = rec.answer;
        if answer.url.is_empty() {
            answer.url = req.url.clone();
        }
        Ok(answer)
    }
    fn sleep(&self, _wait: Duration) {}
    fn waits(&self) -> bool {
        false
    }
}

/// A request body as the golden writes it: {"form": [[k, v]...]}, {"json": ...}, {"raw_b64": ...},
/// {"multipart": [{name, filename, content_type, b64}]} or null.
pub fn body_json(req: &Req) -> Result<Value> {
    Ok(match &req.body {
        Body::Empty => Value::Null,
        Body::Form(pairs) => json!({"form": pairs.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()}),
        Body::Json(v) => json!({"json": v}),
        Body::Raw(data) => {
            // a form typed as text by hand (data="a=b") is still a form when its content type says so
            if req
                .header("content-type")
                .is_some_and(|t| t.starts_with("application/x-www-form-urlencoded"))
            {
                let text = String::from_utf8_lossy(data);
                json!({"form": decode_form(&text).iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()})
            } else if req.header("content-type").is_some_and(|t| t.contains("json")) {
                match serde_json::from_slice::<Value>(data) {
                    Ok(v) => json!({"json": v}),
                    Err(_) => json!({"raw_b64": base64(data)}),
                }
            } else {
                json!({"raw_b64": base64(data)})
            }
        }
        Body::Multipart(parts) => json!({"multipart": parts.iter().map(|p| json!({
            "name": p.name, "filename": p.filename, "content_type": p.content_type, "b64": base64(&p.data)
        })).collect::<Vec<_>>()}),
    })
}

// ------------------------------------------------------------------------------------------------ session

/// One cookie in the jar.
#[derive(Clone, Debug)]
struct Cookie {
    domain: String,
    host_only: bool,
    path: String,
    name: String,
    value: String,
    /// when it runs out (Unix seconds), as the answer's Max-Age or Expires said; None for a session cookie
    expires: Option<i64>,
}

/// One cookie as Python's `http.cookiejar` shows it: `domain` with its leading dot unless only its own host may
/// have it, `expires` in Unix seconds (None for a session cookie).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JarCookie {
    pub domain: String,
    pub path: String,
    pub name: String,
    pub value: String,
    pub expires: Option<i64>,
}

/// httpx's client: default headers, a cookie jar, redirects followed; every hop goes through the wire.
pub struct Session {
    pub wire: Arc<dyn Wire>,
    headers: Mutex<Vec<(String, String)>>,
    jar: Mutex<Vec<Cookie>>,
    pub timeout: Duration,
    pub follow_redirects: bool,
}

impl Session {
    /// A session with httpx's own default headers (Accept */*; its User-Agent is left out).
    pub fn new(wire: Arc<dyn Wire>, timeout: Duration) -> Self {
        Self {
            wire,
            headers: Mutex::new(vec![("accept".into(), "*/*".into())]),
            jar: Mutex::new(vec![]),
            timeout,
            follow_redirects: true,
        }
    }

    /// Sets (or replaces) a default header, like `client.headers.update`.
    pub fn set_header(&self, name: &str, value: &str) {
        if let Ok(mut h) = self.headers.lock() {
            let name = name.to_ascii_lowercase();
            h.retain(|(k, _)| *k != name);
            h.push((name, value.to_string()));
        }
    }

    pub fn remove_header(&self, name: &str) {
        if let Ok(mut h) = self.headers.lock() {
            let name = name.to_ascii_lowercase();
            h.retain(|(k, _)| *k != name);
        }
    }

    /// Waits (a retry's pause) through the wire: a replay does not wait.
    pub fn sleep(&self, wait: Duration) {
        self.wire.sleep(wait);
    }

    /// Whether waits really wait (false for a replay).
    pub fn waits(&self) -> bool {
        self.wire.waits()
    }

    pub fn clear_cookies(&self) {
        if let Ok(mut j) = self.jar.lock() {
            j.clear();
        }
    }

    /// Puts a cookie in the jar by hand (a saved session), for this domain and every sub-domain.
    pub fn set_cookie(&self, name: &str, value: &str, domain: &str) {
        if let Ok(mut j) = self.jar.lock() {
            let domain = domain.trim_start_matches('.').to_ascii_lowercase();
            j.retain(|c| !(c.name == name && c.domain == domain));
            j.push(Cookie {
                domain,
                host_only: false,
                path: "/".into(),
                name: name.into(),
                value: value.into(),
                expires: None,
            });
        }
    }

    /// Every cookie in the jar, in the order they were first set (a renewed cookie keeps its place).
    pub fn jar(&self) -> Vec<JarCookie> {
        self.jar
            .lock()
            .map(|j| {
                j.iter()
                    .map(|c| JarCookie {
                        domain: if c.host_only {
                            c.domain.clone()
                        } else {
                            format!(".{}", c.domain)
                        },
                        path: c.path.clone(),
                        name: c.name.clone(),
                        value: c.value.clone(),
                        expires: c.expires,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Every cookie's (name, value), in the order they were set.
    pub fn cookies(&self) -> Vec<(String, String)> {
        self.jar
            .lock()
            .map(|j| j.iter().map(|c| (c.name.clone(), c.value.clone())).collect())
            .unwrap_or_default()
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        self.jar
            .lock()
            .ok()?
            .iter()
            .rev()
            .find(|c| c.name == name)
            .map(|c| c.value.clone())
    }

    pub fn request(&self, method: &str, url: &str) -> Call<'_> {
        Call {
            session: self,
            method: method.to_ascii_uppercase(),
            url: url.to_string(),
            query: vec![],
            headers: vec![],
            body: Body::Empty,
            follow: None,
            timeout: None,
        }
    }
    pub fn get(&self, url: &str) -> Call<'_> {
        self.request("GET", url)
    }
    pub fn post(&self, url: &str) -> Call<'_> {
        self.request("POST", url)
    }

    fn store_cookies(&self, url: &str, resp: &Resp) {
        let Some((host, _)) = host_path(url) else { return };
        let Ok(mut jar) = self.jar.lock() else { return };
        for line in resp.header_all("set-cookie") {
            let mut parts = line.split(';');
            let Some((name, value)) = parts.next().and_then(|nv| nv.split_once('=')) else {
                continue;
            };
            let (name, value) = (name.trim().to_string(), value.trim().trim_matches('"').to_string());
            let mut domain = host.clone();
            let mut host_only = true;
            let mut path = "/".to_string();
            let mut gone = false;
            let mut expires = None;
            for attr in parts {
                let (k, v) = attr
                    .split_once('=')
                    .map_or((attr.trim(), ""), |(k, v)| (k.trim(), v.trim()));
                match k.to_ascii_lowercase().as_str() {
                    "domain" if !v.is_empty() => {
                        domain = v.trim_start_matches('.').to_ascii_lowercase();
                        host_only = false;
                    }
                    "path" if v.starts_with('/') => path = v.to_string(),
                    "max-age" => {
                        if let Ok(n) = v.parse::<i64>() {
                            gone |= n <= 0;
                            expires = Some(chrono::Utc::now().timestamp() + n);
                        }
                    }
                    "expires" => {
                        gone |= expired(v);
                        // Max-Age wins over Expires, as in http.cookiejar
                        if expires.is_none() {
                            expires = expiry(v);
                        }
                    }
                    _ => {}
                }
            }
            let at = jar
                .iter()
                .position(|c| c.name == name && c.domain == domain && c.path == path);
            let cookie = Cookie {
                domain,
                host_only,
                path,
                name,
                value,
                expires,
            };
            // a renewed cookie keeps its place in the jar, as in http.cookiejar
            match (at, gone) {
                (Some(i), true) => {
                    jar.remove(i);
                }
                (Some(i), false) => jar[i] = cookie,
                (None, false) => jar.push(cookie),
                (None, true) => {}
            }
        }
    }

    fn cookie_header(&self, url: &str) -> Option<String> {
        let (host, path) = host_path(url)?;
        let jar = self.jar.lock().ok()?;
        let secure = url.starts_with("https://");
        let _ = secure;
        let mut found: Vec<&Cookie> = jar
            .iter()
            .filter(|c| {
                let domain_ok = if c.host_only {
                    host == c.domain
                } else {
                    host == c.domain || host.ends_with(&format!(".{}", c.domain))
                };
                domain_ok && path.starts_with(&c.path)
            })
            .collect();
        // http.cookiejar: longer paths first
        found.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        (!found.is_empty()).then(|| {
            found
                .iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}

fn expired(v: &str) -> bool {
    expiry(v).is_some_and(|t| t < chrono::Utc::now().timestamp())
}

/// An Expires date as Unix seconds.
fn expiry(v: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc2822(&v.replace('-', " "))
        .ok()
        .map(|t| t.timestamp())
}

/// (host, path) of a URL.
pub fn host_path(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://")?.1;
    let (host, path) = rest
        .split_once('/')
        .map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
    let host = host.split('@').next_back()?.split(':').next()?.to_ascii_lowercase();
    let path = path.split(['?', '#']).next().unwrap_or("/").to_string();
    Some((host, path))
}

/// `base` joined with a link, as urllib's urljoin for the links portals give (absolute, rooted or relative).
pub fn join(base: &str, link: &str) -> String {
    if link.contains("://") {
        return link.to_string();
    }
    let scheme_host = base.find("://").map_or(base, |i| {
        let after = &base[i + 3..];
        &base[..i + 3 + after.find('/').unwrap_or(after.len())]
    });
    if let Some(rest) = link.strip_prefix("//") {
        let scheme = base.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    if link.starts_with('/') {
        return format!("{scheme_host}{link}");
    }
    let path = base[scheme_host.len()..].split(['?', '#']).next().unwrap_or("");
    let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
    format!("{scheme_host}{dir}{link}")
}

/// A request being built (httpx's keyword arguments).
pub struct Call<'a> {
    session: &'a Session,
    method: String,
    url: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Body,
    follow: Option<bool>,
    timeout: Option<Duration>,
}

impl Call<'_> {
    /// `params=`: added to the URL's own query, in order.
    pub fn query(mut self, pairs: &[(&str, &str)]) -> Self {
        self.query
            .extend(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        self
    }
    pub fn query_owned(mut self, pairs: Vec<(String, String)>) -> Self {
        self.query.extend(pairs);
        self
    }
    /// `headers=` for this call: over the session's own.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        let name = name.to_ascii_lowercase();
        self.headers.retain(|(k, _)| *k != name);
        self.headers.push((name, value.to_string()));
        self
    }
    pub fn headers(mut self, pairs: &[(&str, &str)]) -> Self {
        for (k, v) in pairs {
            self = self.header(k, v);
        }
        self
    }
    /// `data={...}`: a form.
    pub fn form(mut self, pairs: &[(&str, &str)]) -> Self {
        self.body = Body::Form(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        self
    }
    pub fn form_owned(mut self, pairs: Vec<(String, String)>) -> Self {
        self.body = Body::Form(pairs);
        self
    }
    /// `json=...`
    pub fn json(mut self, value: Value) -> Self {
        self.body = Body::Json(value);
        self
    }
    /// `content=` / `data="text"`: bytes as given.
    pub fn raw(mut self, data: impl Into<Vec<u8>>) -> Self {
        self.body = Body::Raw(data.into());
        self
    }
    /// `files=` (with `data=` fields as parts without a file name)
    pub fn multipart(mut self, parts: Vec<Part>) -> Self {
        self.body = Body::Multipart(parts);
        self
    }
    pub fn follow_redirects(mut self, follow: bool) -> Self {
        self.follow = Some(follow);
        self
    }
    pub fn timeout(mut self, t: Duration) -> Self {
        self.timeout = Some(t);
        self
    }

    /// Sends it, hop by hop, as httpx does.
    pub fn send(self) -> Result<Resp> {
        let s = self.session;
        let mut url = self.url.clone();
        if !self.query.is_empty() {
            let q = encode_form(&self.query);
            url = if url.contains('?') {
                format!("{url}&{q}")
            } else {
                format!("{url}?{q}")
            };
        }
        let mut method = self.method.clone();
        let mut body = self.body.clone();
        let mut call_headers = self.headers.clone();
        let follow = self.follow.unwrap_or(s.follow_redirects);
        let timeout = self.timeout.unwrap_or(s.timeout);
        for _ in 0..20 {
            let mut headers: Vec<(String, String)> = s.headers.lock().map(|h| h.clone()).unwrap_or_default();
            for (k, v) in &call_headers {
                headers.retain(|(h, _)| h != k);
                headers.push((k.clone(), v.clone()));
            }
            match &body {
                Body::Form(_) => set(&mut headers, "content-type", "application/x-www-form-urlencoded"),
                Body::Json(_) => set(&mut headers, "content-type", "application/json"),
                Body::Multipart(_) => set(&mut headers, "content-type", "multipart/form-data"),
                Body::Empty | Body::Raw(_) => {}
            }
            headers.retain(|(k, _)| k != "cookie");
            if let Some(c) = s.cookie_header(&url) {
                headers.push(("cookie".into(), c));
            }
            let req = Req {
                method: method.clone(),
                url: url.clone(),
                headers,
                body: body.clone(),
                timeout,
            };
            let sent_type = req.header("content-type").map(String::from);
            let resp = s.wire.exchange(&req)?;
            s.store_cookies(&url, &resp);
            if !(follow && resp.is_redirect()) {
                return Ok(resp);
            }
            let next = join(&url, resp.header("location").unwrap_or_default());
            if host_path(&next).map(|h| h.0) != host_path(&url).map(|h| h.0) {
                call_headers.retain(|(k, _)| k != "authorization");
            }
            if resp.status == 303 || (matches!(resp.status, 301 | 302) && method == "POST") {
                if method != "HEAD" {
                    method = "GET".into();
                }
                body = Body::Empty;
                // httpx drops the body and its length but keeps the Content-Type it was sent with
                call_headers.retain(|(k, _)| k != "content-type");
                if let Some(t) = sent_type {
                    call_headers.push(("content-type".into(), t));
                }
            }
            url = next;
        }
        bail!("too many redirects from {}", crate::http::short(&self.url))
    }
}

fn set(headers: &mut Vec<(String, String)>, name: &str, value: &str) {
    if !headers.iter().any(|(k, _)| k == name) {
        headers.push((name.to_string(), value.to_string()));
    }
}

// ------------------------------------------------------------------------------------------------ encodings

const FORM_SAFE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// A form or query as httpx encodes it (spaces as +).
pub fn encode_form(pairs: &[(String, String)]) -> String {
    let enc = |s: &str| {
        percent_encoding::utf8_percent_encode(s, FORM_SAFE)
            .to_string()
            .replace("%20", "+")
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A form read back.
pub fn decode_form(text: &str) -> Vec<(String, String)> {
    let dec = |s: &str| {
        percent_encoding::percent_decode_str(&s.replace('+', " "))
            .decode_utf8_lossy()
            .into_owned()
    };
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.split_once('=')
                .map_or((dec(p), String::new()), |(k, v)| (dec(k), dec(v)))
        })
        .collect()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64.
pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(B64[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard base64 read back.
pub fn unbase64(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => bail!("not base64: {:?}", ch as char),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).unwrap_or(0));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0, 255, 7, 9, 200]] {
            assert_eq!(unbase64(&base64(data)).expect("b64"), data);
        }
        assert_eq!(base64(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn forms_and_joins() {
        let pairs = vec![("a b".to_string(), "x&y=z".to_string()), ("k".into(), "é".into())];
        assert_eq!(encode_form(&pairs), "a+b=x%26y%3Dz&k=%C3%A9");
        assert_eq!(decode_form(&encode_form(&pairs)), pairs);
        assert_eq!(join("https://a.com/x/y?q=1", "z"), "https://a.com/x/z");
        assert_eq!(join("https://a.com/x/y", "/r"), "https://a.com/r");
        assert_eq!(join("https://a.com/x/y", "https://b.com/"), "https://b.com/");
    }

    #[test]
    fn live_is_off_by_default() {
        if live_on() {
            return;
        }
        let s = Session::new(Arc::new(Live::new().expect("live")), Duration::from_secs(5));
        let err = s.get("https://example.com/").send().expect_err("switch off");
        assert!(err.downcast_ref::<SwitchOff>().is_some(), "{err:#}");
    }
}
