//! The couriers' tracking calls (Python `workings/awb_tracker`: `http_client.py`, `base.py`, `registry.py` and
//! `couriers/*.py`): Blue Dart, Delhivery, Ekart, Shadowfax, Valmo and XpressBees, each answer turned into a
//! [`Track`] and finished by [`Track::finalize`] (awb.rs).
//!
//! Runs on a [`wire::Session`] per courier: live only with `EDOTS_RUST_LIVE=1`; dry run on a replay
//! (tests/couriers_parity.rs). Python sends through curl_cffi with Chrome's TLS fingerprint; live use from Rust
//! needs a Chrome-like TLS too where a courier's site checks it. Python keeps a session per worker thread; Rust
//! asks one AWB after another on one session per courier.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use ops_core::wire::{self, ReplayMiss, Resp, Session, SwitchOff, Wire};
use regex::Regex;
use serde_json::{Value, json};
use sha2::Digest;

use crate::awb::{Event, FORWARD, RETURN, Track, UNKNOWN, classify};

pub const NOT_FOUND: &str = "NOT_FOUND";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                  Chrome/151.0.0.0 Safari/537.36";
/// Extra tries after a 429 on the last usual try (20 s, 40 s, 60 s apart).
const BUSY_EXTRA: u32 = 3;
const RETRY_STATUSES: [u16; 11] = [408, 425, 429, 500, 502, 503, 504, 520, 521, 522, 524];
const MAX_INTERVAL: f64 = 5.0;

// ------------------------------------------------------------------ errors

/// A courier call that failed; the name is Python's exception class, as `fetch` writes it into the error.
#[derive(Debug, thiserror::Error)]
pub enum CourierError {
    #[error("{0}")]
    Runtime(String),
    #[error("{0}")]
    Http(String),
    #[error("{0}")]
    Json(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

impl CourierError {
    fn name(&self) -> &'static str {
        match self {
            Self::Runtime(_) => "RuntimeError",
            Self::Http(_) => "HttpError",
            Self::Json(_) => "JSONDecodeError",
            Self::Wire(_) => "RequestsError",
        }
    }

    /// A send that surely never went out (the live switch is off, or a dry run missed): never caught.
    pub fn never_sent(&self) -> bool {
        matches!(self, Self::Wire(e) if e.is::<SwitchOff>() || e.is::<ReplayMiss>())
    }
}

type Result<T> = std::result::Result<T, CourierError>;

fn json_of(r: &Resp) -> Result<Value> {
    r.json()
        .map_err(|_| CourierError::Json("Expecting value: line 1 column 1 (char 0)".into()))
}

fn s(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(t)) => t.clone(),
        Some(other) => crate::shadow_kit::as_text(other),
    }
}

/// `x.get(k) or ""`: the value as text, "" when missing or falsy.
fn text(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(x) if truthy(x) => s(Some(x)),
        _ => String::new(),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The first truthy value of `keys` (Python's `a.get(x) or a.get(y)`), or Null.
fn first<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .filter_map(|k| v.get(*k))
        .find(|x| truthy(x))
        .unwrap_or(&Value::Null)
}

// ------------------------------------------------------------------ time

const IST_SECS: i32 = 5 * 3600 + 1800;

fn epoch_iso(ts: f64) -> String {
    let ts = if ts > 1e11 { ts / 1000.0 } else { ts };
    if ts <= 0.0 {
        return String::new();
    }
    let tz = FixedOffset::east_opt(IST_SECS).unwrap_or(FixedOffset::east_opt(0).expect("utc"));
    DateTime::from_timestamp(ts.floor() as i64, 0)
        .map(|d| {
            d.with_timezone(&tz)
                .naive_local()
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

const WITH_TIME: [&str; 11] = [
    "%Y-%m-%dT%H:%M:%S%.f",
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%d %H:%M",
    "%b %d, %Y %H:%M",
    "%d %b %Y %H:%M",
    "%d-%m-%Y %H:%M",
    "%d/%m/%Y %H:%M",
    // the ones below have no time of day (handled as dates)
    "",
    "",
    "",
];
const DATES: [&str; 8] = [
    "%Y-%m-%d",
    "%b %d, %Y",
    "%d %b %Y",
    "%d-%m-%Y",
    "%d/%m/%Y",
    "%d %B %Y",
    "%d %B %Y, %A",
    "",
];

static TWO_DATES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d.*,.*\d").expect("regex"));

/// models.py `to_iso`: epoch seconds or milliseconds (IST), ISO-8601 and the couriers' human formats as
/// `YYYY-MM-DDTHH:MM:SS`; "" for nothing; the text itself when nothing parses.
pub fn to_iso(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(0.0);
            if x == 0.0 { String::new() } else { epoch_iso(x) }
        }
        Value::String(t) => iso_text(t),
        Value::Bool(b) => {
            if *b {
                epoch_iso(1.0)
            } else {
                String::new()
            }
        }
        other => iso_text(&crate::shadow_kit::as_text(other)),
    }
}

fn iso_text(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return match text.parse::<f64>() {
            Ok(x) if x != 0.0 => epoch_iso(x),
            _ => String::new(),
        };
    }
    // the whole text first: "Dec 19, 2026" (XpressBees' EDD) is one date
    for f in WITH_TIME.iter().filter(|f| !f.is_empty()) {
        if let Ok(d) = NaiveDateTime::parse_from_str(text, f) {
            return d.format("%Y-%m-%dT%H:%M:%S").to_string();
        }
    }
    for f in DATES.iter().filter(|f| !f.is_empty()) {
        if let Ok(d) = NaiveDate::parse_from_str(text, f) {
            return format!("{}T00:00:00", d.format("%Y-%m-%d"));
        }
    }
    // XpressBees now and then puts two dates in one scan ("18-04-2026, 22-04-2026"): the first that parses; a part
    // that is only digits (a year) is no date here
    if text.contains(',') && TWO_DATES.is_match(text) {
        for part in text.split(',').map(str::trim) {
            let parsed = if part.is_empty() || part.chars().all(|c| c.is_ascii_digit()) {
                String::new()
            } else {
                iso_text(part)
            };
            if !parsed.is_empty() && parsed != part {
                return parsed;
            }
        }
    }
    // ISO with an offset or Z: the wall time as written
    let iso = text.replace('Z', "+00:00");
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M%:z",
    ] {
        if let Ok(d) = DateTime::parse_from_str(&iso, f) {
            return d.naive_local().format("%Y-%m-%dT%H:%M:%S").to_string();
        }
    }
    for f in ["%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(&iso, f) {
            return d.format("%Y-%m-%dT%H:%M:%S").to_string();
        }
    }
    text.to_string()
}

