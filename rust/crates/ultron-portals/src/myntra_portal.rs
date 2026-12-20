//! Myntra partner portal (partners.myntrainfo.com): report jobs, payments, invoices, style ratings and list, SPF
//! claims and colour grouping, on the owner's saved login (Python `ultron/workings/portals/myntra.py`).
//!
//! The portal login has a reCAPTCHA, so nothing here signs in: the owner signs in by hand and the cookies are kept
//! on the Telegram worker (`services::myntra_session_read` / `myntra_session_save`). Every call goes through the
//! wire, so the live switch (ULTRON_RUST_LIVE) holds it like every other call; the dry run against Python's own
//! requests is `tests/wire_parity.rs` (`myntra_portal_dry_run`).
//!
//! The portal sits behind Akamai's bot manager, which turns away a client that does not look like Chrome at the
//! TLS level. Python sends through curl_cffi's Chrome impersonation; the live wire here is `wire::chrome()`, the same
//! Chrome fingerprint (wreq's Chrome emulation), so the portal sees what it sees from Python.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Days, FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::wire::{self, Call, ReplayMiss, Session, SwitchOff, Wire};

use crate::util::{Kind, check_shape, py_repr, py_str, truthy};

pub const API: &str = "https://partnersapi.myntrainfo.com/api/partners";
pub const BASE: &str = "https://partnersapi.myntrainfo.com/api";
pub const PORTAL: &str = "https://partners.myntrainfo.com";
pub const SPF_API: &str = "https://partnersapi.myntrainfo.com/api/spf";
pub const SPF_BLOB: &str = "https://myntrascmuistaticassets.blob.core.windows.net/spf-claims";
pub const GROUPING_BLOB: &str = "https://myntracms.blob.core.windows.net/diy-assets/";
/// Every Myntra seller account and its partner id (docs/CENTRALISE.md).
pub const SELLERS: [(&str, i64); 4] = [("MAIN", 19170), ("DBCC", 32207), ("FMCC", 35426), ("EXIM", 109_704)];
pub const REPORT_ID: i64 = 4; // Seller_Orders_Report
pub const RETURNS_REPORT_ID: i64 = 12; // Seller_Returns_Report
pub const SJIT_RETURNS_REPORT_ID: i64 = 70; // SJIT_Customer_Returns_Report
pub const COOLDOWN_MINUTES: f64 = 16.0;
pub const STORE_ID: i64 = 2297;
pub const SPF_BULK_MAX: usize = 500;
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const SPF_STATUSES: [&str; 13] = [
    "OPEN",
    "IN_REVIEW",
    "ACCEPT",
    "REJECT",
    "MANUAL",
    "INVOICE_CREATED",
    "INVOICE_INITIATED",
    "PAYMENT_INITIATED",
    "PAYMENT_COMPLETED",
    "AWAITING_SELLER_RESPONSE",
    "AWAITING_AGENT_RESPONSE",
    "CLOSED",
    "DISPUTED",
];
/// job statuses that will never complete
pub const FAILED: [&str; 8] = [
    "FAIL",
    "ERROR",
    "CANCEL",
    "REJECT",
    "INTERRUPT",
    "ABORT",
    "EXPIRE",
    "TIMEOUT",
];
pub const UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// "Authorization could not be completed" is asked again after these pauses before it counts as a logout
pub const AUTH_RETRY_PAUSES: [f64; 3] = [10.0, 30.0, 60.0];
/// PortalDown on a safe call is asked again after these pauses
pub const DOWN_RETRY_PAUSES: [f64; 3] = [20.0, 60.0, 120.0];
/// Myntra's data copy of a day runs to about 03:30 AM IST of it; a time after this hour is past any cut
pub const COPY_CUT: u32 = 6;
/// Date columns of the Seller_Orders_Report (header case differs between downloads)
pub const STAMP_COLUMNS: [&str; 10] = [
    "created on",
    "packed on",
    "fmpu date",
    "inscanned on",
    "shipped on",
    "delivered on",
    "cancelled on",
    "rto creation date",
    "lost date",
    "return creation date",
];

static COOLDOWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)cool|wait|minute|already|recent|frequent|too many|try again|later|internal server error|while schedul",
    )
    .expect("cooldown")
});
static NOT_LOGIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(_abck|ak_bmsc|bm_\w+|_ga\w*|_gid|_gcl\w*)$").expect("not login"));
static DOWN_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)internal server error|service unavailable|timed? ?out").expect("down"));
static AUTH_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)auth|login|session|unauthori").expect("auth"));
static PASSING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)status: 5\d\d|timed? ?out").expect("passing"));
static CURL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)(?:-b|--cookie)\s+(?:'(.*?)'|"(.*?)")"#).expect("curl"));
static NEXT_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^cookie[ \t]*\r?\n[ \t]*([^\r\n]+)").expect("next line"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)^[ \t]*cookie:\s*([^'"\r\n]+)"#).expect("header"));
static SELLER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""sellerId":\s*"?(\d+)"#).expect("seller"));
static PARTNER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""partnerId":\s*"?(\d+)"#).expect("partner"));

pub fn ist() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 1800).unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC"))
}

#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    /// the saved portal session is missing, invalid or logged out
    #[error("{0}")]
    SessionExpired(String),
    /// the portal itself failed (HTTP 5xx, its gateway's error page): not a logout
    #[error("{0}")]
    PortalDown(String),
    /// a call that changes something was answered by PortalDown: it may have been done, so it is not sent again
    #[error("{0}")]
    PortalUnsure(String),
    /// an answer in another shape (Python's PortalChanged)
    #[error("{0}")]
    Changed(String),
    /// a value the caller gave that the portal would not take (Python's ValueError)
    #[error("{0}")]
    Value(String),
    #[error("{0}")]
    Failed(String),
    /// the portal understood the question and said no (an unknown style; Python myntra_pricing.Refused)
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

pub(crate) type Result<T> = std::result::Result<T, PortalError>;

impl PortalError {
    /// Python's RuntimeError family (every portal error but a failed send).
    fn runtime(&self) -> bool {
        !matches!(self, Self::Wire(_) | Self::Value(_))
    }
    /// A failed send that surely never went out: never caught, so a switched-off run stays loud.
    pub(crate) fn never_sent(&self) -> bool {
        matches!(self, Self::Wire(e) if e.is::<SwitchOff>() || e.is::<ReplayMiss>())
    }
}

fn changed(e: String) -> PortalError {
    PortalError::Changed(e)
}

pub(crate) fn headers() -> [(&'static str, &'static str); 5] {
    [
        ("accept", "application/json"),
        ("x-requested-with", "XMLHttpRequest"),
        ("x-myntra-app-name", "partners"),
        ("origin", PORTAL),
        ("referer", "https://partners.myntrainfo.com/Reports/ops-reports"),
    ]
}

fn head(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

/// Python's int() of a JSON value (a number or its text).
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn created_on(job: &Value) -> i64 {
    py_int(&job["createdOn"]).unwrap_or(0)
}

// ------------------------------------------------------------------------------------------------ saved session

/// The owner's saved portal login.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedSession {
    pub cookies: Vec<Value>,
    /// when it was saved, local time
    pub saved_at: Option<NaiveDateTime>,
}

impl SavedSession {
    /// When the login cookies run out (the earliest one), local time; None when unknown.
    pub fn expires(&self, tz: FixedOffset) -> Option<NaiveDateTime> {
        self.cookies
            .iter()
            .filter(|c| truthy(&c["httpOnly"]) && !NOT_LOGIN.is_match(c["name"].as_str().unwrap_or_default()))
            .filter_map(|c| c["expires"].as_f64().filter(|e| *e > 0.0))
            .min_by(f64::total_cmp)
            .and_then(|e| local_time(e, tz))
    }
}

fn local_time(secs: f64, tz: FixedOffset) -> Option<NaiveDateTime> {
    let whole = secs.floor() as i64;
    let nanos = ((secs - secs.floor()) * 1e9) as u32;
    tz.timestamp_opt(whole, nanos).single().map(|t| t.naive_local())
}

fn cookie_header(text: &str) -> Vec<Value> {
    let raw = CURL
        .captures(text)
        .and_then(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string()))
        .or_else(|| NEXT_LINE.captures(text).map(|c| c[1].to_string()))
        .or_else(|| HEADER.captures(text).map(|c| c[1].to_string()))
        .unwrap_or_else(|| text.to_string());
    raw.split(';')
        .filter_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            (!name.is_empty()).then(|| json!({"name": name, "value": value, "domain": ".myntrainfo.com"}))
        })
        .collect()
}

