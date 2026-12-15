//! AJIO Seller Central (Python: `ultron.workings.portals.ajio.AjioClient`): the Reliance seller login, the RTV,
//! credit note and order report downloads, listings, the inventory export, tickets (list, detail, comment,
//! attachment, SPF and general tickets) and return orders.
//!
//! It runs on a [`wire::Session`]: on the live wire only with `ULTRON_RUST_LIVE=1` (off by default; Python stays
//! production), and on a replay of the Python client's own calls as a dry run (tests/wire_parity.rs).
//!
//! Requests are tried as Python tries them: three tries, waiting 3 and 6 s. A safe request (a GET, or a report
//! download sent as a POST) is tried again on a 5xx or a network failure and the last 5xx answer is returned. A
//! request that changes something (a ticket, a comment, an attachment) is sent again only when it never reached
//! AJIO; after a 5xx or a lost answer it fails with [`AjioError::Unsure`] and the portal is read instead, so
//! nothing is made twice.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, TimeDelta, Utc};
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::wire::{self, Part, Resp, Session, Wire};

pub const BASE: &str = "https://seller.ajio.com";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      Chrome/141.0.0.0 Safari/537.36";
pub const ASSIGNMENT_GROUP: &str = "Primary_B2C";
pub const PICKUP_NOT_DONE: &str = "PICKUP NOT DONE / SHIPMENT NOT SCANNING";

fn ist() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 1800).unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC"))
}