// ------------------------------------------------------------------ the HTTP client

/// The run's clock: real time live; in a dry run only the waits asked for move it (as Python's patched clock).
pub struct Clock {
    t0: f64,
    start: Instant,
    slept: Cell<f64>,
    real: bool,
}

impl Clock {
    pub fn new(t0: f64, real: bool) -> Self {
        Self {
            t0,
            start: Instant::now(),
            slept: Cell::new(0.0),
            real,
        }
    }

    /// Seconds since the clock started (Python time.monotonic()).
    pub fn mono(&self) -> f64 {
        if self.real {
            self.start.elapsed().as_secs_f64()
        } else {
            self.slept.get()
        }
    }

    /// Unix seconds now (Python time.time()).
    pub fn time(&self) -> f64 {
        self.t0 + self.mono()
    }

    pub fn slept(&self) -> f64 {
        self.slept.get()
    }

    fn sleep(&self, session: &Session, secs: f64) {
        self.slept.set(self.slept.get() + secs);
        session.sleep(Duration::from_secs_f64(secs.max(0.0)));
    }
}

/// http_client.py `RateLimiter`: a least spacing between calls, widened after a 429 and eased back after.
struct Limiter {
    base: f64,
    min: f64,
    next_at: f64,
}

/// One courier's calls: retries on a failed send or a busy answer, with spacing (http_client.py `HttpClient`).
pub struct HttpClient {
    wire: Arc<dyn Wire>,
    clock: Rc<Clock>,
    timeout: Duration,
    retries: u32,
    backoff: f64,
    limiter: RefCell<Limiter>,
    session: RefCell<Session>,
}

/// A request's parts (curl_cffi's keyword arguments).
#[derive(Default)]
pub struct Ask {
    pub params: Vec<(String, String)>,
    pub json: Option<Value>,
    pub headers: Vec<(String, String)>,
}

impl HttpClient {
    pub fn new(wire: &Arc<dyn Wire>, clock: &Rc<Clock>, min_interval: f64) -> Self {
        let timeout = Duration::from_secs(30);
        Self {
            wire: wire.clone(),
            clock: clock.clone(),
            timeout,
            retries: 3,
            backoff: 1.5,
            limiter: RefCell::new(Limiter {
                base: min_interval,
                min: min_interval,
                next_at: 0.0,
            }),
            session: RefCell::new(Session::new(wire.clone(), timeout)),
        }
    }

    /// A fresh cookie jar for the next call.
    pub fn reset_session(&self) {
        *self.session.borrow_mut() = Session::new(self.wire.clone(), self.timeout);
    }

    fn wait(&self) {
        let (min, next_at) = {
            let l = self.limiter.borrow();
            (l.min, l.next_at)
        };
        if min <= 0.0 {
            return;
        }
        let mut now = self.clock.mono();
        let sleep_for = next_at - now;
        if sleep_for > 0.0 {
            self.clock.sleep(&self.session.borrow(), sleep_for);
            now = self.clock.mono();
        }
        self.limiter.borrow_mut().next_at = now + min;
    }

    fn slow_down(&self) {
        let mut l = self.limiter.borrow_mut();
        l.min = MAX_INTERVAL.min((l.min * 2.0).max(0.5));
    }

    fn speed_up(&self) {
        let mut l = self.limiter.borrow_mut();
        if l.min <= l.base {
            return;
        }
        l.min = l.base.max(l.min * 0.9);
    }

    fn jitter(&self) -> f64 {
        if self.clock.real {
            f64::from(Instant::now().elapsed().subsec_nanos() % 400) / 1000.0
        } else {
            0.0
        }
    }

    pub fn request(&self, method: &str, url: &str, ask: &Ask) -> Result<Resp> {
        let mut last = String::new();
        // a busy answer (429) gets up to BUSY_EXTRA more tries after the usual ones, each after a longer wait: the
        // courier's limit can be shared with another run using the same token (Shadowfax), which a few seconds
        // of backoff do not outlast
        let mut busy_extra = 0u32;
        let mut attempt = 0u32;
        while attempt <= self.retries {
            self.wait();
            let mut delay = self.backoff.powi(attempt as i32) + self.jitter();
            let sent = {
                let sess = self.session.borrow();
                let mut c = if method == "POST" {
                    sess.post(url)
                } else {
                    sess.get(url)
                };
                let q: Vec<(&str, &str)> = ask.params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                let h: Vec<(&str, &str)> = ask.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                c = c.query(&q).headers(&h);
                if let Some(j) = &ask.json {
                    c = c.json(j.clone());
                }
                c.send()
            };
            match sent {
                Err(e) => {
                    if e.is::<SwitchOff>() || e.is::<ReplayMiss>() {
                        return Err(CourierError::Wire(e));
                    }
                    last = format!("{e:#}");
                    self.reset_session();
                }
                Ok(r) => {
                    if !RETRY_STATUSES.contains(&r.status) {
                        self.speed_up();
                        return Ok(r);
                    }
                    last = format!("HTTP {} from {url}", r.status);
                    if attempt == self.retries {
                        if r.status == 429 && busy_extra < BUSY_EXTRA {
                            busy_extra += 1;
                            self.slow_down();
                            self.clock.sleep(&self.session.borrow(), 20.0 * f64::from(busy_extra));
                            continue;
                        }
                        return Ok(r); // the caller reads it
                    }
                    if r.status == 429 {
                        let after = r
                            .header("retry-after")
                            .and_then(|v| v.trim().parse::<f64>().ok())
                            .map_or(0.0, |x| x.clamp(0.0, 60.0));
                        delay = (delay * 3.0).max(after).max(2.0);
                        self.slow_down();
                    }
                }
            }
            if attempt < self.retries {
                self.clock.sleep(&self.session.borrow(), delay);
            }
            attempt += 1;
        }
        Err(CourierError::Http(format!(
            "{method} {url} failed after {} attempts: {last}",
            self.retries + 1
        )))
    }