/// An ISO time ("...Z" from a browser, or local) as a naive local time.
fn local_iso(v: &Value, tz: FixedOffset) -> Option<NaiveDateTime> {
    let t = v.as_str().filter(|t| !t.is_empty())?;
    let t = t.replace('Z', "+00:00");
    if let Ok(d) = DateTime::parse_from_rfc3339(&t) {
        return Some(d.with_timezone(&tz).naive_local());
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&t, f).ok())
        .or_else(|| {
            NaiveDate::parse_from_str(&t, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// The saved session from what the worker or a file holds: {"savedAt", "cookies": [...]}, {"cookie": "a=1"}, a
/// Cookie header, the DevTools request headers or a "Copy as cURL".
pub fn parse_session(text: &str, tz: FixedOffset) -> Result<SavedSession> {
    let text = text.trim();
    if text.is_empty() {
        return Err(PortalError::SessionExpired(
            "no Myntra session saved (MYNTRA_SESSION_JSON)".into(),
        ));
    }
    if let Ok(data) = serde_json::from_str::<Value>(text) {
        if let Some(list) = data.get("cookies").and_then(Value::as_array) {
            let cookies = list
                .iter()
                .filter(|c| c["domain"].as_str().unwrap_or_default().contains("myntrainfo") && truthy(&c["name"]))
                .cloned()
                .collect();
            return Ok(SavedSession {
                cookies,
                saved_at: local_iso(&data["savedAt"], tz),
            });
        }
        if let Some(c) = data.get("cookie").and_then(Value::as_str) {
            return Ok(SavedSession {
                cookies: cookie_header(c),
                saved_at: None,
            });
        }
    }
    let cookies = cookie_header(text);
    if cookies.is_empty() {
        return Err(PortalError::SessionExpired(
            "Myntra session JSON not understood: expected cookies".into(),
        ));
    }
    Ok(SavedSession {
        cookies,
        saved_at: None,
    })
}

/// A line for Telegram when the login runs out within `warn_days`, else "". Without cookie expiry dates the
/// session is taken to last `life_days` from saving.
pub fn expiry_warning(s: &SavedSession, warn_days: i64, now: NaiveDateTime, life_days: i64, tz: FixedOffset) -> String {
    let mut ends = s.expires(tz);
    let guessed = ends.is_none() && s.saved_at.is_some();
    if guessed {
        ends = s.saved_at.map(|t| t + chrono::Duration::days(life_days));
    }
    let Some(ends) = ends else { return String::new() };
    let left = ends - now;
    if left > chrono::Duration::days(warn_days) {
        return String::new();
    }
    let days = left.num_seconds().div_euclid(86_400).max(0);
    let when = if days == 0 {
        "today".to_string()
    } else {
        format!("in {days} day(s)")
    };
    match s.saved_at.filter(|_| guessed) {
        Some(saved) => format!(
            "Myntra portal session saved {}: may expire soon ({when}, about {life_days} days)",
            saved.format("%d %b")
        ),
        None => format!("Myntra portal session expires {} ({when})", ends.format("%d %b %H:%M")),
    }
}

// ------------------------------------------------------------------------------------------------ report jobs

/// The report request's queryParams without dates, with the report's own partner type.
pub fn query_for(report_id: i64) -> Value {
    let part = if report_id == SJIT_RETURNS_REPORT_ID {
        "SJIT"
    } else {
        "PPMP"
    };
    json!({"storeId": STORE_ID, "partnerType": part})
}

fn ts_date(ms: &Value, tz: FixedOffset) -> Option<NaiveDate> {
    let ms = ms.as_f64().filter(|m| *m != 0.0)?;
    local_time(ms / 1000.0, tz).map(|t| t.date())
}

fn iso_date(v: &Value) -> Option<NaiveDate> {
    v.as_str().and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok())
}

fn status_of(job: &Value) -> String {
    let s = &job["status"];
    if truthy(s) { py_str(s) } else { String::new() }.to_uppercase()
}

/// (first, last day) of a usable job of that report for the store: not failed, and requested after its last day.
pub fn job_range(job: &Value, report_id: i64, tz: FixedOffset) -> Option<(NaiveDate, NaiveDate)> {
    let q = &job["queryParams"];
    let status = status_of(job);
    if job["reportId"].as_i64() != Some(report_id) || FAILED.iter().any(|f| status.contains(f)) {
        return None;
    }
    if py_str(&q["storeId"]) != STORE_ID.to_string() || q["partnerType"] != query_for(report_id)["partnerType"] {
        return None;
    }
    let (first, last) = (iso_date(&q["reportStartDate"])?, iso_date(&q["reportEndDate"])?);
    let created = ts_date(&job["createdOn"], tz)?;
    (created > last).then_some((first, last))
}

fn newest(fit: Vec<&Value>) -> Option<Value> {
    // max() keeps the first of equal ones
    fit.into_iter()
        .fold(None::<&Value>, |best, j| match best {
            Some(b) if created_on(b) >= created_on(j) => Some(b),
            _ => Some(j),
        })
        .cloned()
}

/// Newest usable job of that report for exactly start..end (done or still running).
pub fn exact_job(jobs: &[Value], report_id: i64, start: NaiveDate, end: NaiveDate, tz: FixedOffset) -> Option<Value> {
    newest(
        jobs.iter()
            .filter(|j| job_range(j, report_id, tz) == Some((start, end)))
            .collect(),
    )
}

/// Newest usable job of that report whose dates hold all of start..end.
pub fn covering_job(
    jobs: &[Value],
    report_id: i64,
    start: NaiveDate,
    end: NaiveDate,
    tz: FixedOffset,
) -> Option<Value> {
    newest(
        jobs.iter()
            .filter(|j| job_range(j, report_id, tz).is_some_and(|(a, b)| a <= start && b >= end))
            .collect(),
    )
}

fn days(first: NaiveDate, last: NaiveDate) -> BTreeSet<NaiveDate> {
    first.iter_days().take_while(|d| *d <= last).collect()
}

fn report_time(value: &str) -> Option<NaiveDateTime> {
    let t = value.trim();
    NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f").ok()
}

/// How fresh a Seller_Orders_Report CSV's data is: the newest time in any of its date columns.
pub fn data_stamp(text: &str) -> Option<NaiveDateTime> {
    let rows = crate::omsguru::stock::csv_rows(text);
    let mut it = rows.into_iter();
    let head: Vec<String> = it.next()?.iter().map(|h| h.trim().to_lowercase()).collect();
    let mut newest: Option<NaiveDateTime> = None;
    for row in it {
        for col in STAMP_COLUMNS {
            // csv.DictReader: a later column of the same name wins
            let Some(i) = head.iter().rposition(|h| h == col) else {
                continue;
            };
            if let Some(t) = row.get(i).and_then(|v| report_time(v))
                && newest.is_none_or(|n| t > n)
            {
                newest = Some(t);
            }
        }
    }
    newest
}

/// The last day a report with that data time holds in full (Python `data_through`).
pub fn data_through(stamp: Option<NaiveDateTime>, today: NaiveDate) -> Option<NaiveDate> {
    let stamp = stamp?;
    if chrono::Timelike::hour(&stamp) >= COPY_CUT && stamp.date() < today {
        return Some(stamp.date());
    }
    stamp.date().min(today).checked_sub_days(Days::new(1))
}

/// Whether a paged list is read to its end: an empty page; every one of `total` rows when the portal names its
/// total; else a short page.
pub fn last_page(rows: usize, read: usize, total: &Value, size: usize) -> bool {
    if rows == 0 {
        return true;
    }
    match py_int(total).filter(|_| !total.is_null()) {
        Some(t) => i64::try_from(read).unwrap_or(i64::MAX) >= t,
        None => rows < size,
    }
}

/// Which existing jobs give the wanted days: (completed jobs to download, newest first; jobs still running to wait
/// for; days no job covers).
pub fn plan(jobs: &[Value], want: &[NaiveDate], tz: FixedOffset) -> (Vec<Value>, Vec<Value>, Vec<NaiveDate>) {
    let mut usable: Vec<&Value> = jobs.iter().filter(|j| job_range(j, REPORT_ID, tz).is_some()).collect();
    usable.sort_by_key(|j| std::cmp::Reverse(created_on(j)));
    let mut need: BTreeSet<NaiveDate> = want.iter().copied().collect();
    let (mut done, mut running) = (vec![], vec![]);
    for want_done in [true, false] {
        for job in &usable {
            let finished = status_of(job) == "COMPLETED" && truthy(&job["successFile"]);
            if finished != want_done {
                continue;
            }
            let Some((a, b)) = job_range(job, REPORT_ID, tz) else {
                continue;
            };
            let got: BTreeSet<NaiveDate> = need.intersection(&days(a, b)).copied().collect();
            if !got.is_empty() {
                if finished { &mut done } else { &mut running }.push((*job).clone());
                need.retain(|d| !got.contains(d));
            }
        }
    }
    (done, running, need.into_iter().collect())
}

fn job_shape(rows: &[Value]) -> Result<()> {
    check_shape(
        rows,
        &[
            ("id", Kind::Int),
            ("reportId", Kind::Int),
            ("status", Kind::Str),
            ("createdOn", Kind::Int),
            ("queryParams", Kind::Dict),
            ("successFile", Kind::OptStr),
            ("statusMessage", Kind::OptStr),
        ],
        "Myntra report job",
        "id",
    )
    .map_err(changed)
}

// ------------------------------------------------------------------------------------------------ the client

/// The time a wait has used: the real time, or the pauses taken when a replay does not wait.
struct Clock {
    start: Cell<Instant>,
    slept: Cell<f64>,
}

pub struct MyntraPortal {
    s: Session,
    timeout: Duration,
    tz: FixedOffset,
    /// Unix seconds when the clock started
    t0: f64,
    clock: Clock,
}

pub type Report = (String, Vec<u8>);

/// A report file as CSV bytes: a zipped report gives its first `.csv` member (Python's `report_frame`:
/// `z.read(next(n for n in z.namelist() if n.lower().endswith(".csv")))`), any other file is the CSV itself.
pub fn report_csv(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    if !data.starts_with(b"PK") {
        return Ok(data.to_vec());
    }
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data))
        .map_err(|_| PortalError::Failed("File is not a zip file".into()))?;
    let name = z
        .file_names()
        .filter_map(|n| n.ok().map(|c| c.into_owned()))
        .find(|n| n.to_lowercase().ends_with(".csv"))
        // Python's next() on an empty generator: a StopIteration, whose text is empty
        .ok_or_else(|| PortalError::Failed(String::new()))?;
    let mut out = Vec::new();
    z.by_name(&name)
        .map_err(|e| PortalError::Failed(e.to_string()))?
        .read_to_end(&mut out)
        .map_err(|e| PortalError::Failed(e.to_string()))?;
    Ok(out)
}