#[derive(Debug, thiserror::Error)]
pub enum AjioError {
    #[error("{0}")]
    Failed(String),
    /// A request that changes something failed after it may have reached AJIO: never sent again blindly.
    #[error("{0}")]
    Unsure(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, AjioError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(AjioError::Failed(msg.into()))
}

/// The seller's own AJIO ids (settings, never in the repo): AJIO_POB_IDS, AJIO_STORE_NAMES, AJIO_SAP_ID,
/// AJIO_CONTACT_NO.
#[derive(Clone, Debug, Default)]
pub struct AjioIds {
    /// the first is the main one (its tickets, the forms)
    pub pob_ids: Vec<String>,
    /// POB id -> store name as the Help Center shows it
    pub store_names: BTreeMap<String, String>,
    pub sap_id: String,
    pub contact_no: String,
}

impl AjioIds {
    pub fn from_env() -> anyhow::Result<Self> {
        use ultron_core::config::required;
        let pairs = required("AJIO_STORE_NAMES")?;
        Ok(Self {
            pob_ids: required("AJIO_POB_IDS")?
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            store_names: pairs
                .split(',')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect(),
            sap_id: required("AJIO_SAP_ID")?,
            contact_no: required("AJIO_CONTACT_NO")?,
        })
    }
    pub fn main_pob(&self) -> &str {
        self.pob_ids.first().map(String::as_str).unwrap_or_default()
    }
    pub fn store_name(&self, pob_id: &str) -> String {
        self.store_names.get(pob_id).cloned().unwrap_or_default()
    }
}

pub struct AjioClient {
    pub s: Session,
    pub ids: AjioIds,
    username: String,
    password: String,
    pub timeout: Duration,
    pub seller_id: String,
}

/// One request of [`AjioClient::req`].
struct Ask<'a> {
    method: &'a str,
    path: String,
    safe: Option<bool>,
    headers: Vec<(&'a str, String)>,
    query: Vec<(String, String)>,
    body: Option<Body>,
}

enum Body {
    Raw(String),
    Json(Value),
    File(Part),
}

impl<'a> Ask<'a> {
    fn new(method: &'a str, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            safe: None,
            headers: vec![],
            query: vec![],
            body: None,
        }
    }
    fn headers(mut self, h: Vec<(&'a str, String)>) -> Self {
        self.headers = h;
        self
    }
    fn query(mut self, q: Vec<(&str, String)>) -> Self {
        self.query = q.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        self
    }
}

fn text(r: &Resp, n: usize) -> String {
    r.text().chars().take(n).collect()
}

fn json_of(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

fn s(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Python's `check_rows`: each row has the fields the portal has always sent, else the portal changed.
fn check_rows(rows: &[Value], fields: &[&str], what: &str, key: &str) -> Result<()> {
    for row in rows {
        let missing: Vec<&str> = fields
            .iter()
            .copied()
            .filter(|f| !row.get(*f).is_some_and(Value::is_string))
            .collect();
        if !missing.is_empty() {
            let name: String = s(row.get(key).unwrap_or(&Value::Null)).chars().take(30).collect();
            let list = missing
                .iter()
                .map(|f| format!("{f} (missing)"))
                .collect::<Vec<_>>()
                .join(", ");
            return fail(format!("{what} {name} came in another shape: {list}"));
        }
    }
    Ok(())
}

impl AjioClient {
    pub fn new(wire: Arc<dyn Wire>, username: &str, password: &str, ids: AjioIds) -> Self {
        let timeout = Duration::from_secs(120);
        let s = Session::new(wire, timeout);
        s.set_header("user-agent", UA);
        s.set_header("accept-language", "en-US,en;q=0.9");
        s.set_header(
            "accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        );
        Self {
            s,
            ids,
            username: username.into(),
            password: password.into(),
            timeout,
            seller_id: String::new(),
        }
    }

    /// The live client: refuses every send unless `ULTRON_RUST_LIVE=1`.
    pub fn live(username: &str, password: &str) -> anyhow::Result<Self> {
        Ok(Self::new(
            Arc::new(wire::Live::new()?),
            username,
            password,
            AjioIds::from_env()?,
        ))
    }

    // ------------------------------------------------------------ auth
    pub fn login(&mut self) -> Result<()> {
        let attempts = 3;
        for attempt in 1..=attempts {
            match self.login_once() {
                Ok(()) => return Ok(()),
                Err(e) if attempt < attempts && !matches!(&e, AjioError::Wire(w) if !wire::may_resend(w, true)) => {
                    eprintln!("AJIO login attempt {attempt} failed: {e} - retrying");
                    self.s.clear_cookies();
                    self.s.sleep(Duration::from_secs(5 * attempt));
                }
                Err(e) => return Err(e),
            }
        }
        fail("AJIO login failed")
    }

    fn login_once(&mut self) -> Result<()> {
        let t = self.timeout;
        self.s.get(&format!("{BASE}/vmsui/")).timeout(t).send()?;
        let r = self
            .s
            .get(&format!(
                "{BASE}/malekith/auth/login?returnTo=https%3A%2F%2Fseller.ajio.com%2Fvmsui%2F"
            ))
            .timeout(t)
            .send()?;
        let page = r.text();
        let form_re = Regex::new(r#"(?s)<form id="loginForm".*?</form>"#).map_err(anyhow::Error::from)?;
        let Some(form) = form_re.find(&page) else {
            return fail(format!(
                "AJIO login page not found (landed on {})",
                r.url.split('?').next().unwrap_or_default()
            ));
        };
        let form = form.as_str();
        let action_re = Regex::new(r#"action="([^"]+)""#).map_err(anyhow::Error::from)?;
        let action = action_re
            .captures(form)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or_default();
        let action = wire::join(&r.url, action);
        let hidden_re =
            Regex::new(r#"<input type="hidden" name="([^"]+)"\s+value="([^"]*)""#).map_err(anyhow::Error::from)?;
        // dict(...).update(username=, password=): a repeated name keeps its first place and its last value
        let mut data: Vec<(String, String)> = vec![];
        let mut put = |k: &str, v: &str| match data.iter_mut().find(|(n, _)| n == k) {
            Some(p) => p.1 = v.to_string(),
            None => data.push((k.to_string(), v.to_string())),
        };
        for c in hidden_re.captures_iter(form) {
            put(&c[1], &c[2]);
        }
        put("username", &self.username.clone());
        put("password", &self.password.clone());
        // redirects by hand: following them would carry the Reliance Origin on to the AJIO callback (HTTP 500)
        let r2 = self
            .s
            .post(&action)
            .form_owned(data)
            .timeout(t)
            .follow_redirects(false)
            .header("referer", &r.url)
            .header("origin", "https://sellers.relianceretail.com")
            .send()?;
        let callback = r2.header("location").unwrap_or_default().to_string();
        if !matches!(r2.status, 301..=303) || !callback.contains("seller.ajio.com") {
            let strip = Regex::new(r"(?s)<script.*?</script>|<[^>]+>").map_err(anyhow::Error::from)?;
            let spaces = Regex::new(r"\s+").map_err(anyhow::Error::from)?;
            let txt = spaces.replace_all(&strip.replace_all(&r2.text(), " "), " ").to_string();
            return fail(format!(
                "AJIO login rejected: {}",
                txt.chars().take(200).collect::<String>()
            ));
        }
        let r3 = self
            .s
            .get(&callback)
            .timeout(t)
            .follow_redirects(false)
            .header("referer", "https://sellers.relianceretail.com/")
            .send()?;
        if r3.status >= 400 {
            return fail(format!("AJIO login callback answered HTTP {}", r3.status));
        }
        self.s
            .get(&format!("{BASE}/vmsui/?_uap_callback=1"))
            .timeout(t)
            .send()?;
        let me = json_of(
            &self
                .s
                .get(&format!("{BASE}/malekith/auth/me"))
                .timeout(t)
                .header("x-tenant", "AJIO")
                .header("accept", "application/json")
                .send()?,
        );
        if me.get("authenticated").and_then(Value::as_bool) != Some(true) {
            return fail("AJIO login did not create a session (auth/me says not authenticated)");
        }
        self.seller_id = s(&me["data"]["id"]);
        eprintln!("Logged in to AJIO Seller Central");
        Ok(())
    }

    fn castellan(&self) -> Vec<(&'static str, String)> {
        vec![
            ("accept", "application/json, text/plain, */*".into()),
            ("x-tenant", "AJIO".into()),
            ("x-tenant-id", "AJIO".into()),
            ("x-seller-id", self.seller_id.clone()),
        ]
    }

    fn json_head() -> Vec<(&'static str, String)> {
        vec![
            ("accept", "application/json, text/plain, */*".into()),
            ("x-tenant", "AJIO".into()),
        ]
    }

    /// Python's `_req`: three tries, waits 3, 6 s (see the module doc).
    fn req(&self, ask: Ask<'_>) -> Result<Resp> {
        let safe = ask.safe.unwrap_or(matches!(ask.method, "GET" | "HEAD" | "OPTIONS"));
        let what = format!("{} {}", ask.method, ask.path.chars().take(80).collect::<String>());
        let tries = 3;
        for n in 1..=tries {
            let mut call = self
                .s
                .request(ask.method, &format!("{BASE}{}", ask.path))
                .timeout(self.timeout);
            if !ask.query.is_empty() {
                call = call.query_owned(ask.query.clone());
            }
            for (k, v) in &ask.headers {
                call = call.header(k, v);
            }
            call = match &ask.body {
                None => call,
                Some(Body::Raw(t)) => call.raw(t.as_bytes().to_vec()),
                Some(Body::Json(v)) => call.json(v.clone()),
                Some(Body::File(p)) => call.multipart(vec![p.clone()]),
            };
            match call.send() {
                Ok(r) if r.status >= 500 => {
                    if !safe {
                        return Err(AjioError::Unsure(format!(
                            "{what}: HTTP {}; AJIO may have done it, not sent again",
                            r.status
                        )));
                    }
                    if n == tries {
                        return Ok(r);
                    }
                    eprintln!("{what} failed: HTTP {} (attempt {n})", r.status);
                }
                Ok(r) => return Ok(r),
                Err(e) => {
                    let again = wire::may_resend(&e, safe);
                    if !again || n == tries {
                        if safe || wire::never_sent(&e) {
                            return Err(e.into());
                        }
                        return Err(AjioError::Unsure(format!(
                            "{what}: {e}; AJIO may have done it, not sent again"
                        )));
                    }
                    eprintln!("{what} failed: {e} (attempt {n})");
                }
            }
            self.s.sleep(Duration::from_secs(3 * n));
        }
        fail(format!("{what}: no answer"))
    }

    // ------------------------------------------------------------ reports
    fn report(&self, kind: &str, name: &str, start: NaiveDate, end: NaiveDate) -> Result<Vec<u8>> {
        let mut ask = Ask::new(
            "POST",
            format!("/malekith/vision/v1/dropship/{kind}/report/download?from={start}&to={end}"),
        )
        .headers(vec![
            ("accept", "application/json, text/plain, */*".into()),
            ("x-tenant", "AJIO".into()),
            ("x-pob-id", self.ids.main_pob().into()),
            ("businessmodel", "B2C".into()),
            ("content-type", "application/x-www-form-urlencoded".into()),
        ]);
        ask.safe = Some(true);
        ask.body = Some(Body::Raw(format!("pobIds={}", self.ids.pob_ids.join("%2C"))));
        let r = self.req(ask)?;
        if r.status == 404 && r.text().contains("No records found") {
            return Ok(vec![]);
        }
        if r.status != 200 || !r.header("content-type").unwrap_or_default().contains("spreadsheet") {
            return fail(format!("{name} download failed: HTTP {} {}", r.status, text(&r, 200)));
        }
        Ok(r.body)
    }

    /// The Dropship RTV report (xlsx) for both POBs, by return created date (at most 31 days); empty when none.
    pub fn rtv_report(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<u8>> {
        self.report("rtv", "RTV report", start, end)
    }

    /// (from, to, xlsx) per window of `days`; a window with nothing is left out.
    fn windows(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        days: i64,
        one: impl Fn(NaiveDate, NaiveDate) -> Result<Vec<u8>>,
    ) -> Result<Vec<(NaiveDate, NaiveDate, Vec<u8>)>> {
        let mut out = vec![];
        let mut cursor = start;
        while cursor <= end {
            let stop = (cursor + TimeDelta::days(days - 1)).min(end);
            let blob = one(cursor, stop)?;
            if !blob.is_empty() {
                out.push((cursor, stop, blob));
            }
            cursor = stop + TimeDelta::days(1);
        }
        Ok(out)
    }

    pub fn rtv_reports(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        days: i64,
    ) -> Result<Vec<(NaiveDate, NaiveDate, Vec<u8>)>> {
        self.windows(start, end, days, |a, b| self.rtv_report(a, b))
    }

    /// The Dropship Credit Note Report (xlsx), by forward invoice date; empty when none.
    pub fn credit_note_report(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<u8>> {
        self.report("credit_note", "Credit note report", start, end)
    }

    pub fn credit_note_reports(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        days: i64,
    ) -> Result<Vec<(NaiveDate, NaiveDate, Vec<u8>)>> {
        self.windows(start, end, days, |a, b| self.credit_note_report(a, b))
    }

    /// The Dropship order report (xlsx); empty for a window with no orders.
    pub fn order_report_or_empty(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<u8>> {
        self.report("order", "Order report", start, end)
    }

    pub fn order_report(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<u8>> {
        let data = self.order_report_or_empty(start, end)?;
        if data.is_empty() {
            return fail(format!("Order report {start} to {end}: no orders in it"));
        }
        Ok(data)
    }

    // ------------------------------------------------------------ listings
    /// Every B2C listing (one per size) as the Inventory page reads it; fails unless every listing was read.
    pub fn listings(&self, status: &str, size: usize) -> Result<Vec<Value>> {
        let mut rows: BTreeMap<String, Value> = BTreeMap::new();
        let mut order: Vec<String> = vec![];
        let mut total: Option<u64> = None;
        for _ in 0..3 {
            let mut page = 0;
            loop {
                let ask = Ask::new("GET", "/malekith/api/inventory/AJIO")
                    .headers(Self::json_head())
                    .query(vec![
                        ("sellerId", self.seller_id.clone()),
                        ("page", page.to_string()),
                        ("size", size.to_string()),
                        ("sapId", self.ids.sap_id.clone()),
                        ("pobId", self.ids.pob_ids.join(",")),
                        ("businessModel", "B2C".into()),
                        ("productType", "STYLE".into()),
                        ("status", status.into()),
                    ]);
                let r = self.req(ask)?;
                if r.status != 200 {
                    return fail(format!("AJIO listings: HTTP {} {}", r.status, text(&r, 200)));
                }
                let j = json_of(&r);
                let result = j.get("result").cloned().unwrap_or(Value::Null);
                let got = result
                    .get("content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some(t) = result.get("totalElements").and_then(Value::as_u64) {
                    total = Some(t);
                }
                for x in got.iter() {
                    let key = s(&x["jioCode"]);
                    if !rows.contains_key(&key) {
                        order.push(key.clone());
                    }
                    rows.insert(key, x.clone());
                }
                page += 1;
                if got.is_empty() || result.get("last").and_then(Value::as_bool) == Some(true) {
                    break;
                }
            }
            if total.is_some_and(|t| rows.len() as u64 >= t) {
                break;
            }
        }
        let read = rows.len() as u64;
        if rows.is_empty() || Some(read) != total {
            let t = total.map_or("None".into(), |t| t.to_string());
            return fail(format!("AJIO listings: read {read} of {t}"));
        }
        eprintln!("AJIO {status} listings: {read}");
        Ok(order.into_iter().filter_map(|k| rows.remove(&k)).collect())
    }

    /// {brand id: the portal's own inventory Excel of its active listings}: an export asked for within the hour
    /// is taken, else one is asked for, then all are waited for (polling every 10 s, at most `wait_minutes`).
    pub fn inventory_exports(
        &self,
        brands: &[(String, String)],
        wait_minutes: f64,
    ) -> Result<BTreeMap<String, Vec<u8>>> {
        let batch = |method: &str, path: &str, query: Vec<(&str, String)>, body: Option<Value>| -> Result<Value> {
            let mut ask = Ask::new(method, format!("/malekith/schmidt/v1/batch{path}"))
                .headers(Self::json_head())
                .query(query);
            ask.body = body.map(Body::Json);
            let r = self.req(ask)?;
            if !matches!(r.status, 200 | 201) {
                return fail(format!("AJIO inventory export: HTTP {} {}", r.status, text(&r, 120)));
            }
            Ok(json_of(&r).get("result").cloned().unwrap_or(Value::Null))
        };
        let jobs = || -> Result<Vec<Value>> {
            let q = vec![
                ("identifier1", self.seller_id.clone()),
                ("page", "0".into()),
                ("size", "20".into()),
                ("sort", "asc".into()),
                ("batchType", "SID".into()),
            ];
            Ok(batch("GET", "", q, None)?
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default())
        };
        let name_of = |id: &str| {
            brands
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, n)| n.clone())
                .unwrap_or_default()
        };
        let wanted = |id: &str| json!({"brandId": id, "brand": name_of(id), "ean": "", "catalogueStatus": "", "status": "ACTIVE", "brickId": ""});
        let since = (Utc::now().with_timezone(&ist()) - TimeDelta::hours(1))
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string();
        let recent: Vec<Value> = jobs()?
            .into_iter()
            .filter(|j| {
                s(&j["createdDate"]) >= since
                    && matches!(j["status"].as_str(), Some("INITIALIZED" | "PROCESSING" | "COMPLETED"))
            })
            .collect();
        let mut ids: Vec<(String, String)> = vec![]; // job id -> brand id
        for (brand_id, _) in brands {
            let same = recent
                .iter()
                .filter(|j| j["batchInputs"]["stringInputMap"] == wanted(brand_id))
                .max_by(|a, b| s(&a["createdDate"]).cmp(&s(&b["createdDate"])));
            let job = match same {
                Some(j) => j.clone(),
                None => batch(
                    "POST",
                    "/create-n-initiate",
                    vec![],
                    Some(
                        json!({"identifier1": self.seller_id, "identifier2": "", "batchType": "SID",
                                "batchInputs": {"fileInputs": [], "stringInputMap": wanted(brand_id)}}),
                    ),
                )?,
            };
            ids.push((s(&job["id"]), brand_id.clone()));
        }
        let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut waited = 0.0;
        loop {
            for job in jobs()? {
                let Some((_, brand_id)) = ids.iter().find(|(i, _)| *i == s(&job["id"])) else {
                    continue;
                };
                let status = s(&job["status"]);
                if out.contains_key(brand_id) || matches!(status.as_str(), "INITIALIZED" | "PROCESSING") {
                    continue;
                }
                let file = s(&job["result"]["success"]["resourceId"]);
                if status != "COMPLETED" || file.is_empty() {
                    return fail(format!("AJIO inventory export {}: {status}", name_of(brand_id)));
                }
                let r = self.req(
                    Ask::new("GET", format!("/malekith/lockjaw/v1/resources/{file}")).headers(Self::json_head()),
                )?;
                if r.status != 200 || !r.body.starts_with(b"PK") {
                    return fail(format!(
                        "AJIO inventory export {}: download HTTP {}",
                        name_of(brand_id),
                        r.status
                    ));
                }
                eprintln!("AJIO inventory export {}: {} bytes", name_of(brand_id), r.body.len());
                out.insert(brand_id.clone(), r.body);
            }
            if out.len() == brands.len() {
                return Ok(out);
            }
            if waited > wait_minutes * 60.0 {
                let late: Vec<String> = brands
                    .iter()
                    .filter(|(i, _)| !out.contains_key(i))
                    .map(|(_, n)| n.clone())
                    .collect();
                return fail(format!(
                    "AJIO inventory export not ready after {wait_minutes} minutes: {}",
                    late.join(", ")
                ));
            }
            self.s.sleep(Duration::from_secs(10));
            waited += 10.0;
        }
    }

    // ------------------------------------------------------------ tickets
    pub fn ticket_list(&self, start: NaiveDate, end: NaiveDate, size: usize) -> Result<Vec<Value>> {
        let (mut out, mut page, mut pages) = (vec![], 0u64, 1u64);
        let rng = format!("{}_{}", start.format("%Y/%m/%d"), end.format("%Y/%m/%d"));
        while page < pages {
            let ask = Ask::new("GET", "/malekith/castellan/api/v1/tickets")
                .headers(self.castellan())
                .query(vec![
                    ("page", page.to_string()),
                    ("size", size.to_string()),
                    ("sort", "desc".into()),
                    ("ticketDateRange", rng.clone()),
                ]);
            let r = self.req(ask)?;
            if r.status != 200 {
                return fail(format!("Ticket list failed: HTTP {} {}", r.status, text(&r, 200)));
            }
            let j = json_of(&r);
            let rows = j.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
            check_rows(
                &rows,
                &["ticketId", "status", "ticketType", "orderId", "createdDate"],
                "AJIO ticket",
                "ticketId",
            )?;
            out.extend(rows);
            pages = j["page"]["totalPages"].as_u64().filter(|n| *n > 0).unwrap_or(1);
            page += 1;
        }
        Ok(out)
    }

    pub fn ticket_detail(&self, ticket_id: &str) -> Result<Option<Value>> {
        let r = self.req(
            Ask::new("GET", format!("/malekith/castellan/api/v1/tickets/{ticket_id}")).headers(self.castellan()),
        )?;
        if r.status != 200 {
            eprintln!("Ticket {ticket_id} detail: HTTP {}", r.status);
            return Ok(None);
        }
        let result = json_of(&r)
            .get("result")
            .cloned()
            .filter(|v| !v.is_null() && v != &json!({}));
        if let Some(t) = &result {
            check_rows(
                std::slice::from_ref(t),
                &["ticketId", "status", "ticketType", "createdDate"],
                "AJIO ticket detail",
                "ticketId",
            )?;
            if !t.get("comments").is_some_and(Value::is_array) {
                return fail(format!(
                    "AJIO ticket detail {} came in another shape: comments (missing)",
                    s(&t["ticketId"])
                ));
            }
        }
        Ok(result)
    }

    /// The details that could be read, in the order of ids (one at a time: Python's pool of 4 makes the same calls).
    pub fn ticket_details(&self, ids: &[String]) -> Result<Vec<Value>> {
        let mut got = vec![];
        let mut missing = vec![];
        for id in ids {
            match self.ticket_detail(id)? {
                Some(t) => got.push(t),
                None => missing.push(id.clone()),
            }
        }
        if !missing.is_empty() {
            eprintln!(
                "{} of {} ticket details not read: {}",
                missing.len(),
                ids.len(),
                missing.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
            );
        }
        Ok(got)
    }

    /// Posts a comment (re-opens a closed ticket). A lost answer: the ticket is read; the comment found on it counts.
    pub fn comment(&self, ticket_id: &str, body: &str) -> Result<Value> {
        let mut ask = Ask::new("PUT", format!("/malekith/castellan/api/v1/tickets/{ticket_id}/comment"))
            .headers(self.castellan());
        ask.body = Some(Body::Json(json!({"comment": body})));
        let r = match self.req(ask) {
            Err(AjioError::Unsure(msg)) => {
                let on_ticket = self
                    .ticket_detail(ticket_id)?
                    .and_then(|t| t.get("comments").and_then(Value::as_array).cloned())
                    .unwrap_or_default()
                    .iter()
                    .any(|c| plain(&s(&c["content"])) == plain(body));
                if on_ticket {
                    eprintln!("Comment on {ticket_id}: the answer was lost, but the comment is on the ticket");
                    return Ok(json!({}));
                }
                return Err(AjioError::Unsure(msg));
            }
            other => other?,
        };
        if !matches!(r.status, 200 | 201) {
            return fail(format!(
                "Comment on {ticket_id} failed: HTTP {} {}",
                r.status,
                text(&r, 200)
            ));
        }
        Ok(json_of(&r)
            .get("result")
            .cloned()
            .filter(|v| !v.is_null())
            .unwrap_or(json!({})))
    }

    /// Adds a file to a ticket (multipart "files"). Not sent twice: a lost answer fails with Unsure.
    pub fn attach(&self, ticket_id: &str, name: &str, data: &[u8], mime: &str) -> Result<Vec<Value>> {
        let mut ask = Ask::new(
            "POST",
            format!("/malekith/castellan/api/v1/tickets/{ticket_id}/attachments"),
        )
        .headers(self.castellan());
        ask.body = Some(Body::File(Part {
            name: "files".into(),
            filename: Some(name.into()),
            content_type: Some(mime.into()),
            data: data.to_vec(),
        }));
        let r = self.req(ask)?;
        if !matches!(r.status, 200 | 201) {
            return fail(format!(
                "Attachment on {ticket_id} failed: HTTP {} {}",
                r.status,
                text(&r, 200)
            ));
        }
        Ok(json_of(&r)["result"]["attachments"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    /// Tickets already open for this return; 404 = none; any other refusal fails.
    pub fn tickets_for_return(&self, return_order: &str) -> Result<Vec<Value>> {
        let r = self.req(
            Ask::new(
                "GET",
                format!("/malekith/castellan/api/v1/tickets/return-order/{return_order}"),
            )
            .headers(self.castellan()),
        )?;
        if r.status == 404 {
            return Ok(vec![]);
        }
        if r.status != 200 {
            return fail(format!(
                "Ticket check for {return_order} failed: HTTP {} {}",
                r.status,
                text(&r, 200)
            ));
        }
        let unknown = || vec![json!({"ticketId": "?"})];
        Ok(match json_of(&r).get("result").cloned().unwrap_or(Value::Null) {
            Value::Array(a) if a.is_empty() => unknown(),
            Value::Array(a) => a,
            Value::Object(o) if !o.is_empty() => vec![Value::Object(o)],
            _ => unknown(),
        })
    }

    pub fn return_order(&self, return_order: &str, pob_id: &str) -> Result<Option<Value>> {
        let r = self.req(
            Ask::new("GET", format!("/malekith/gamora/vms/v1/return-orders/{return_order}")).headers(vec![
                ("accept", "application/json, text/plain, */*".into()),
                ("x-tenant", "AJIO".into()),
                ("x-pob-id", pob_id.into()),
                ("x-integration-type", "VMS_OMSGURU".into()),
            ]),
        )?;
        if r.status != 200 {
            return Ok(None);
        }
        Ok(json_of(&r).get("result").cloned().filter(|v| !v.is_null()))
    }

    /// The return's tickets, each with the item it claims (a ticket named without one is read).
    pub fn return_tickets(&self, return_order: &str) -> Result<Vec<Value>> {
        let mut out = vec![];
        for t in self.tickets_for_return(return_order)? {
            let tid = s(&t["ticketId"]);
            let has = |k: &str| {
                t.get(k)
                    .is_some_and(|v| !v.is_null() && v != &json!({}) && v != &json!([]))
            };
            if !(has("orderDetails") || has("orderDetail")) && !tid.is_empty() && tid != "?" {
                out.push(self.ticket_detail(&tid)?.unwrap_or(t));
            } else {
                out.push(t);
            }
        }
        Ok(out)
    }

    /// An SPF ticket for one return item; a lost answer: the return's tickets are read.
    pub fn create_spf(&self, payload: &Value) -> Result<String> {
        let mut ask = Ask::new("POST", "/malekith/castellan/api/v1/tickets/spf").headers(self.castellan());
        ask.body = Some(Body::Json(payload.clone()));
        let r = match self.req(ask) {
            Err(AjioError::Unsure(msg)) => {
                let od = payload.get("orderDetail").cloned().unwrap_or(json!({}));
                let made = claims_item(&self.return_tickets(&s(&od["returnOrderId"]))?, &od);
                if !made.is_empty() {
                    eprintln!(
                        "SPF ticket for {}: the answer was lost, but AJIO made it ({})",
                        s(&od["returnOrderId"]),
                        made.join(", ")
                    );
                    return Ok(made.join(", "));
                }
                return Err(AjioError::Unsure(msg));
            }
            other => other?,
        };
        if !matches!(r.status, 200 | 201) {
            return fail(format!("SPF ticket create failed: HTTP {} {}", r.status, text(&r, 300)));
        }
        Ok(ticket_id_of(&r))
    }

    /// A GENERAL ticket; a lost answer: today's tickets are read for the same order and sub issue.
    pub fn create_ticket(&self, payload: &Value) -> Result<String> {
        let mut ask = Ask::new("POST", "/malekith/castellan/api/v1/tickets").headers(self.castellan());
        ask.body = Some(Body::Json(payload.clone()));
        let r = match self.req(ask) {
            Err(AjioError::Unsure(msg)) => {
                let today = Utc::now().with_timezone(&ist()).date_naive();
                let made: Vec<String> = self
                    .ticket_list(today - TimeDelta::days(1), today, 200)?
                    .iter()
                    .filter(|t| {
                        s(&t["orderId"]) == s(&payload["orderId"])
                            && s(&t["subCategory"]).to_uppercase() == s(&payload["subIssueType"]).to_uppercase()
                    })
                    .map(|t| s(&t["ticketId"]))
                    .collect();
                if let Some(first) = made.first() {
                    eprintln!(
                        "Ticket for order {}: the answer was lost, but AJIO made it ({first})",
                        s(&payload["orderId"])
                    );
                    return Ok(first.clone());
                }
                return Err(AjioError::Unsure(msg));
            }
            other => other?,
        };
        if !matches!(r.status, 200 | 201) {
            return fail(format!("Ticket create failed: HTTP {} {}", r.status, text(&r, 300)));
        }
        Ok(ticket_id_of(&r))
    }
}

fn ticket_id_of(r: &Resp) -> String {
    let id = s(&json_of(r)["result"]["ticketId"]);
    if id.is_empty() { "?".into() } else { id }
}

/// A comment as plain text, to compare (the portal stores some as HTML).
pub fn plain(text: &str) -> String {
    let tags = Regex::new(r"<[^>]+>")
        .map(|r| r.replace_all(text, " ").to_string())
        .unwrap_or_else(|_| text.to_string());
    let t = tags.replace("&nbsp;", " ");
    t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn item_keys_of(return_item_id: &Value, jio: &Value, sku: &Value) -> Vec<String> {
    [("id", return_item_id), ("jio", jio), ("sku", sku)]
        .iter()
        .filter(|(_, v)| !v.is_null() && !s(v).trim().is_empty())
        .map(|(k, v)| format!("{k}:{}", s(v)))
        .collect()
}

/// What names a return order item (returnOrderItems of return_order; or an SPF payload's orderDetail).
pub fn item_keys(item: &Value) -> Vec<String> {
    let product = &item["product"];
    let or = |a: &Value, b: &Value| {
        if a.is_null() || s(a).is_empty() {
            b.clone()
        } else {
            a.clone()
        }
    };
    item_keys_of(
        &item["returnItemId"],
        &or(&product["itemCode"], &item["jioCode"]),
        &or(&product["sellerSkuId"], &item["skuId"]),
    )
}

/// The ids of the tickets that claim this return item (same item, or naming no item at all).
pub fn claims_item(tickets: &[Value], item: &Value) -> Vec<String> {
    let want = item_keys(item);
    tickets
        .iter()
        .filter(|t| {
            let od = [&t["orderDetails"], &t["orderDetail"]]
                .into_iter()
                .find(|v| v.as_object().is_some_and(|o| !o.is_empty()))
                .cloned()
                .unwrap_or(json!({}));
            let have = item_keys_of(&od["returnItemId"], &od["jioCode"], &od["skuId"]);
            have.is_empty() || have.iter().any(|k| want.contains(k))
        })
        .map(|t| {
            let id = s(&t["ticketId"]);
            if id.is_empty() { "?".into() } else { id }
        })
        .collect()
}

/// The body the Help Center form sends for ORDERS > PICKUP NOT DONE / SHIPMENT NOT SCANNING.
pub fn pickup_payload(
    ids: &AjioIds,
    order_id: &str,
    subject: &str,
    description: &str,
    pob_id: &str,
    email: &str,
) -> Value {
    json!({
        "assignmentGroup": ASSIGNMENT_GROUP, "description": description, "issueTitle": subject,
        "subIssueType": PICKUP_NOT_DONE, "orderId": order_id, "priority": "CRITICAL",
        "sellerContactNo": ids.contact_no, "sellerEmail": email, "storeName": ids.store_name(pob_id),
        "issueType": "ORDERS", "pobId": pob_id, "fulfilmentType": "DROPSHIP", "tenant": "AJIO", "ticketType": "GENERAL",
    })
}

/// The body the portal sends for one return item's SPF ticket.
pub fn spf_payload(
    ids: &AjioIds,
    ro: &Value,
    item: &Value,
    sub_issue: &str,
    description: &str,
    pob_id: &str,
    email: &str,
) -> Value {
    let p = &item["product"];
    json!({
        "assignmentGroup": ASSIGNMENT_GROUP, "description": description,
        "issueTitle": format!("Claiming SPF | Return Order ID: {}", py_str(&ro["returnOrderId"])),
        "subIssueType": sub_issue, "orderId": ro["orderId"], "priority": "CRITICAL",
        "sellerContactNo": ids.contact_no, "sellerEmail": email, "storeName": ids.store_name(pob_id),
        "issueType": "RETURNS", "pobId": pob_id, "fulfilmentType": "DROPSHIP", "tenant": "AJIO", "ticketType": "SPF",
        "orderDetail": {
            "customerOrderId": ro["salesOrderId"], "forwardPONumber": ro["forwardPONumber"],
            "forwardShipmentId": ro["forwardShipmentId"], "forwardInvoiceNumber": ro["forwardInvoiceNumber"],
            "forwardAwbNumber": ro["forwardAwbNumber"], "forwardInvoiceAmount": item["fwdInvoiceBasePrice"],
            "returnOrderId": ro["returnOrderId"], "returnAwbNumber": ro["trackingNumber"],
            "returnShipmentId": ro["returnShipmentId"], "productDescription": p["productDescription"],
            "jioCode": p["itemCode"], "ean": p["eanCode"], "skuId": p["sellerSkuId"],
            "quantity": item["returnQuantity"], "returnCarrier": ro["returnCarrier"],
            "forwardCarrier": ro["forwardCarrier"], "returnType": ro["returnType"],
            "returnCreationDate": ro["returnDate"], "returnItemId": item["returnItemId"],
        },
    })
}

/// Python's f"{value}": None reads "None".
fn py_str(v: &Value) -> String {
    if v.is_null() { "None".into() } else { s(v) }
}