    pub fn get(&self, url: &str, ask: &Ask) -> Result<Resp> {
        self.request("GET", url, ask)
    }

    pub fn post(&self, url: &str, ask: &Ask) -> Result<Resp> {
        self.request("POST", url, ask)
    }
}

fn base_headers(referer: &str, origin: &str) -> Vec<(String, String)> {
    let mut h = vec![
        ("accept".to_string(), "application/json, text/plain, */*".to_string()),
        ("accept-language".to_string(), "en-US,en;q=0.9".to_string()),
        ("user-agent".to_string(), UA.to_string()),
    ];
    if !referer.is_empty() {
        h.push(("referer".into(), referer.into()));
    }
    if !origin.is_empty() {
        h.push(("origin".into(), origin.into()));
    }
    h
}

fn with(mut h: Vec<(String, String)>, key: &str, value: &str) -> Vec<(String, String)> {
    h.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
    h.push((key.to_lowercase(), value.to_string()));
    h
}

fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

fn new_result(awb: &str, partner: &str) -> Track {
    Track {
        awb: awb.into(),
        partner: partner.into(),
        status: UNKNOWN.into(),
        ..Track::default()
    }
}

fn event(timestamp: String, status: String, location: String, remark: String) -> Event {
    Event {
        timestamp,
        status,
        location,
        remark,
    }
}

/// A track as models.py `TrackResult.to_dict()` writes it (without `fetched_at` and `raw`).
pub fn track_json(t: &Track) -> Value {
    json!({"awb": t.awb, "partner": t.partner, "ok": t.ok, "status": t.status, "status_raw": t.status_raw,
           "status_detail": t.status_detail, "current_location": t.current_location, "last_update": t.last_update,
           "expected_delivery": t.expected_delivery, "delivered_on": t.delivered_on, "origin": t.origin,
           "destination": t.destination, "reference_no": t.reference_no, "flow": t.flow,
           "cancelled_by": t.cancelled_by, "cancel_reason": t.cancel_reason, "error": t.error,
           "events": t.events.iter().map(|e| json!({"timestamp": e.timestamp, "status": e.status,
                                                     "location": e.location, "remark": e.remark}))
                                    .collect::<Vec<_>>()})
}

fn finished(mut t: Track) -> Track {
    t.finalize();
    t
}

// ------------------------------------------------------------------ the couriers

/// The courier adapters (couriers/*.py).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    BlueDart,
    Delhivery,
    Ekart,
    Shadowfax,
    Valmo,
    XpressBees,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::BlueDart,
        Kind::Delhivery,
        Kind::Ekart,
        Kind::Shadowfax,
        Kind::Valmo,
        Kind::XpressBees,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::BlueDart => "BLUEDART",
            Kind::Delhivery => "DELHIVERY",
            Kind::Ekart => "EKART",
            Kind::Shadowfax => "SHADOWFAX",
            Kind::Valmo => "VALMO",
            Kind::XpressBees => "XPRESSBEES",
        }
    }

    fn aliases(self) -> &'static [&'static str] {
        match self {
            Kind::BlueDart => &["BLUE DART", "BD", "BLUEDART EXPRESS"],
            Kind::Delhivery => &["DELIVERY", "DELHIVARY", "DLV"],
            Kind::Ekart => &["EKART LOGISTICS", "FLIPKART", "EKL"],
            Kind::Shadowfax => &["SFX", "SHADOW FAX"],
            Kind::Valmo => &["VOLMO", "VALMO LOGISTICS", "MEESHO"],
            Kind::XpressBees => &["XPRESS BEES", "XB", "XPRESSBEE"],
        }
    }

    /// Seconds to leave between two calls to this courier.
    fn min_interval(self) -> f64 {
        match self {
            Kind::BlueDart | Kind::Shadowfax => 0.5,
            Kind::Delhivery | Kind::Valmo => 0.2,
            Kind::Ekart | Kind::XpressBees => 0.3,
        }
    }
}

pub struct Courier {
    pub kind: Kind,
    client: HttpClient,
    primed: Cell<bool>,
    /// Ekart's CSRF token (bound to the session's cookie), Shadowfax's static token
    token: RefCell<String>,
}

const BD_RESULT: &str = "https://www.bluedart.com/web/guest/trackdartresult";
const BD_SITE: &str = "https://www.bluedart.com";
const DLV_API: &str = "https://dlv-api.delhivery.com/v3/unified-tracking-new";
const DLV_SITE: &str = "https://www.delhivery.com";
const EK_PAGE: &str = "https://ekartlogistics.com/ekartlogistics-web";
const EK_API: &str = "https://ekartlogistics.com/ekartlogistics-web-routes-api/ekartlogistics-web-proxy/trackings/v2";
const EK_SITE: &str = "https://ekartlogistics.com";
const EK_STALE: [u16; 4] = [205, 401, 403, 419];
const EK_BATCH: usize = 25;
const BD_BATCH: usize = 20;
const SFX_TRACKER: &str = "https://tracker.shadowfax.in";
const SFX_API: &str = "https://saruman.shadowfax.in";
const SFX_FALLBACK: &str = "cePcVR7z7FIETB4PxguHC2YJGk6NncHnByrJttgRIUqNxfWezuzAUvtALyqcHJEC";
const VALMO_API: &str = "https://www.valmo.in/api/valmo-web/track-order";
const VALMO_SITE: &str = "https://www.valmo.in";
const XB_CHALLENGE: &str = "https://altcha-api.xbees.in/v1/challenge";
const XB_POST: &str = "https://www.xpressbees.com/api/tracking";
const XB_SITE: &str = "https://www.xpressbees.com";