impl MyntraPortal {
    /// A client on the saved session; `now` is the time the run starts (its clock runs on from there).
    pub fn new(wire: &Arc<dyn Wire>, session: &SavedSession, tz: FixedOffset, now: DateTime<FixedOffset>) -> Self {
        let s = Session::new(wire.clone(), Duration::from_secs(60));
        s.set_header("user-agent", UA);
        for c in &session.cookies {
            let domain = c["domain"]
                .as_str()
                .filter(|d| !d.is_empty())
                .unwrap_or(".myntrainfo.com");
            s.set_cookie(c["name"].as_str().unwrap_or_default(), &py_str(&c["value"]), domain);
        }
        Self {
            s,
            timeout: Duration::from_secs(60),
            tz,
            t0: now.timestamp_millis() as f64 / 1000.0,
            clock: Clock {
                start: Cell::new(Instant::now()),
                slept: Cell::new(0.0),
            },
        }
    }

    /// On the real portal, behind the live switch, through Chrome's TLS and HTTP/2 fingerprint (Akamai turns plain
    /// clients away; Python's curl_cffi impersonates Chrome the same way).
    pub fn live(session: &SavedSession) -> Result<Self> {
        let wire: Arc<dyn Wire> = wire::chrome()?;
        let tz = ist();
        Ok(Self::new(&wire, session, tz, chrono::Utc::now().with_timezone(&tz)))
    }

    /// Seconds the client's clock has run: the real time, or the pauses taken when a replay does not wait.
    pub fn elapsed(&self) -> f64 {
        if self.s.waits() {
            self.clock.start.get().elapsed().as_secs_f64()
        } else {
            self.clock.slept.get()
        }
    }

    /// Starts the clock again from `now` (a dry run's steps each start at the same time, as Python's do).
    pub fn reset_clock(&self) {
        self.clock.start.set(Instant::now());
        self.clock.slept.set(0.0);
    }

    /// Waits (through the wire: a replay does not wait).
    pub fn pause(&self, secs: f64) {
        let secs = secs.max(0.0);
        self.clock.slept.set(self.clock.slept.get() + secs);
        self.s.sleep(Duration::from_secs_f64(secs));
    }

    /// Unix seconds now.
    /// The portal's HTTP session (the login cookies and the browser's user agent).
    pub(crate) fn session(&self) -> &Session {
        &self.s
    }

    pub fn time(&self) -> f64 {
        self.t0 + self.elapsed()
    }

    fn now(&self) -> NaiveDateTime {
        local_time(self.time(), self.tz).unwrap_or_default()
    }

    fn today(&self) -> NaiveDate {
        self.now().date()
    }