static CSRF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<meta\s+name="csrf-token"\s+content="([^"]+)""#).expect("regex"));
static MAIN_JS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:src|href)="(main\.[0-9a-f]+\.js)""#).expect("regex"));
static SFX_TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"sfxTrackStaticToken:"([^"]+)""#).expect("regex"));
static DLV_RETURN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)reverse|return|\brvp\b|\brto\b").expect("regex"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("regex"));

fn clean(t: &str) -> String {
    SPACES.replace_all(t, " ").trim().to_string()
}

/// The ALTCHA proof of work XpressBees asks for: the number whose hash with the salt is the challenge, as the
/// base64 payload its form posts. `took`: milliseconds spent.
pub fn solve_altcha(challenge: &Value, clock: &Clock) -> Result<String> {
    let salt = s(challenge.get("salt"));
    let target = s(challenge.get("challenge"));
    let algorithm = challenge
        .get("algorithm")
        .and_then(Value::as_str)
        .unwrap_or("SHA-256")
        .to_string();
    let max_number = challenge.get("maxnumber").and_then(Value::as_i64).unwrap_or(100_000);
    let started = clock.time();
    let hash = |data: &[u8]| -> String {
        let bytes: Vec<u8> = match algorithm.as_str() {
            "SHA-384" => sha2::Sha384::digest(data).to_vec(),
            "SHA-512" => sha2::Sha512::digest(data).to_vec(),
            _ => sha2::Sha256::digest(data).to_vec(),
        };
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    };
    for number in 0..=max_number {
        if hash(format!("{salt}{number}").as_bytes()) == target {
            let took = ((clock.time() - started) * 1000.0) as i64;
            let payload = json!({"algorithm": algorithm, "challenge": target, "number": number, "salt": salt,
                                 "signature": challenge.get("signature").cloned().unwrap_or(Value::Null),
                                 "took": took});
            return Ok(wire::base64(payload.to_string().as_bytes()));
        }
    }
    Err(CourierError::Runtime(
        "ALTCHA challenge unsolved within maxnumber".into(),
    ))
}

impl Courier {
    pub fn new(kind: Kind, wire: &Arc<dyn Wire>, clock: &Rc<Clock>, config: &Value) -> Self {
        Self {
            kind,
            client: HttpClient::new(wire, clock, kind.min_interval()),
            primed: Cell::new(false),
            token: RefCell::new(if kind == Kind::Shadowfax {
                text(config, "token")
            } else {
                String::new()
            }),
        }
    }

    fn ensure_primed(&self) -> Result<()> {
        if !self.primed.get() {
            if self.kind == Kind::Shadowfax {
                self.sfx_prime()?;
            }
            self.primed.set(true);
        }
        Ok(())
    }

    /// One AWB's track (base.py `fetch`): any failure becomes the track's error, as Python's exception words it.
    pub fn fetch(&self, awb: &str) -> anyhow::Result<Track> {
        let awb = awb.trim();
        let got = self.ensure_primed().and_then(|()| self.fetch_one(awb));
        match got {
            Ok(t) => Ok(finished(t)),
            Err(e) if e.never_sent() => Err(e.into()),
            Err(e) => {
                let mut t = new_result(awb, self.kind.name());
                if e.to_string().to_lowercase().contains("not found") {
                    t.status = NOT_FOUND.into();
                }
                t.error = format!("{}: {e}", e.name());
                Ok(finished(t))
            }
        }
    }

    /// Several AWBs: Blue Dart and Ekart in batches, the others one by one.
    pub fn fetch_many(&self, awbs: &[&str]) -> anyhow::Result<Vec<Track>> {
        let awbs: Vec<String> = awbs.iter().map(|a| a.trim().to_string()).collect();
        match self.kind {
            Kind::BlueDart => {
                let mut out = vec![];
                for chunk in awbs.chunks(BD_BATCH) {
                    let page = self.ensure_primed().and_then(|()| self.bd_page(chunk));
                    match page {
                        Ok(html) => out.extend(chunk.iter().map(|a| finished(bd_parse(&html, a)))),
                        Err(e) if e.never_sent() => return Err(e.into()),
                        Err(_) => {
                            for a in chunk {
                                out.push(self.fetch(a)?); // one by one, each with its own error
                            }
                        }
                    }
                }
                Ok(out)
            }
            Kind::Ekart => {
                let mut out = vec![];
                for chunk in awbs.chunks(EK_BATCH) {
                    match self.ek_call(chunk) {
                        Ok(payload) => {
                            out.extend(chunk.iter().map(|a| finished(ek_build(a, payload.get(a)))));
                        }
                        Err(e) if e.never_sent() => return Err(e.into()),
                        Err(e) => {
                            for a in chunk {
                                let mut t = new_result(a, self.kind.name());
                                t.error = format!("{}: {e}", e.name());
                                out.push(finished(t));
                            }
                        }
                    }
                }
                Ok(out)
            }
            _ => awbs.iter().map(|a| self.fetch(a)).collect(),
        }
    }

    fn fetch_one(&self, awb: &str) -> Result<Track> {
        match self.kind {
            Kind::BlueDart => Ok(bd_parse(&self.bd_page(&[awb.to_string()])?, awb)),
            Kind::Delhivery => self.delhivery(awb),
            Kind::Ekart => {
                let payload = self.ek_call(&[awb.to_string()])?;
                Ok(ek_build(awb, payload.get(awb)))
            }
            Kind::Shadowfax => self.shadowfax(awb),
            Kind::Valmo => self.valmo(awb),
            Kind::XpressBees => self.xpressbees(awb),
        }
    }

    // ---- Blue Dart: the server-rendered result page

    fn bd_page(&self, awbs: &[String]) -> Result<String> {
        let headers = with(
            base_headers(&format!("{BD_SITE}/web/guest/home"), BD_SITE),
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        );
        let r = self.client.get(
            BD_RESULT,
            &Ask {
                params: params(&[("trackFor", "0"), ("trackNo", &awbs.join(","))]),
                headers,
                ..Ask::default()
            },
        )?;
        if r.status != 200 {
            return Err(CourierError::Runtime(format!("HTTP {}", r.status)));
        }
        Ok(r.text())
    }

    // ---- Delhivery: the public unified-tracking JSON

    fn delhivery(&self, awb: &str) -> Result<Track> {
        let mut res = new_result(awb, self.kind.name());
        let r = self.client.get(
            DLV_API,
            &Ask {
                params: params(&[("wbn", awb)]),
                headers: base_headers(&format!("{DLV_SITE}/track-v2/package/{awb}"), DLV_SITE),
                ..Ask::default()
            },
        )?;
        if r.status != 200 {
            res.error = format!("HTTP {}", r.status);
            return Ok(res);
        }
        let payload = json_of(&r)?;
        let rows = payload
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(item) = rows.first() else {
            res.status = NOT_FOUND.into();
            res.error = match text(&payload, "message") {
                m if m.is_empty() => "no data returned".into(),
                m => m,
            };
            return Ok(res);
        };
        let status = item
            .get("status")
            .filter(|x| truthy(x))
            .cloned()
            .unwrap_or_else(|| json!({}));
        res.ok = true;
        res.status_raw = s(Some(first(&status, &["status"]))).to_string();
        if res.status_raw.is_empty() {
            res.status_raw = text(item, "hqStatus");
        }
        res.status_detail = text(&status, "instructions");
        if res.status_detail.is_empty() {
            res.status_detail = text(item, "deliveryPillLabel");
        }
        res.last_update = to_iso(status.get("statusDateTime").unwrap_or(&Value::Null));
        let exp = first(item, &["expectedDate", "promiseDate"]);
        res.expected_delivery = to_iso(if truthy(exp) { exp } else { &Value::Null });
        res.reference_no = text(item, "referenceNo");
        res.origin = text(item, "origin");
        res.destination = text(item, "destination");
        let hint = format!("{} {}", s(item.get("orderType")), s(item.get("productType")));
        let kind = s(status.get("statusType")).to_uppercase();
        if res.reference_no.to_uppercase().starts_with("RT")
            || ["RT", "PP", "DR"].contains(&kind.as_str())
            || DLV_RETURN.is_match(&format!("{hint} {}", res.status_detail))
        {
            res.flow = RETURN.into();
        }
        if let Some(d) = item.get("deliveryDate").filter(|x| truthy(x)) {
            res.delivered_on = to_iso(d);
        }
        for state in item
            .get("trackingStates")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for scan in state.get("scans").and_then(Value::as_array).into_iter().flatten() {
                let status_text = match text(scan, "scan") {
                    t if t.is_empty() => text(state, "label"),
                    t => t,
                };
                let location = match text(scan, "scannedLocation") {
                    t if t.is_empty() => text(scan, "cityLocation"),
                    t => t,
                };
                res.events.push(event(
                    to_iso(first(scan, &["scanDateTime", "scanDate"])),
                    status_text,
                    location,
                    text(scan, "scanNslRemark"),
                ));
            }
        }
        // the public API often leaves every scan's time blank: keep the current status (its time) as a scan
        if !res.last_update.is_empty() && !res.events.iter().any(|e| !e.timestamp.is_empty()) {
            let code = s(status.get("status")).to_uppercase();
            let shown = if code == "PICKUP" {
                "Shipment picked up".to_string()
            } else if res.status_detail.is_empty() {
                res.status_raw.clone()
            } else {
                res.status_detail.clone()
            };
            res.events.push(event(
                res.last_update.clone(),
                shown,
                String::new(),
                format!("current status {code}").trim().to_string(),
            ));
        }
        let flow_now = s(item.get("currentFlow"));
        res.status = classify(&[&res.status_raw, &res.status_detail, &flow_now]).to_string();
        Ok(res)
    }

    // ---- Ekart: JSON behind a CSRF token from the tracking page

    fn ek_token(&self, refresh: bool) -> Result<String> {
        let token = self.token.borrow().clone();
        if !token.is_empty() && !refresh {
            return Ok(token);
        }
        if refresh {
            self.client.reset_session();
        }
        let r = self.client.get(
            EK_PAGE,
            &Ask {
                headers: with(base_headers(EK_SITE, ""), "Accept", "text/html,application/xhtml+xml"),
                ..Ask::default()
            },
        )?;
        let body = r.text();
        let Some(m) = CSRF.captures(&body) else {
            return Err(CourierError::Runtime(
                "could not read csrf-token from Ekart page".into(),
            ));
        };
        *self.token.borrow_mut() = m[1].to_string();
        Ok(m[1].to_string())
    }

    fn ek_headers(awb: &str, token: &str) -> Vec<(String, String)> {
        let mut h = base_headers(&format!("{EK_PAGE}/shipmenttrack/{awb}"), EK_SITE);
        h.push(("content-type".into(), "application/json".into()));
        h.push(("csrf-token".into(), token.into()));
        h.push(("x-user-agent".into(), format!("{UA} EKCL/website/1")));
        h
    }

    fn ek_call(&self, ids: &[String]) -> Result<Value> {
        let body = json!({"tracking_ids": ids});
        let first_id = ids.first().cloned().unwrap_or_default();
        let ask = |token: &str| Ask {
            json: Some(body.clone()),
            headers: Self::ek_headers(&first_id, token),
            ..Ask::default()
        };
        let token = self.ek_token(false)?;
        let mut r = self.client.post(EK_API, &ask(&token))?;
        if EK_STALE.contains(&r.status) {
            // a fresh cookie jar and token, then one more try
            let token = self.ek_token(true)?;
            r = self.client.post(EK_API, &ask(&token))?;
        }
        if r.status != 200 {
            return Err(CourierError::Runtime(format!("HTTP {}", r.status)));
        }
        let v = json_of(&r)?;
        Ok(if truthy(&v) { v } else { json!({}) })
    }

    // ---- Shadowfax: the saruman API behind a static token from the tracker's bundle

    fn sfx_prime(&self) -> Result<()> {
        if !self.token.borrow().is_empty() {
            return Ok(());
        }
        let scrape = || -> Result<Option<String>> {
            let home = self.client.get(
                &format!("{SFX_TRACKER}/"),
                &Ask {
                    headers: with(base_headers("", ""), "Accept", "text/html,application/xhtml+xml"),
                    ..Ask::default()
                },
            )?;
            let home_text = home.text();
            let Some(m) = MAIN_JS.captures(&home_text) else {
                return Ok(None);
            };
            let bundle = self.client.get(
                &format!("{SFX_TRACKER}/{}", &m[1]),
                &Ask {
                    headers: base_headers(&format!("{SFX_TRACKER}/"), ""),
                    ..Ask::default()
                },
            )?;
            Ok(SFX_TOKEN.captures(&bundle.text()).map(|f| f[1].to_string()))
        };
        match scrape() {
            Ok(Some(t)) => *self.token.borrow_mut() = t,
            Ok(None) => {}
            Err(e) if e.never_sent() => return Err(e),
            Err(_) => {} // the known constant below
        }
        if self.token.borrow().is_empty() {
            *self.token.borrow_mut() = SFX_FALLBACK.into();
        }
        Ok(())
    }

    fn sfx_headers(&self) -> Vec<(String, String)> {
        let mut h = base_headers(&format!("{SFX_TRACKER}/"), SFX_TRACKER);
        h.push(("authorization".into(), format!("Token {}", self.token.borrow())));
        h
    }

    fn shadowfax(&self, awb: &str) -> Result<Track> {
        let mut res = new_result(awb, self.kind.name());
        let url = format!("{SFX_API}/web_app/delivery/track/{awb}/");
        let mut r = self.client.get(
            &url,
            &Ask {
                headers: self.sfx_headers(),
                ..Ask::default()
            },
        )?;
        if r.status == 401 {
            // the token was changed: read it again once, then ask again
            self.token.borrow_mut().clear();
            self.primed.set(false);
            self.ensure_primed()?;
            r = self.client.get(
                &url,
                &Ask {
                    headers: self.sfx_headers(),
                    ..Ask::default()
                },
            )?;
        }
        if r.status != 200 {
            let body = r.text();
            let cut: String = body.chars().take(120).collect();
            res.error = format!("HTTP {} {cut}", r.status).trim().to_string();
            if (r.status == 400 || r.status == 404) && body.to_lowercase().contains("exist") {
                res.status = NOT_FOUND.into();
            }
            return Ok(res);
        }
        let payload = json_of(&r)?;
        let details = payload
            .get("order_details")
            .filter(|x| truthy(x))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let stages = payload
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !truthy(&details) && stages.is_empty() {
            res.status = NOT_FOUND.into();
            res.error = match text(&payload, "message") {
                m if m.is_empty() => "no tracking data".into(),
                m => m,
            };
            return Ok(res);
        }
        res.ok = true;
        let leg = s(Some(first(&details, &["type"]))).to_lowercase().to_string();
        let leg = if leg.is_empty() {
            text(&payload, "type").to_lowercase()
        } else {
            leg
        };
        if leg.starts_with("rev") {
            res.flow = RETURN.into();
        } else if leg.starts_with("fwd") {
            res.flow = FORWARD.into();
        }
        res.status_raw = s(Some(first(&details, &["final_status", "status_id"])));
        res.status_detail = text(&details, "remarks");
        res.expected_delivery = to_iso(first(&details, &["exp_delivery_date"]));
        res.reference_no = text(&details, "order_id");
        for stage in &stages {
            let main = text(stage, "main_status");
            let subs = stage
                .get("sub_status")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let times = stage.get("time").and_then(Value::as_array).cloned().unwrap_or_default();
            if subs.is_empty() {
                res.events.push(event(
                    to_iso(times.first().unwrap_or(&Value::Null)),
                    main,
                    String::new(),
                    String::new(),
                ));
                continue;
            }
            for (i, sub) in subs.iter().enumerate() {
                res.events.push(event(
                    to_iso(times.get(i).unwrap_or(&Value::Null)),
                    main.clone(),
                    String::new(),
                    s(Some(sub)),
                ));
            }
        }
        if stages.is_empty() && res.status_raw.is_empty() {
            // known but without scans: an old or not yet manifested reverse pickup, a miss
            res.ok = false;
            res.status = NOT_FOUND.into();
            res.error = "shipment found but no scan history available".into();
            return Ok(res);
        }
        res.status = classify(&[&res.status_raw, &res.status_detail]).to_string();
        Ok(res)
    }

    // ---- Valmo: the public JSON

    fn valmo(&self, awb: &str) -> Result<Track> {
        let mut res = new_result(awb, self.kind.name());
        let request_id = ((self.client.clock.time() * 1000.0) as i64).to_string();
        let r = self.client.get(
            VALMO_API,
            &Ask {
                params: params(&[("request_id", &request_id), ("tracking_id", awb)]),
                headers: base_headers(&format!("{VALMO_SITE}/track/{awb}"), VALMO_SITE),
                ..Ask::default()
            },
        )?;
        if r.status != 200 {
            res.error = format!("HTTP {}", r.status);
            return Ok(res);
        }
        let payload = json_of(&r)?;
        let stages = payload
            .get("tracking")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !truthy(payload.get("success").unwrap_or(&Value::Null)) || stages.is_empty() {
            res.status = NOT_FOUND.into();
            res.error = match text(&payload, "message") {
                m if m.is_empty() => "no tracking data".into(),
                m => m,
            };
            return Ok(res);
        }
        res.ok = true;
        res.expected_delivery = to_iso(first(&payload, &["expected_delivery_date"]));
        let movements: Vec<String> = stages
            .iter()
            .map(|st| match st.get("movement_type") {
                None => String::new(),
                Some(v) => crate::shadow_kit::py_str(v).to_lowercase(),
            })
            .collect();
        if movements
            .iter()
            .any(|m| ["reverse", "return", "backward"].contains(&m.as_str()))
        {
            res.flow = RETURN.into();
        } else if movements.iter().any(|m| m == "forward") {
            res.flow = FORWARD.into();
        }
        for stage in &stages {
            let display = s(Some(first(stage, &["display_name", "status"])));
            if let Some(d) = stage.get("date").filter(|x| truthy(x)) {
                res.events
                    .push(event(to_iso(d), display.clone(), String::new(), text(stage, "status")));
            }
            for sub in stage
                .get("sub_status_list")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                res.events.push(event(
                    to_iso(sub.get("date").unwrap_or(&Value::Null)),
                    s(Some(first(sub, &["display_name", "status"]))),
                    String::new(),
                    text(sub, "status"),
                ));
            }
            if truthy(stage.get("is_current").unwrap_or(&Value::Null)) {
                res.status_raw = display;
                res.last_update = to_iso(stage.get("date").unwrap_or(&Value::Null));
            }
        }
        if res.status_raw.is_empty()
            && let Some(done) = stages
                .iter()
                .rfind(|st| truthy(st.get("is_complete").unwrap_or(&Value::Null)))
        {
            res.status_raw = text(done, "display_name");
        }
        let tail: Vec<&str> = res
            .events
            .iter()
            .rev()
            .take(3)
            .rev()
            .map(|e| e.status.as_str())
            .collect();
        let mut texts = vec![res.status_raw.as_str()];
        texts.extend(tail);
        res.status = classify(&texts).to_string();
        Ok(res)
    }

    // ---- XpressBees: an ALTCHA proof of work, then a plain GET

    fn xpressbees(&self, awb: &str) -> Result<Track> {
        let mut res = new_result(awb, self.kind.name());
        let referer = format!("{XB_SITE}/shipment/tracking?awbNo={awb}");
        let headers = base_headers(&referer, XB_SITE);
        let mut summary = json!({});
        let step = || -> Result<(u16, Value)> {
            let challenge = json_of(&self.client.get(
                XB_CHALLENGE,
                &Ask {
                    headers: base_headers(&format!("{XB_SITE}/"), ""),
                    ..Ask::default()
                },
            )?)?;
            let payload = solve_altcha(&challenge, &self.client.clock)?;
            let post = self.client.post(
                XB_POST,
                &Ask {
                    json: Some(json!({"awbNo": awb, "altchaPayload": payload})),
                    headers: with(headers.clone(), "Content-Type", "application/json"),
                    ..Ask::default()
                },
            )?;
            let body = if post.status == 200 || post.status == 400 {
                json_of(&post)?
            } else {
                Value::Null
            };
            Ok((post.status, body))
        };
        match step() {
            Ok((200, body)) => {
                let rows = first(&body, &["domestic", "international"]);
                if let Some(r) = rows.as_array().and_then(|r| r.first()) {
                    summary = r.clone();
                }
            }
            Ok((400, body)) => {
                res.status = NOT_FOUND.into();
                res.error = body
                    .get("message")
                    .map_or_else(|| "invalid AWB".to_string(), |m| s(Some(m)));
            }
            Ok(_) => {}
            Err(e) if e.never_sent() => return Err(e),
            Err(e) => res.error = format!("summary step: {e}"),
        }
        let r = self.client.get(
            &format!("{XB_SITE}/api/tracking/{awb}"),
            &Ask {
                headers,
                ..Ask::default()
            },
        )?;
        if r.status != 200 {
            if res.error.is_empty() {
                res.error = format!("HTTP {}", r.status);
            }
            return Ok(res);
        }
        let payload = json_of(&r)?;
        let scans = payload
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if scans.is_empty() && !truthy(&summary) {
            res.status = NOT_FOUND.into();
            if res.error.is_empty() {
                res.error = "no tracking data".into();
            }
            return Ok(res);
        }
        res.ok = true;
        res.origin = text(&summary, "origin");
        res.destination = text(&summary, "destination");
        res.reference_no = match text(&payload, "orderId") {
            t if t.is_empty() => text(&summary, "orderId"),
            t => t,
        };
        let edd = if truthy(first(&summary, &["EDD"])) {
            first(&summary, &["EDD"]).clone()
        } else {
            first(&payload, &["edd"]).clone()
        };
        res.expected_delivery = to_iso(&edd);
        res.status_raw = match text(&summary, "status") {
            t if t.is_empty() => scans.first().map(|x| s(x.get("label"))).unwrap_or_default(),
            t => t,
        };
        for scan in &scans {
            res.events.push(event(
                to_iso(scan.get("shipmentDate").unwrap_or(&Value::Null)),
                text(scan, "label"),
                text(scan, "location"),
                if truthy(scan.get("isMilestone").unwrap_or(&Value::Null)) {
                    "milestone".into()
                } else {
                    String::new()
                },
            ));
        }
        res.status = classify(&[&res.status_raw]).to_string();
        Ok(res)
    }
}

const FIELD_MAP: [(&str, &str); 11] = [
    ("status", "status_raw"),
    ("reference no", "reference_no"),
    ("reference number", "reference_no"),
    ("origin", "origin"),
    ("from", "origin"),
    ("destination", "destination"),
    ("to", "destination"),
    ("expected date of delivery", "expected_delivery"),
    ("expected delivery date", "expected_delivery"),
    ("date of delivery", "delivered_on"),
    ("delivered on", "delivered_on"),
];

fn slot<'a>(t: &'a mut Track, attr: &str) -> Option<&'a mut String> {
    match attr {
        "status_raw" => Some(&mut t.status_raw),
        "reference_no" => Some(&mut t.reference_no),
        "origin" => Some(&mut t.origin),
        "destination" => Some(&mut t.destination),
        "expected_delivery" => Some(&mut t.expected_delivery),
        "delivered_on" => Some(&mut t.delivered_on),
        _ => None,
    }
}

/// One waybill's panel of Blue Dart's result page: the details table and the scan table.
fn bd_parse(html: &str, awb: &str) -> Track {
    use scraper::{ElementRef, Html, Selector};
    let mut res = new_result(awb, "BLUEDART");
    let doc = Html::parse_document(html);
    let sel = |css: &str| Selector::parse(css).ok();
    let txt = |e: ElementRef| clean(&e.text().collect::<String>());
    fn by_id<'a>(root: ElementRef<'a>, id: &str) -> Option<ElementRef<'a>> {
        let all = Selector::parse("div").ok()?;
        root.select(&all).find(|e| e.value().id() == Some(id))
    }
    let root = doc.root_element();
    let panel = if root.value().id() == Some(&format!("AWB{awb}")) {
        Some(root)
    } else {
        by_id(root, &format!("AWB{awb}"))
    };
    let Some(panel) = panel else {
        res.status = NOT_FOUND.into();
        res.error = "not handed over to Blue Dart yet (no record)".into();
        return res;
    };
    res.ok = true;
    if let (Some(details), Some(tr), Some(th), Some(td)) =
        (by_id(panel, &format!("SHIP{awb}")), sel("tr"), sel("th"), sel("td"))
    {
        for row in details.select(&tr) {
            let (Some(header), Some(value)) = (row.select(&th).next(), row.select(&td).next()) else {
                continue;
            };
            let label = txt(header).to_lowercase();
            let label = label.trim_end_matches(':');
            if let Some((_, attr)) = FIELD_MAP.iter().find(|(l, _)| *l == label) {
                let v = txt(value);
                if let Some(slot) = slot(&mut res, attr)
                    && slot.is_empty()
                {
                    *slot = v;
                }
            }
        }
    }
    if let (Some(scans), Some(rows), Some(td)) = (by_id(panel, &format!("SCAN{awb}")), sel("tbody tr"), sel("td")) {
        for row in scans.select(&rows) {
            let cells: Vec<String> = row.select(&td).map(txt).collect();
            if cells.len() < 3 {
                continue;
            }
            let time_part = cells.get(3).cloned().unwrap_or_default();
            res.events.push(event(
                iso_text(format!("{} {time_part}", cells[2]).trim()),
                cells[1].clone(),
                cells[0].clone(),
                String::new(),
            ));
        }
    }
    if !res.expected_delivery.is_empty() {
        res.expected_delivery = iso_text(&res.expected_delivery);
    }
    if !res.delivered_on.is_empty() {
        res.delivered_on = iso_text(&res.delivered_on);
    }
    if res.events.is_empty() && res.status_raw.is_empty() {
        res.status = NOT_FOUND.into();
        res.error = "no scan data on result page".into();
        return res;
    }
    res.status = classify(&[&res.status_raw]).to_string();
    res
}