    fn url(path: &str) -> String {
        if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{API}{path}")
        }
    }

    /// One portal call (Python `_call`): PortalDown is asked again only for a safe call; a call that changes
    /// something gets PortalUnsure instead. A passing "Authorization could not be completed" is asked again.
    fn call(
        &self,
        method: &str,
        path: &str,
        safe: Option<bool>,
        build: &dyn Fn(Call<'_>) -> Call<'_>,
    ) -> Result<Value> {
        let safe = safe.unwrap_or(matches!(method, "GET" | "HEAD" | "OPTIONS"));
        let (mut auth, mut down) = (AUTH_RETRY_PAUSES.to_vec(), DOWN_RETRY_PAUSES.to_vec());
        loop {
            let (pause, why) = match self.call_once(method, path, build) {
                Err(PortalError::PortalDown(m)) => {
                    if !safe {
                        return Err(PortalError::PortalUnsure(format!(
                            "{m}; the portal may have done it, not sent again"
                        )));
                    }
                    if down.is_empty() {
                        return Err(PortalError::PortalDown(m));
                    }
                    (down.remove(0), m)
                }
                Err(PortalError::SessionExpired(m)) => {
                    if auth.is_empty() || !m.starts_with("portal: ") || !m.contains("could not be completed") {
                        return Err(PortalError::SessionExpired(m));
                    }
                    (auth.remove(0), m)
                }
                other => return other,
            };
            eprintln!("WARNING Myntra portal {path}: {why}; asking again in {pause} s");
            self.pause(pause);
        }
    }

    fn call_once(&self, method: &str, path: &str, build: &dyn Fn(Call<'_>) -> Call<'_>) -> Result<Value> {
        let call = self
            .s
            .request(method, &Self::url(path))
            .headers(&headers())
            .timeout(self.timeout);
        let r = build(call).send()?;
        if matches!(r.status, 401 | 403) {
            return Err(PortalError::SessionExpired(format!(
                "portal answered HTTP {}: logged out",
                r.status
            )));
        }
        let Ok(data) = serde_json::from_slice::<Value>(&r.body) else {
            if r.status >= 500 {
                return Err(PortalError::PortalDown(format!("portal down: HTTP {}", r.status)));
            }
            return Err(PortalError::SessionExpired(format!(
                "portal answered HTTP {} with a page, not data: logged out",
                r.status
            )));
        };
        let status = data.get("status").filter(|s| truthy(s)).cloned().unwrap_or(json!({}));
        let kind = &status["statusType"];
        if r.status >= 400 || !(kind.is_null() || kind == "SUCCESS") {
            let msg = if truthy(&status["statusMessage"]) {
                py_str(&status["statusMessage"])
            } else {
                head(&r.text(), 200)
            };
            if r.status >= 500 || DOWN_TEXT.is_match(&msg) {
                return Err(PortalError::PortalDown(format!(
                    "portal down: HTTP {} {}",
                    r.status,
                    head(&msg, 120)
                )));
            }
            if AUTH_TEXT.is_match(&msg) {
                return Err(PortalError::SessionExpired(format!("portal: {msg}")));
            }
            return Err(PortalError::Failed(format!(
                "Myntra portal {path}: HTTP {} {msg}",
                r.status
            )));
        }
        Ok(data)
    }

    /// One read for `ultron portal-call` (GET, or a POST the caller checked against its read-only list): the
    /// answer's JSON, with the same retries and logged-out checks as every other call.
    pub fn read_call(
        &self,
        method: &str,
        url: &str,
        query: Vec<(String, String)>,
        body: Option<Value>,
    ) -> Result<Value> {
        self.call(method, url, Some(true), &move |c| {
            let c = c.query_owned(query.clone());
            match &body {
                Some(b) => c.json(b.clone()),
                None => c,
            }
        })
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let q: Vec<(String, String)> = query.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        self.call("GET", path, None, &move |c| c.query_owned(q.clone()))
    }

    fn send_json(&self, method: &str, path: &str, safe: Option<bool>, body: Value) -> Result<Value> {
        self.call(method, path, safe, &move |c| c.json(body.clone()))
    }

    /// The cookies as they are now (the portal renews its login tokens in its answers), as Python saves them.
    pub fn cookies(&self) -> Vec<Value> {
        let mut out: Vec<(String, Value)> = vec![];
        for c in self.s.jar() {
            if !c.domain.contains("myntrainfo") {
                continue;
            }
            let at = out.iter().position(|(n, _)| *n == c.name);
            if at.is_some() && c.domain.starts_with('.') {
                continue;
            }
            let v = json!({"name": c.name, "value": c.value, "domain": c.domain, "path": c.path,
                           "expires": c.expires.unwrap_or(-1), "httpOnly": !NOT_LOGIN.is_match(&c.name)});
            match at {
                Some(i) => out[i].1 = v,
                None => out.push((c.name, v)),
            }
        }
        out.into_iter().map(|(_, v)| v).collect()
    }

    /// The seller account this login is for (the portal's boot data names its partner id).
    pub fn partner_id(&self) -> Result<Option<i64>> {
        let r = self
            .s
            .get(&format!("{BASE}/boot/partners"))
            .headers(&headers())
            .header("x-myntra-knuth", "yes")
            .timeout(self.timeout)
            .send()?;
        if r.status != 200 {
            return Ok(None);
        }
        let text = r.text();
        Ok(SELLER_ID
            .captures(&text)
            .or_else(|| PARTNER_ID.captures(&text))
            .and_then(|c| c[1].parse().ok()))
    }

    /// SessionExpired when the saved session no longer works.
    pub fn check(&self) -> Result<()> {
        self.get("/report/jobs/getWaitingTime", &[]).map(|_| ())
    }

    /// (styleId, {"ratings", "reviews", "average"}) of the account's lifetime ratings, and the portal's
    /// totalCount; read in two orders and joined, since the portal's pages are not stable.
    pub fn style_ratings(&self, page_size: usize, max_pages: usize) -> Result<(Vec<(String, Value)>, i64)> {
        let path = "/seller-performance/style/ratings";
        let mut out: Vec<(String, Value)> = vec![];
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut total: i64 = 0;
        let full = |out: &Vec<(String, Value)>, total: i64| total > 0 && out.len() as i64 >= total;
        let page = |n: usize, sort: Option<(&str, &str)>, total: &mut i64| -> Result<Vec<Value>> {
            let mut body = json!({"lowerRating": 0, "higherRating": 5, "pageNo": n, "pageSize": page_size});
            if let Some((by, order)) = sort {
                body["sortBy"] = json!(by);
                body["sortOrder"] = json!(order);
            }
            let data = self.send_json("POST", path, Some(true), body)?;
            *total = (*total).max(py_int(&data["status"]["totalCount"]).unwrap_or(0));
            Ok(data["data"].as_array().cloned().unwrap_or_default())
        };
        let read = |sort: Option<(&str, &str)>,
                    out: &mut Vec<(String, Value)>,
                    seen: &mut BTreeSet<String>,
                    total: &mut i64|
         -> Result<()> {
            let mut batch = page(0, sort, total)?;
            let mut n0 = 0;
            if batch.is_empty() {
                n0 = 1;
                batch = page(1, sort, total)?;
            }
            let mut n = n0;
            loop {
                for r in &batch {
                    let sid = if truthy(&r["styleId"]) {
                        py_str(&r["styleId"]).trim().to_string()
                    } else {
                        String::new()
                    };
                    if !sid.is_empty() && seen.insert(sid.clone()) {
                        out.push((
                            sid,
                            json!({"ratings": r["styleLifetimeTotalRatings"], "reviews": r["styleLifetimeTotalReviews"],
                                   "average": r["styleLifetimeAvgRating"]}),
                        ));
                    }
                }
                if batch.len() < page_size || n - n0 >= max_pages || full(out, *total) {
                    return Ok(());
                }
                n += 1;
                batch = page(n, sort, total)?;
            }
        };
        for sort in [("styleId", "ASC"), ("styleLifetimeTotalRatings", "DESC")] {
            if full(&out, total) {
                break;
            }
            match read(Some(sort), &mut out, &mut seen, &mut total) {
                Ok(()) => {}
                Err(e @ PortalError::SessionExpired(_)) => return Err(e),
                Err(e) if e.never_sent() => return Err(e),
                Err(e) => {
                    eprintln!("WARNING Myntra style ratings sorted by {} failed ({e})", sort.0);
                    read(None, &mut out, &mut seen, &mut total)?;
                }
            }
        }
        Ok((out, total))
    }

    /// The one-time codes the courier asks for at a warehouse: trip PICKUP or RETURN.
    pub fn otc(&self, warehouse: &str, trip: &str) -> Result<Vec<Value>> {
        let data = self.get(
            &format!("{BASE}/location/otc"),
            &[("warehouse", warehouse), ("trip", trip)],
        )?;
        Ok(data["otcDetails"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|o| json!({"courier": o["courierCode"], "otc": o["otc"], "message": o["status"]["statusMessage"]}))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Python's retry_call: `tries(err)` attempts, waiting `wait(n)` seconds after the n-th; only errors `on`
    /// accepts are asked again.
    pub(crate) fn retry<T>(
        &self,
        what: &str,
        tries: &dyn Fn(&PortalError) -> usize,
        wait: &dyn Fn(usize) -> f64,
        on: &dyn Fn(&PortalError) -> bool,
        f: &mut dyn FnMut() -> Result<T>,
    ) -> Result<T> {
        let mut n = 0;
        loop {
            n += 1;
            match f() {
                Ok(v) => return Ok(v),
                Err(e) if on(&e) && !e.never_sent() => {
                    eprintln!("WARNING {what} failed: {e} (attempt {n})");
                    if n >= tries(&e) {
                        return Err(e);
                    }
                    self.pause(wait(n));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Every payout (UTR) paid start..end (Payments > Payment Summary); kind TOTAL | PREPAID | POSTPAID.
    pub fn payment_history(&self, start: NaiveDate, end: NaiveDate, kind: &str, size: usize) -> Result<Vec<Value>> {
        let mut out = vec![];
        let mut page = 0usize;
        loop {
            let (from, to, pg, sz) = (start.to_string(), end.to_string(), page.to_string(), size.to_string());
            let d = self.retry(
                &format!("Myntra payment history page {page}"),
                &|e| {
                    if !matches!(e, PortalError::SessionExpired(_)) && PASSING.is_match(&e.to_string()) {
                        3
                    } else {
                        1
                    }
                },
                &|n| 15.0 * n as f64,
                &PortalError::runtime,
                &mut || {
                    let data = self.get(
                        "/report/summary/payment-history",
                        &[
                            ("fromDate", from.as_str()),
                            ("toDate", to.as_str()),
                            ("type", kind),
                            ("pageNo", pg.as_str()),
                            ("pageSize", sz.as_str()),
                        ],
                    )?;
                    Ok(if truthy(&data["data"]) {
                        data["data"].clone()
                    } else {
                        json!({})
                    })
                },
            )?;
            let got = d["payments"].as_array().cloned().unwrap_or_default();
            check_shape(
                &got,
                &[
                    ("utrNumber", Kind::Str),
                    ("paymentDate", Kind::Date),
                    ("amount", Kind::Float),
                    ("yearMonth", Kind::Int),
                    ("paymentMethod", Kind::Str),
                    ("utrDetailsLink", Kind::OptStr),
                    ("adviceId", Kind::OptStrInt),
                ],
                "Myntra payout",
                "utrNumber",
            )
            .map_err(changed)?;
            let n = got.len();
            out.extend(got);
            page += 1;
            let pages = py_int(&d["totalPages"]).filter(|p| *p != 0).unwrap_or(page as i64 + 1);
            if last_page(n, out.len(), &d["totalElements"], size) || page as i64 >= pages {
                return Ok(out);
            }
        }
    }

    /// Every invoice, credit note and debit note Myntra issued to this account start..end (Reports > Invoicer).
    pub fn invoices(&self, start: NaiveDate, end: NaiveDate, size: usize) -> Result<Vec<Value>> {
        let mut out = vec![];
        let mut page = 1usize;
        loop {
            let d = self.send_json(
                "POST",
                "/report/invoicing/getInvoice/",
                Some(true),
                json!({"invoiceNumber": [], "invoiceFromDate": start.to_string(), "invoiceToDate": end.to_string(),
                       "documentType": [], "serviceType": [], "invoiceSubType": [], "pageNo": page, "pageSize": size}),
            )?;
            let got = d["results"].as_array().cloned().unwrap_or_default();
            check_shape(
                &got,
                &[
                    ("invoiceNumber", Kind::Str),
                    ("documentType", Kind::Str),
                    ("totalAmount", Kind::Float),
                    ("invoiceDate", Kind::Str),
                    ("serviceType", Kind::OptStr),
                    ("invoiceSubType", Kind::OptStr),
                    ("originalInvoiceNumber", Kind::OptStr),
                    ("isInvoicePdfAvailable", Kind::OptBool),
                ],
                "Myntra invoice",
                "invoiceNumber",
            )
            .map_err(changed)?;
            let n = got.len();
            out.extend(got);
            if last_page(n, out.len(), &d["totalCount"], size) {
                return Ok(out);
            }
            page += 1;
        }
    }

    /// The invoice's PDF, through the signed blob link the portal gives.
    pub fn invoice_pdf(&self, invoice_number: &str) -> Result<Vec<u8>> {
        let d = self.get(
            "/report/invoicing/sellerInvoice/getDownloadableLinkForInvoice",
            &[("invoiceNumber", invoice_number)],
        )?;
        let link = d["fileDownloadPath"].as_str().filter(|l| !l.is_empty());
        let Some(link) = link.filter(|_| d["statusType"] == "SUCCESS") else {
            return Err(PortalError::Failed(format!(
                "Myntra invoice {invoice_number}: no PDF link ({})",
                head(&py_str(&d["statusMessage"]), 80)
            )));
        };
        let r = self.s.get(link).timeout(self.timeout).send()?;
        if r.status != 200 || !r.body.starts_with(b"%PDF") {
            return Err(PortalError::Failed(format!(
                "Myntra invoice {invoice_number}: PDF answered HTTP {}",
                r.status
            )));
        }
        Ok(r.body)
    }

    /// utrNumber -> advice ids of the payouts the dashboard still shows (Last Payment).
    pub fn payment_advices(&self) -> Result<Vec<(String, Vec<Value>)>> {
        let mut out: Vec<(String, Vec<Value>)> = vec![];
        let data = self.get("/report/summary/last-payment", &[])?;
        for d in data["data"].as_array().into_iter().flatten() {
            let both = d["prepaid"]
                .as_array()
                .into_iter()
                .chain(d["postpaid"].as_array())
                .flatten();
            for p in both {
                if truthy(&p["adviceId"]) && truthy(&p["utrNumber"]) {
                    let utr = py_str(&p["utrNumber"]);
                    match out.iter_mut().find(|(u, _)| *u == utr) {
                        Some((_, ids)) => ids.push(p["adviceId"].clone()),
                        None => out.push((utr, vec![p["adviceId"].clone()])),
                    }
                }
            }
        }
        Ok(out)
    }

    /// The line-level rows of one payment advice, from the API.
    pub fn payment_breakup(&self, advice_id: &Value, size: usize) -> Result<Vec<Value>> {
        let mut rows = vec![];
        let mut page = 0usize;
        loop {
            let data = self.get(
                "/report/summary/last-payment/breakup",
                &[
                    ("page_number", &page.to_string()),
                    ("page_size", &size.to_string()),
                    ("paymentAdvisorId", &py_str(advice_id)),
                ],
            )?;
            let d = if truthy(&data["data"]) {
                data["data"].clone()
            } else {
                json!({})
            };
            for c in d["content"].as_array().into_iter().flatten() {
                let mut row = Map::new();
                row.insert("adviceId".into(), advice_id.clone());
                if let Some(o) = c.as_object() {
                    row.extend(o.clone());
                }
                rows.push(Value::Object(row));
            }
            if d["last"] != json!(false) {
                return Ok(rows);
            }
            page += 1;
        }
    }

    /// The account's report jobs, newest first.
    pub fn jobs(&self, size: usize, start: usize) -> Result<Vec<Value>> {
        let data = self.get(
            "/report/jobs/search",
            &[
                ("fetchSize", &size.to_string()),
                ("sortBy", "id"),
                ("sortOrder", "desc"),
                ("start", &start.to_string()),
            ],
        )?;
        let rows = data["data"].as_array().cloned().unwrap_or_default();
        job_shape(&rows)?;
        Ok(rows)
    }

    /// The account's whole report job history, newest first.
    pub fn all_jobs(&self, page: usize) -> Result<Vec<Value>> {
        let mut out = vec![];
        loop {
            let got = self.jobs(page, out.len())?;
            let n = got.len();
            out.extend(got);
            if n < page {
                return Ok(out);
            }
        }
    }

    /// Requests a report job; a cooldown refusal is waited out once, up to `cooldown_wait` minutes. `range` None:
    /// a snapshot report, asked for without dates.
    pub fn schedule(&self, range: Option<(NaiveDate, NaiveDate)>, report_id: i64, cooldown_wait: f64) -> Result<Value> {
        let mut q = query_for(report_id);
        if let Some((start, end)) = range {
            q["reportStartDate"] = json!(start.to_string());
            q["reportEndDate"] = json!(end.to_string());
        }
        let body = json!({"reportId": report_id, "queryParams": q});
        let what = if cooldown_wait > 0.0 {
            format!(
                "Report {report_id} request (a cooldown refusal waits {} min)",
                cooldown_wait as i64
            )
        } else {
            format!("Report {report_id} request (no cooldown wait)")
        };
        // safe: a second report job changes no seller data
        let data = self.retry(
            &what,
            &|e| {
                let cooldown = cooldown_wait > 0.0
                    && !matches!(e, PortalError::SessionExpired(_))
                    && COOLDOWN.is_match(&e.to_string());
                if cooldown { 2 } else { 1 }
            },
            &|_| cooldown_wait * 60.0,
            &PortalError::runtime,
            &mut || {
                let d = self.send_json("POST", "/report/jobs/schedule", Some(true), body.clone())?;
                Ok(d["data"].as_array().cloned().unwrap_or_default())
            },
        )?;
        let Some(job) = data.into_iter().next() else {
            return Err(PortalError::Failed(
                "Myntra portal did not return the scheduled report job".into(),
            ));
        };
        eprintln!(
            "INFO Report {report_id} job {} scheduled for {}",
            py_str(&job["id"]),
            range.map_or("no dates".into(), |(a, b)| format!("{a}..{b}"))
        );
        Ok(job)
    }

    fn refresh(&self, job: &Value) -> Result<Value> {
        Ok(self
            .jobs(50, 0)?
            .into_iter()
            .find(|j| j["id"] == job["id"])
            .unwrap_or_else(|| job.clone()))
    }

    fn wait_job(&self, job: &Value, deadline: f64, poll_seconds: f64) -> Result<Value> {
        let mut job = job.clone();
        if status_of(&job) != "COMPLETED" {
            job = self.refresh(&job)?;
        }
        loop {
            let status = status_of(&job);
            if status == "COMPLETED" && truthy(&job["successFile"]) {
                return Ok(job);
            }
            if FAILED.iter().any(|f| status.contains(f)) {
                return Err(PortalError::Failed(format!(
                    "Myntra report job {} {status}: {}",
                    py_str(&job["id"]),
                    py_str(&job["statusMessage"])
                )));
            }
            if self.time() > deadline {
                return Err(PortalError::Failed(format!(
                    "Myntra report job {} not ready in time ({status})",
                    py_str(&job["id"])
                )));
            }
            self.pause(poll_seconds);
            job = self.refresh(&job)?;
        }
    }

    /// (file name, bytes) of a finished job's report.
    pub fn download(&self, job: &Value) -> Result<Report> {
        let Some(url) = job["successFile"].as_str() else {
            return Err(PortalError::Failed(format!(
                "Myntra report job {} has no file",
                py_str(&job["id"])
            )));
        };
        let r = self
            .s
            .get(&format!("{BASE}/file-manager/getDownloadUrl"))
            .query(&[("url", url)])
            .headers(&headers())
            .timeout(Duration::from_secs(300))
            .follow_redirects(true)
            .send()?;
        if r.status != 200 || r.body.is_empty() {
            return Err(PortalError::Failed(format!(
                "SJIT report {} download failed: HTTP {}",
                py_str(&job["id"]),
                r.status
            )));
        }
        let tail = url.rsplit('/').next().unwrap_or_default();
        let name = tail.split('?').next().unwrap_or_default();
        let name = if name.is_empty() {
            format!("Seller_Orders_Report_{}.csv", py_str(&job["id"]))
        } else {
            name.to_string()
        };
        Ok((name, r.body))
    }

    /// The account's style list CSV (Offers & Promo > Pricing > Generate Style List): today's finished one, else a
    /// new one. Read only.
    pub fn style_list(&self, wait_minutes: f64) -> Result<Vec<u8>> {
        let base = format!("{BASE}/pricing");
        let kind = "BulkDownloadSeller";
        let ask = |method: &str, path: &str, body: Option<Value>, query: &[(&str, &str)]| -> Result<wire::Resp> {
            let mut n = 0;
            let r = loop {
                n += 1;
                let mut c = self
                    .s
                    .request(method, &format!("{base}{path}"))
                    .headers(&headers())
                    .timeout(Duration::from_secs(300))
                    .query(query);
                if let Some(b) = &body {
                    c = c.json(b.clone());
                }
                let r = c.send()?;
                if r.status < 500 {
                    break r;
                }
                let e = format!("Myntra style list: HTTP {}", r.status);
                eprintln!("WARNING Myntra style list failed: {e} (attempt {n})");
                if n >= 4 {
                    return Err(PortalError::Failed(e));
                }
                self.pause(10.0 * n as f64);
            };
            if matches!(r.status, 401 | 403) {
                return Err(PortalError::SessionExpired(format!(
                    "portal answered HTTP {}: logged out",
                    r.status
                )));
            }
            if r.status != 200 {
                return Err(PortalError::Failed(format!("Myntra style list: HTTP {}", r.status)));
            }
            Ok(r)
        };
        let first = |r: wire::Resp| -> Result<Value> {
            let data = r.json().map_err(PortalError::Wire)?;
            Ok(data["data"]
                .as_array()
                .and_then(|l| l.first())
                .cloned()
                .unwrap_or(json!({})))
        };
        let mut job = first(ask(
            "POST",
            "/jobtracker/job/filterjobs",
            Some(json!({"pageIndex": 0, "pageSize": 1, "types": [kind]})),
            &[],
        )?)?;
        if !(truthy(&job["successFileName"]) && ts_date(&job["createdOn"], self.tz) == Some(self.today())) {
            job = first(ask(
                "GET",
                &format!("/triggerDownloadStyles/{STORE_ID}/{kind}"),
                None,
                &[],
            )?)?;
        }
        let until = self.elapsed() + wait_minutes * 60.0;
        while !(job["status"] == "COMPLETED" && truthy(&job["successFileName"])) {
            let st = &job["status"];
            if !truthy(&job["id"])
                || ["FAILED", "INTERRUPTED", "HALTED"].iter().any(|s| st == *s)
                || truthy(&job["errorFileName"])
            {
                return Err(PortalError::Failed(format!("Myntra style list: job {}", py_str(st))));
            }
            if self.elapsed() > until {
                return Err(PortalError::Failed(format!(
                    "Myntra style list not ready after {} minutes",
                    wait_minutes as i64
                )));
            }
            self.pause(10.0);
            let next = first(ask(
                "GET",
                &format!("/jobtracker/job/{}", py_str(&job["id"])),
                None,
                &[],
            )?)?;
            if truthy(&next) {
                job = next;
            }
        }
        let id = py_str(&job["id"]);
        let mut data = ask(
            "GET",
            "/jobtracker/download",
            None,
            &[("jobId", id.as_str()), ("fileType", "success-file")],
        )?
        .body;
        if data.starts_with(&[0x1f, 0x8b]) {
            let mut out = vec![];
            std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&data[..]), &mut out)
                .map_err(|e| PortalError::Failed(format!("Myntra style list: {e}")))?;
            data = out;
        }
        let top = &data[..data.len().min(500)];
        if !top.windows(8).any(|w| w == b"STYLE ID") || data.iter().filter(|b| **b == b'\n').count() < 2 {
            return Err(PortalError::Failed("Myntra style list: no styles in the file".into()));
        }
        Ok(data)
    }

    /// A job of that report for exactly start..end: an existing one, else a new request. `fresh`: always new.
    pub fn ensure(&self, report_id: i64, start: NaiveDate, end: NaiveDate, fresh: bool) -> Result<Value> {
        if !fresh && let Some(job) = exact_job(&self.jobs(100, 0)?, report_id, start, end, self.tz) {
            return Ok(job);
        }
        self.schedule(Some((start, end)), report_id, COOLDOWN_MINUTES)
    }

    /// (file name, CSV bytes) of the job once it is done.
    pub fn collect(&self, job: &Value, wait_minutes: f64, poll_seconds: f64) -> Result<Report> {
        let job = self.wait_job(job, self.time() + wait_minutes * 60.0, poll_seconds)?;
        self.download(&job)
    }

    /// collect(); when an existing job will not download, the same report is asked for again and collected.
    pub fn collect_or_regenerate(&self, job: &Value, wait_minutes: f64) -> Result<Report> {
        match self.collect(job, wait_minutes, 30.0) {
            Ok(r) => Ok(r),
            Err(e @ PortalError::SessionExpired(_)) => Err(e),
            Err(e) if e.never_sent() => Err(e),
            Err(e) => {
                let q = &job["queryParams"];
                let (Some(start), Some(end)) = (iso_date(&q["reportStartDate"]), iso_date(&q["reportEndDate"])) else {
                    return Err(e);
                };
                eprintln!(
                    "WARNING Report job {} not downloaded ({e}): asking for it again",
                    py_str(&job["id"])
                );
                let rid = job["reportId"].as_i64().filter(|r| *r != 0).unwrap_or(REPORT_ID);
                let new = self.schedule(Some((start, end)), rid, COOLDOWN_MINUTES)?;
                self.collect(&new, wait_minutes, 30.0)
            }
        }
    }

    /// Makes sure a report for `want` exists or is on its way: the new job, or None when nothing was needed.
    pub fn request(&self, want: &[NaiveDate]) -> Result<Option<Value>> {
        let (_, _, missing) = plan(&self.jobs(50, 0)?, want, self.tz);
        match (missing.first(), missing.last()) {
            (Some(a), Some(b)) => self.schedule(Some((*a, *b)), REPORT_ID, COOLDOWN_MINUTES).map(Some),
            _ => Ok(None),
        }
    }

    fn full_days(
        &self,
        job: &Value,
        file: &Report,
        stamps: &mut HashMap<String, Option<NaiveDateTime>>,
    ) -> BTreeSet<NaiveDate> {
        let text = String::from_utf8_lossy(&file.1);
        let stamp = data_stamp(text.strip_prefix('\u{feff}').unwrap_or(&text));
        stamps.insert(py_str(&job["id"]), stamp);
        let through = data_through(stamp, self.today());
        let wanted = job_range(job, REPORT_ID, self.tz).map_or_else(BTreeSet::new, |(a, b)| days(a, b));
        let full: BTreeSet<NaiveDate> = wanted
            .iter()
            .copied()
            .filter(|d| through.is_some_and(|t| *d <= t))
            .collect();
        if full != wanted {
            eprintln!(
                "WARNING SJIT report job {} holds data only up to {stamp:?}: {} not complete",
                py_str(&job["id"]),
                wanted
                    .difference(&full)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        full
    }

    /// (report files newest data first, days they hold in full) for `want` (Python `reports`). `ask` false:
    /// nothing is asked for; days no report covers first wait for the job the 9 AM batch asked for, then are left
    /// out of the days returned.
    pub fn reports(
        &self,
        want: &[NaiveDate],
        extra_from: Option<NaiveDate>,
        wait_minutes: f64,
        poll_seconds: f64,
        ask: bool,
    ) -> Result<(Vec<Report>, BTreeSet<NaiveDate>)> {
        let mut deadline = self.time() + wait_minutes * 60.0;
        let mut jobs = self.jobs(50, 0)?;
        let (mut done, mut running, mut missing) = plan(&jobs, want, self.tz);
        while !missing.is_empty() && !ask && running.is_empty() && self.time() < deadline {
            eprintln!(
                "INFO No report covers {} yet: waiting for the one the daily reports run asks for",
                missing[0]
            );
            self.pause(poll_seconds);
            jobs = self.jobs(50, 0)?;
            (done, running, missing) = plan(&jobs, want, self.tz);
        }
        let mut got: Vec<(Value, Report)> = vec![];
        let mut stamps: HashMap<String, Option<NaiveDateTime>> = HashMap::new();
        let mut covered: BTreeSet<NaiveDate> = BTreeSet::new();
        for job in &done {
            match self.download(job) {
                Ok(f) => {
                    covered.extend(self.full_days(job, &f, &mut stamps));
                    got.push((job.clone(), f));
                }
                Err(e) if e.never_sent() => return Err(e),
                Err(e) => eprintln!("WARNING Existing SJIT report not usable: {e}"),
            }
        }
        let waiting: BTreeSet<NaiveDate> = running
            .iter()
            .filter_map(|j| job_range(j, REPORT_ID, self.tz))
            .flat_map(|(a, b)| days(a, b))
            .collect();
        let missing: Vec<NaiveDate> = want
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|d| !covered.contains(d) && !waiting.contains(d))
            .collect();
        let asked = !missing.is_empty() && ask;
        if !missing.is_empty() && !ask {
            eprintln!(
                "WARNING No report from the 9 AM reports batch covers {}..{}: left out (nothing is asked for)",
                missing[0],
                missing[missing.len() - 1]
            );
        }
        if asked {
            running.push(self.schedule(
                Some((missing[0], missing[missing.len() - 1])),
                REPORT_ID,
                COOLDOWN_MINUTES,
            )?);
        }
        deadline = if !ask && !asked {
            deadline.max(self.time() + 60.0)
        } else {
            self.time() + wait_minutes * 60.0
        };
        for job in &running {
            let job = self.wait_job(job, deadline, poll_seconds)?;
            let f = self.download(&job)?;
            covered.extend(self.full_days(&job, &f, &mut stamps));
            got.push((job, f));
        }
        let missing: Vec<NaiveDate> = want
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|d| !covered.contains(d))
            .collect();
        if !missing.is_empty() && !asked && ask {
            // a report reused turned out to hold old or short data: one new request
            let new = self.schedule(
                Some((missing[0], missing[missing.len() - 1])),
                REPORT_ID,
                COOLDOWN_MINUTES,
            )?;
            let job = self.wait_job(&new, self.time() + wait_minutes * 60.0, poll_seconds)?;
            let f = self.download(&job)?;
            covered.extend(self.full_days(&job, &f, &mut stamps));
            got.push((job, f));
        }
        if let (Some(extra), Some(first)) = (extra_from, want.first())
            && extra < *first
        {
            let used: Vec<&Value> = got.iter().map(|(j, _)| &j["id"]).collect();
            let rest: Vec<Value> = jobs.iter().filter(|j| !used.contains(&&j["id"])).cloned().collect();
            let before = first.pred_opt().unwrap_or(*first);
            let older: Vec<NaiveDate> = days(extra, before)
                .into_iter()
                .filter(|d| !covered.contains(d))
                .collect();
            let mut extra_got = vec![];
            for job in plan(&rest, &older, self.tz).0 {
                match self.download(&job) {
                    Ok(f) => extra_got.push((job, f)),
                    Err(e) if e.never_sent() => return Err(e),
                    Err(e) => eprintln!("WARNING Older SJIT report skipped: {e}"),
                }
            }
            got.extend(extra_got);
        }
        // newest data first (not newest request: a report asked for early can hold older data)
        let key = |j: &Value| {
            (
                stamps
                    .get(&py_str(&j["id"]))
                    .copied()
                    .flatten()
                    .unwrap_or(NaiveDateTime::MIN),
                created_on(j),
            )
        };
        got.sort_by_key(|g| std::cmp::Reverse(key(&g.0)));
        Ok((got.into_iter().map(|(_, f)| f).collect(), covered))
    }

    // -------------------------------------------------------------------------------------- SPF claims

    /// Every SPF ticket of the account, any status; `since`: only tickets created from then (local time).
    pub fn spf_tickets(
        &self,
        model: &str,
        page_size: usize,
        tries: usize,
        since: Option<NaiveDateTime>,
    ) -> Result<Vec<Value>> {
        let mut out = vec![];
        let mut page = 0usize;
        loop {
            let mut params: Vec<(String, String)> = vec![
                ("fetchAccio".into(), "true".into()),
                ("modelType".into(), model.into()),
                ("page".into(), page.to_string()),
                ("pageSize".into(), page_size.to_string()),
            ];
            params.extend(SPF_STATUSES.iter().map(|s| ("status".to_string(), (*s).to_string())));
            if let Some(since) = since {
                let end = self.now() + chrono::Duration::days(1);
                params.push(("startDate".into(), since.format("%Y-%m-%d %H:%M:%S").to_string()));
                params.push(("endDate".into(), end.format("%Y-%m-%d 23:59:59").to_string()));
            }
            let data = self.retry(
                &format!("SPF tickets page {page}"),
                &|_| tries,
                &|n| 15.0 * n as f64,
                &|_| true,
                &mut || {
                    let p = params.clone();
                    self.call("GET", &format!("{SPF_API}/v2/getTickets"), None, &move |c| {
                        c.query_owned(p.clone())
                    })
                },
            )?;
            let rows = data["data"].as_array().cloned().unwrap_or_default();
            let fields: &[(&str, Kind)] = if model == "SJIT" {
                &[
                    ("ticketId", Kind::Int),
                    ("factCoreId", Kind::OptStr),
                    ("orderLineId", Kind::OptInt),
                    ("orderId", Kind::OptInt),
                    ("issueCategory", Kind::OptStr),
                    ("status", Kind::OptStr),
                    ("createdOn", Kind::OptStr),
                    ("lastModifiedOn", Kind::OptStr),
                ]
            } else {
                &[
                    ("ticketId", Kind::Int),
                    ("orderLineId", Kind::Int),
                    ("orderId", Kind::Int),
                    ("issueCategory", Kind::Str),
                    ("status", Kind::Str),
                    ("createdOn", Kind::Str),
                    ("lastModifiedOn", Kind::Str),
                    ("returnId", Kind::OptInt),
                ]
            };
            check_shape(&rows, fields, &format!("Myntra {model} SPF ticket"), "ticketId").map_err(changed)?;
            let n = rows.len();
            out.extend(rows);
            if last_page(n, out.len(), &data["status"]["totalCount"], page_size) {
                return Ok(out);
            }
            page += 1;
        }
    }

    /// One claim as its portal page shows it.
    pub fn spf_claim(&self, ticket_id: &str) -> Result<Value> {
        let data = self.get(
            &format!("{SPF_API}/v2/fetchClaimByTicketId"),
            &[("id", ticket_id), ("fetchAccio", "true")],
        )?;
        let Some(claim) = data["data"].as_array().and_then(|l| l.first()).cloned() else {
            return Ok(json!({}));
        };
        check_shape(
            std::slice::from_ref(&claim),
            &[
                ("status", Kind::Str),
                ("orderId", Kind::Int),
                ("eligibleForTagLoop", Kind::OptBool),
                ("description", Kind::OptStr),
                ("grnDate", Kind::OptStr),
                ("validationReason", Kind::OptStr),
                ("history", Kind::OptStr),
                ("fwTicketId", Kind::OptInt),
                ("returnId", Kind::OptInt),
                ("utr", Kind::OptStr),
                ("compensationAmount", Kind::OptFloat),
                ("paymentInitiatedOn", Kind::OptStr),
                ("returnDeliveredDate", Kind::OptStr),
            ],
            "Myntra SPF claim",
            "ticketId",
        )
        .map_err(changed)?;
        Ok(claim)
    }

    /// The Seller Support replies of a claim's fwTicketId, newest first.
    pub fn spf_comments(&self, fw_ticket_id: &str) -> Result<Vec<Value>> {
        let data = self.get(&format!("{SPF_API}/getComments"), &[("fwTicketId", fw_ticket_id)])?;
        Ok(data["data"].as_array().cloned().unwrap_or_default())
    }

    fn refused(data: &Value, what: &str) -> Result<()> {
        let st = &data["status"];
        if truthy(st) && !(st["statusType"].is_null() || st["statusType"] == "SUCCESS") {
            return Err(PortalError::Failed(format!(
                "Myntra refused the {what}: {}",
                py_str(&st["statusMessage"])
            )));
        }
        Ok(())
    }

    /// The body the portal's Edit screen sends to answer a claim waiting on us (Python `spf_reply`).
    pub fn reply_body(claim: &Value, comment: &str) -> Value {
        let mut meta: Map<String, Value> = match &claim["meta"] {
            Value::String(t) => serde_json::from_str::<Value>(t)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default(),
            Value::Object(o) => o.clone(),
            _ => Map::new(),
        };
        for (key, src) in [
            ("returnTrackingId", "returnTrackingId"),
            ("tagLoopId", "tagLoopId"),
            ("finalAmount", "finalAmount"),
            ("isOCRVerified", "ocrVerified"),
        ] {
            if !claim[src].is_null() {
                meta.insert(key.into(), claim[src].clone());
            }
        }
        if !claim["eligibleForTagLoop"].is_null() {
            meta.insert(
                "isEligibleForTagLoop".into(),
                json!(py_str(&claim["eligibleForTagLoop"])),
            );
        }
        let proofs = |one: &str, many: &str| -> Vec<Value> {
            let v = if claim[many].is_null() {
                &claim[one]
            } else {
                &claim[many]
            };
            let items: Vec<String> = match v {
                Value::Array(l) => l.iter().filter(|x| truthy(x)).map(py_str).collect(),
                v if truthy(v) => py_str(v).split(',').map(String::from).collect(),
                _ => vec![],
            };
            items
                .iter()
                .map(|x| x.trim())
                .filter(|x| !x.is_empty())
                .map(|x| json!(x))
                .collect()
        };
        let video = proofs("videoProofUrl", "videoProofUrls");
        let mut body: Map<String, Value> = claim
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "styleInfo" | "sellerId"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let delivered = if truthy(&claim["returnDeliveredDate"]) {
            claim["returnDeliveredDate"].clone()
        } else {
            claim["lmdoLastModifiedOn"].clone()
        };
        let ocr = py_str(meta.get("isOCRVerified").unwrap_or(&Value::Null)).to_lowercase() == "true";
        body.insert("lmdoLastModifiedOn".into(), delivered);
        body.insert("meta".into(), Value::Object(meta));
        body.insert("isOCRVerified".into(), json!(ocr));
        body.insert("status".into(), json!("OPEN"));
        body.insert("replyComment".into(), json!(head(comment, 300)));
        body.insert("attachments".into(), json!([]));
        body.insert(
            "shippingLabelProofUrl".into(),
            Value::Array(proofs("shippingLabelProofUrl", "shippingLabelProofUrls")),
        );
        body.insert(
            "productProofUrl".into(),
            Value::Array(proofs("productProofUrl", "productProofUrls")),
        );
        body.insert("videoProofUrl".into(), video.first().cloned().unwrap_or(Value::Null));
        Value::Object(body)
    }

    /// Answers a claim waiting on us (AWAITING_SELLER_RESPONSE), as the portal's Edit screen does.
    pub fn spf_reply(&self, claim: &Value, comment: &str) -> Result<()> {
        let data = self.send_json(
            "PUT",
            &format!("{SPF_API}/updateClaim"),
            None,
            Self::reply_body(claim, comment),
        )?;
        Self::refused(&data, "reply")
    }

    /// Opens a dispute on a rejected claim, as the portal's Open Dispute box does.
    pub fn spf_dispute(&self, claim: &Value, comment: &str, reason: &str) -> Result<()> {
        let mut body = Map::new();
        for k in [
            "ticketId",
            "orderId",
            "returnId",
            "trackingId",
            "skuId",
            "styleId",
            "issueCategory",
        ] {
            body.insert(k.into(), claim[k].clone());
        }
        let desc = if truthy(&claim["description"]) {
            py_str(&claim["description"])
        } else {
            String::new()
        };
        body.insert("description".into(), json!(format!("{desc},{comment}")));
        body.insert("returnReason".into(), json!(reason));
        body.insert("attachments".into(), json!([]));
        let data = self.send_json("POST", &format!("{SPF_API}/createFwTicket"), None, Value::Object(body))?;
        Self::refused(&data, "dispute")
    }

    /// One SJIT / FBM item as the SJIT claim tool's search shows it; empty when the portal knows no such item.
    pub fn spf_sjit_item(&self, fact_core_id: &str) -> Result<Value> {
        let data = self.get(
            &format!("{SPF_API}/fetchNewClaimSJIT"),
            &[("factCoreId", fact_core_id), ("fetchAccio", "true")],
        )?;
        Ok(match &data["data"] {
            Value::Array(l) => l.first().cloned().unwrap_or(json!({})),
            d if truthy(d) => d.clone(),
            _ => json!({}),
        })
    }

    /// The bulk claim file: one column (PPMP: OrderId; SJIT: FactCoreId), a number where the id is all digits.
    pub fn bulk_claim_xlsx(ids: &[Value], model: &str) -> Result<Vec<u8>> {
        let column = match model {
            "PPMP" => "OrderId",
            "SJIT" => "FactCoreId",
            other => return Err(PortalError::Value(format!("no bulk claim column for {other}"))),
        };
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        let bad = |e: rust_xlsxwriter::XlsxError| PortalError::Failed(format!("bulk claim file: {e}"));
        ws.write_string(0, 0, column).map_err(bad)?;
        for (row, id) in (1u32..).zip(ids) {
            let text = py_str(id);
            match text.parse::<u64>() {
                Ok(n) if text.chars().all(|c| c.is_ascii_digit()) => ws.write_number(row, 0, n as f64).map_err(bad)?,
                _ => ws.write_string(row, 0, &text).map_err(bad)?,
            };
        }
        wb.save_to_buffer().map_err(bad)
    }

    /// One bulk claim, as the portal's bulk upload does it: the file is put on the claims blob store, then
    /// createRnrBulkTickets is called with its link. Returns the job id.
    pub fn spf_bulk_claim(
        &self,
        ids: &[Value],
        category: &str,
        description: &str,
        model: &str,
        seller: Option<i64>,
    ) -> Result<i64> {
        if ids.is_empty() || ids.len() > SPF_BULK_MAX {
            return Err(PortalError::Value(format!(
                "a bulk claim takes 1 to {SPF_BULK_MAX} order lines, not {}",
                ids.len()
            )));
        }
        let file = Self::bulk_claim_xlsx(ids, model)?;
        self.spf_bulk_claim_file(&file, ids.len(), category, description, model, seller)
    }

    /// spf_bulk_claim with its file already made.
    pub fn spf_bulk_claim_file(
        &self,
        file: &[u8],
        lines: usize,
        category: &str,
        description: &str,
        model: &str,
        seller: Option<i64>,
    ) -> Result<i64> {
        let seller = match seller.filter(|s| *s != 0) {
            Some(s) => s,
            None => self.partner_id()?.unwrap_or(0),
        };
        let name = format!("{seller}_{}", (self.time() * 1000.0) as i64);
        let data = self.get(
            &format!("{BASE}/file-manager/getUploadToken/spfJob"),
            &[("fileNames", name.as_str())],
        )?;
        let token = &data[name.as_str()];
        let (Some(sas), Some(path)) = (
            token["sasUrl"].as_str().filter(|t| !t.is_empty()),
            token["fileNameWithPath"].as_str().filter(|t| !t.is_empty()),
        ) else {
            return Err(PortalError::Failed(
                "Myntra SPF upload token missing from the portal's answer".into(),
            ));
        };
        self.put_blob(sas, file, "Myntra SPF claim file upload failed")?;
        let data = self.send_json(
            "POST",
            &format!("{SPF_API}/createRnrBulkTickets"),
            None,
            json!({"fileUrl": format!("{SPF_BLOB}/{path}"), "description": description,
                   "issueCategory": category, "modelType": model}),
        )?;
        let Some(job) = py_int(&data["jobId"]).filter(|_| truthy(&data["jobId"])) else {
            return Err(PortalError::Failed(format!(
                "Myntra SPF bulk claim not accepted: {}",
                head(&py_repr(&data), 200)
            )));
        };
        eprintln!("INFO SPF bulk claim {category}: {lines} order lines, job {job}");
        Ok(job)
    }

    fn put_blob(&self, sas: &str, data: &[u8], what: &str) -> Result<()> {
        let r = self
            .s
            .request("PUT", sas)
            .header("x-ms-blob-type", "BlockBlob")
            .header("content-type", XLSX)
            .raw(data.to_vec())
            .timeout(self.timeout)
            .send()?;
        if !matches!(r.status, 200 | 201) {
            return Err(PortalError::Failed(format!("{what}: HTTP {}", r.status)));
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------- colour grouping

    /// One style-grouping upload (Catalog > Style Grouping): the xlsx is put on the CMS blob store, then
    /// bulk-upload/submit is called with its link. Returns the job id.
    pub fn style_grouping_submit(&self, name: &str, xlsx: &[u8], comments: &str) -> Result<i64> {
        let data = self.get(
            &format!("{BASE}/file-manager/getUploadToken/cms"),
            &[("fileNames", name)],
        )?;
        let Some(sas) = data[name]["sasUrl"].as_str().filter(|t| !t.is_empty()) else {
            return Err(PortalError::Failed(
                "Myntra grouping upload token missing from the portal's answer".into(),
            ));
        };
        self.put_blob(sas, xlsx, "Myntra grouping file upload failed")?;
        let url = sas.split('?').next().unwrap_or_default();
        let last = url.rsplit('/').next().unwrap_or_default();
        let decoded = percent_encoding::percent_decode_str(last)
            .decode_utf8_lossy()
            .to_string();
        let file_name = decoded.rsplit('/').next().unwrap_or_default();
        let data = self.send_json(
            "POST",
            &format!("{BASE}/diy-cataloguing/style-grouping/bulk-upload/submit"),
            None,
            json!({"urlEntry": {"fileName": file_name, "url": url},
                   "listingEntry": {"listingComments": comments, "listingStatus": "A"}}),
        )?;
        let Some(id) = py_int(&data["id"]).filter(|_| truthy(&data["id"])) else {
            return Err(PortalError::Failed(format!(
                "Myntra grouping upload not accepted: {}",
                head(&py_repr(&data), 200)
            )));
        };
        Ok(id)
    }

    /// The style-grouping upload jobs, newest first.
    pub fn style_grouping_jobs(&self, size: usize, page: usize) -> Result<Vec<Value>> {
        let data = self.send_json(
            "POST",
            &format!("{BASE}/diy-cataloguing/style-grouping/find/entries"),
            Some(true),
            json!({"pageNo": page, "pageSize": size, "sortOrder": "desc", "sortBy": "id"}),
        )?;
        Ok(data["data"].as_array().cloned().unwrap_or_default())
    }

    /// Download link of a job's result report.
    pub fn style_grouping_report(&self, job_id: i64) -> Result<String> {
        let data = self.send_json(
            "POST",
            &format!("{BASE}/diy-cataloguing/style-grouping/export/report"),
            Some(true),
            json!({"id": [job_id]}),
        )?;
        Ok(if truthy(&data["fileDownloadPath"]) {
            py_str(&data["fileDownloadPath"])
        } else {
            String::new()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_claim_file_has_its_column() {
        let file = MyntraPortal::bulk_claim_xlsx(&[json!(111), json!("A-2")], "PPMP").expect("xlsx");
        assert!(file.starts_with(b"PK"));
        assert!(MyntraPortal::bulk_claim_xlsx(&[json!(1)], "OTHER").is_err());
    }

    #[test]
    fn a_zipped_report_gives_its_first_csv() {
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, body) in [
            ("readme.txt", "x"),
            ("Seller_Orders_Report.CSV", "a,b\n1,2\n"),
            ("b.csv", "z"),
        ] {
            out.start_file(name, opts).expect("start");
            std::io::Write::write_all(&mut out, body.as_bytes()).expect("write");
        }
        let blob = out.finish().expect("zip").into_inner();
        assert_eq!(report_csv(&blob).expect("csv"), b"a,b\n1,2\n");
        assert_eq!(report_csv(b"a,b\n").expect("plain"), b"a,b\n");
        // an xlsx is a zip without a CSV: Python's StopIteration, an empty text
        let xlsx = MyntraPortal::bulk_claim_xlsx(&[json!(1)], "PPMP").expect("xlsx");
        assert_eq!(report_csv(&xlsx).expect_err("no csv").to_string(), "");
        assert_eq!(
            report_csv(b"PK not a zip").expect_err("bad").to_string(),
            "File is not a zip file"
        );
    }
}