/// One AWB's item of Ekart's answer.
fn ek_build(awb: &str, item: Option<&Value>) -> Track {
    let mut res = new_result(awb, "EKART");
    let Some(item) = item.filter(|i| truthy(i)) else {
        res.status = NOT_FOUND.into();
        res.error = "no tracking data".into();
        return res;
    };
    res.ok = true;
    res.origin = text(item, "sourceCity");
    res.destination = text(item, "destinationCity");
    res.expected_delivery = to_iso(item.get("expectedDeliveryDate").unwrap_or(&Value::Null));
    for scan in item
        .get("shipmentTrackingDetails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        res.events.push(event(
            to_iso(scan.get("date").unwrap_or(&Value::Null)),
            text(scan, "statusDetails"),
            text(scan, "city"),
            String::new(),
        ));
    }
    let mut best: Option<&Event> = None;
    for e in &res.events {
        if best.is_none_or(|b| e.timestamp > b.timestamp) {
            best = Some(e);
        }
    }
    if let Some(b) = best {
        res.status_raw = b.status.clone();
    }
    res.status = classify(&[&res.status_raw]).to_string();
    res
}

// ------------------------------------------------------------------ the registry

/// Fallback only, when the partner column is blank: AWB shape -> courier (registry.py `AWB_PATTERNS`).
static AWB_PATTERNS: LazyLock<Vec<(Regex, Kind)>> = LazyLock::new(|| {
    [
        (r"(?i)^VL\d{10,}$", Kind::Valmo),
        (r"(?i)^(SF|R)\w{8,}$", Kind::Shadowfax),
        (r"(?i)^SDLC\d{6,}$", Kind::Ekart),
        (r"(?i)^MY(SP|SC|EC|EP)\d{8,}$", Kind::Ekart),
        (r"^\d{11}$", Kind::BlueDart),
        (r"^1950\d{11}$", Kind::Delhivery),
        (r"^\d{13,14}$", Kind::XpressBees),
    ]
    .into_iter()
    .map(|(p, k)| (Regex::new(p).expect("awb pattern"), k))
    .collect()
});

pub fn normalize_name(name: &str) -> String {
    name.to_uppercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// registry.py `CourierRegistry`: a partner name (or the AWB's shape) to its courier, one adapter each.
pub struct Registry {
    wire: Arc<dyn Wire>,
    clock: Rc<Clock>,
    config: Value,
    by_key: Vec<(String, Kind)>,
    built: RefCell<BTreeMap<&'static str, Rc<Courier>>>,
}

impl Registry {
    pub fn new(wire: &Arc<dyn Wire>, clock: &Rc<Clock>, config: Value) -> Self {
        let mut by_key: Vec<(String, Kind)> = vec![];
        for k in Kind::ALL {
            for label in std::iter::once(k.name()).chain(k.aliases().iter().copied()) {
                let key = normalize_name(label);
                by_key.retain(|(x, _)| *x != key);
                by_key.push((key, k));
            }
        }
        Self {
            wire: wire.clone(),
            clock: clock.clone(),
            config,
            by_key,
            built: RefCell::new(BTreeMap::new()),
        }
    }

    pub fn resolve_name(&self, partner: &str, awb: &str) -> Option<Kind> {
        let key = normalize_name(partner);
        if !key.is_empty() {
            if let Some((_, k)) = self.by_key.iter().find(|(x, _)| *x == key) {
                return Some(*k);
            }
            // partial: "DELHIVERY SURFACE" -> DELHIVERY
            if let Some((_, k)) = self
                .by_key
                .iter()
                .find(|(known, _)| known.len() >= 4 && (key.contains(known.as_str()) || known.contains(&key)))
            {
                return Some(*k);
            }
        }
        let text = awb.trim();
        if !text.is_empty() {
            return AWB_PATTERNS.iter().find(|(p, _)| p.is_match(text)).map(|(_, k)| *k);
        }
        None
    }

    /// Couriers whose AWB shape fits, other than `exclude`: tried when the named courier does not know the AWB.
    pub fn alternatives(&self, awb: &str, exclude: &str) -> Vec<&'static str> {
        let text = awb.trim();
        let ex = normalize_name(exclude);
        let mut out: Vec<&'static str> = vec![];
        for (p, k) in AWB_PATTERNS.iter() {
            if p.is_match(text) && !out.contains(&k.name()) {
                out.push(k.name());
            }
        }
        out.retain(|n| *n != ex);
        out
    }

    pub fn get(&self, partner: &str, awb: &str) -> Option<Rc<Courier>> {
        let kind = self.resolve_name(partner, awb)?;
        let mut built = self.built.borrow_mut();
        let c = built.entry(kind.name()).or_insert_with(|| {
            let cfg = self
                .config
                .get("couriers")
                .and_then(|c| c.get(kind.name()))
                .cloned()
                .unwrap_or_else(|| json!({}));
            Rc::new(Courier::new(kind, &self.wire, &self.clock, &cfg))
        });
        Some(c.clone())
    }
}
