//! Flipkart Seller Hub (Python: `edots.workings.portals.flipkart.FlipkartClient`): the JSON login and the CSRF
//! token, FBF units and Earn More from the metrics API, the report centre (list, request, wait, download), and the
//! listings, stock, settlement calculator, rate card, price history and price update of Seller Hub > Listings.
//!
//! Runs on a [`wire::Session`]: live only with `EDOTS_RUST_LIVE=1`; dry run on a replay (tests/wire_parity.rs).
//! `update_settlement` changes the live price: like every send it goes out only with the switch on.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
use ops_core::wire::{self, Resp, Session, Wire};
use serde_json::{Map, Value, json};

use crate::myntra_api::quote;
use crate::util::{Kind, PyVal, check_shape, head, json_of, py_quote, py_repr, py_str, text_of, truthy};

pub const BASE: &str = "https://seller.flipkart.com";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      Chrome/141.0.0.0 Safari/537.36";
pub const DEFAULT_FBF_LOCATIONS: [&str; 5] = [
    "bhi_vas_wh_nl_01nl",
    "frk_bts",
    "gur_san_wh_nl_01nl",
    "malur_bts",
    "ulub_bts",
];
/// the listing table's states (listingsCountForStates) -> the name a report shows
pub const STATES: [(&str, &str); 5] = [
    ("ACTIVE", "ACTIVE"),
    ("INACTIVE", "INACTIVE"),
    ("INACTIVATED_BY_FLIPKART", "BLOCKED"),
    ("READY_FOR_ACTIVATION", "READY FOR ACTIVATION"),
    ("ARCHIVED", "ARCHIVED"),
];
/// the report centre's groups (reportCategories); "Analytics Report" holds the DBD breach reports
pub const REPORT_GROUPS: [&str; 5] = [
    "Fulfilment Reports",
    "Tax Reports",
    "Payment Reports",
    "Invoices",
    "Analytics Report",
];
/// the listing table gives no row past this one (HTTP 500; 3 Dec 2026)
pub const LIST_MAX: i64 = 10_000;
const CALC_QUERY: &str = "query settlements_calculator_web_getAverageSettlementPrice($darwin_tier: String, $listings: \
     [OptionalInputParams], $reward_params: IRewardParams, $page_name: String, $include_returns: Boolean, \
     $new_reverse_api: Boolean) {\n  getAverageSettlementPrice: getAverageSettlementPrice(\n    darwin_tier: \
     $darwin_tier\n    listings: $listings\n    reward_params: $reward_params\n    page_name: $page_name\n    \
     include_returns: $include_returns\n    new_reverse_api: $new_reverse_api\n  )\n}";
const FEE_PARAMS: &str = "fixedRate prepaid postpaid localFee zonalFee nationalFee localAdditionalCharges \
                          zonalAdditionalCharges nationalAdditionalCharges startSlab incrementalSlab";
/// rate card parts (orchestrator query) by their field in the answer
pub const FEES: [(&str, &str); 4] = [
    ("platformFee", "GetPlatformFeeOrchestrator"),
    ("closingFee", "GetClosingFeeOrchestrator"),
    ("collectionFee", "GetCollectionFeeOrchestrator"),
    ("reverseShippingFee", "GetReverseShippingFeeOrchestrator"),
];
const QUOTA: &str = "Flipkart's daily quota of 20 reports is used up: run it again tomorrow";

#[derive(Debug, thiserror::Error)]
pub enum FlipkartError {
    /// Python's FlipkartError
    #[error("{0}")]
    Failed(String),
    /// FlipkartQuota: the report centre takes 20 new requests a day; asking again today cannot work
    #[error("{0}")]
    Quota(String),
    /// PortalChanged: an answer came in another shape
    #[error("{0}")]
    Changed(String),
    /// an answer Python's own code fails on (a missing key)
    #[error("{0}")]
    Other(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, FlipkartError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(FlipkartError::Failed(msg.into()))
}

/// What Python's `http.CONNECTION` names: no connection, or it dropped (a slow answer is not one).
fn connection_dropped(e: &anyhow::Error) -> bool {
    e.downcast_ref::<reqwest::Error>()
        .is_some_and(|e| e.is_connect() || (!e.is_timeout() && (e.is_request() || e.is_body())))
}

/// Python's `float(v or 0)`.
fn py_float(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) if !s.is_empty() => s.trim().parse().unwrap_or(0.0),
        Some(Value::Bool(true)) => 1.0,
        _ => 0.0,
    }
}

/// Python's `int(v or 0)`.
fn py_int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or_else(|| n.as_f64().map_or(0, |f| f.trunc() as i64)),
        Some(Value::String(s)) if !s.is_empty() => s.trim().parse().unwrap_or(0),
        Some(Value::Bool(true)) => 1,
        _ => 0,
    }
}

/// `x or []` of an answer's list.
fn list_of(v: Option<&Value>) -> Vec<Value> {
    v.and_then(Value::as_array).cloned().unwrap_or_default()
}

/// The key of each listing's first package in the answer's own order (Python's `next(iter(packages.values()))`): a
/// JSON object here does not keep its order. Listing id -> package key.
fn first_packages(body: &[u8], got: &[Value], into: &std::sync::Mutex<HashMap<String, String>>) {
    let Some(answer) = PyVal::parse(body) else { return };
    let Some(PyVal::List(rows)) = answer.get("listing_data_response") else {
        return;
    };
    let mut map = into.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for (x, raw) in got.iter().zip(rows) {
        if let Some(PyVal::Dict(packs)) = raw.get("packages")
            && let Some((key, _)) = packs.first()
            && let Some(id) = x.get("listing_id")
        {
            map.insert(py_str(id), key.clone());
        }
    }
}

/// Listings by id in the order first read (Python's dict: a listing read again keeps its place, takes the new row).
#[derive(Default)]
struct Rows {
    order: Vec<String>,
    by_id: HashMap<String, Value>,
}

impl Rows {
    fn put(&mut self, id: String, row: Value) {
        if self.by_id.insert(id.clone(), row).is_none() {
            self.order.push(id);
        }
    }
    fn len(&self) -> i64 {
        i64::try_from(self.order.len()).unwrap_or(i64::MAX)
    }
}

/// A listing filter as Python's dict holds it (in order, for its repr in an error).
#[derive(Clone)]
struct Filters(Vec<(String, Value)>);

impl Filters {
    fn put(&mut self, k: &str, v: Value) {
        match self.0.iter_mut().find(|(n, _)| n == k) {
            Some(p) => p.1 = v,
            None => self.0.push((k.to_string(), v)),
        }
    }
    fn json(&self) -> Value {
        Value::Object(self.0.iter().cloned().collect::<Map<_, _>>())
    }
    fn repr(&self) -> String {
        format!(
            "{{{}}}",
            self.0
                .iter()
                .map(|(k, v)| format!("{}: {}", py_quote(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub struct FlipkartClient {
    pub s: Session,
    username: String,
    password: String,
    pub csrf: String,
    pub seller_id: String,
    /// the count Flipkart gave on the last `listings` read
    pub last_count: Option<i64>,
    /// the table's last row (a test lowers it to read in parts)
    pub list_max: i64,
    /// listing id -> the key of its first package, in the answer's order (`listings`)
    pub first_package: std::sync::Mutex<HashMap<String, String>>,
}

impl FlipkartClient {
    pub fn new(wire: Arc<dyn Wire>, username: &str, password: &str) -> Self {
        let s = Session::new(wire, Duration::from_secs(60));
        s.set_header("user-agent", UA);
        s.set_header("accept-language", "en-US,en;q=0.9");
        Self {
            s,
            username: username.to_string(),
            password: password.to_string(),
            csrf: String::new(),
            seller_id: String::new(),
            last_count: None,
            list_max: LIST_MAX,
            first_package: std::sync::Mutex::default(),
        }
    }

    /// The live client from FLIPKART_EMAIL / FLIPKART_PASSWORD, logged in; refuses every send unless
    /// `EDOTS_RUST_LIVE=1`.
    pub fn live() -> anyhow::Result<Self> {
        use ops_core::config::env;
        let (user, pass) = (env("FLIPKART_EMAIL", ""), env("FLIPKART_PASSWORD", ""));
        if user.is_empty() || pass.is_empty() {
            anyhow::bail!("FLIPKART_EMAIL / FLIPKART_PASSWORD not set");
        }
        let mut c = Self::new(Arc::new(wire::Live::new()?), &user, &pass);
        c.login(3)?;
        Ok(c)
    }

    /// Log in; a dropped connection is tried again (waits 20, 40 s). A refused login is not retried.
    pub fn login(&mut self, tries: u64) -> Result<()> {
        let mut n = 1;
        loop {
            match self.login_once() {
                Err(FlipkartError::Wire(e)) if n < tries && connection_dropped(&e) => {
                    eprintln!("Flipkart login (connection dropped) failed: {e} (attempt {n})");
                    self.s.sleep(Duration::from_secs(20 * n));
                    n += 1;
                }
                other => return other,
            }
        }
    }

    fn login_once(&mut self) -> Result<()> {
        let xhr = [
            ("Accept", "application/json, text/javascript, */*; q=0.01"),
            ("X-Requested-With", "XMLHttpRequest"),
        ];
        self.s.get(&format!("{BASE}/")).send()?;
        let r = self
            .s
            .post(&format!("{BASE}/login"))
            .headers(&xhr)
            .headers(&[
                ("Content-Type", "application/json"),
                ("Origin", BASE),
                ("Referer", &format!("{BASE}/")),
            ])
            .json(json!({"authName": "flipkart", "username": self.username,
                         "password": self.password, "userNameType": "email"}))
            .send()?;
        let is_json = r
            .header("content-type")
            .unwrap_or_default()
            .starts_with("application/json");
        let body = if is_json {
            PyVal::parse(&r.body)
                .ok_or_else(|| FlipkartError::Other("Flipkart login: the answer is not JSON".into()))?
        } else {
            PyVal::Dict(vec![])
        };
        let code_ok = matches!(body.get("code"), Some(PyVal::Num(n)) if n.as_f64() == Some(1000.0));
        if r.status != 200 || !code_ok {
            let shown: String = body.repr().chars().take(200).collect();
            return fail(format!("Flipkart login failed: HTTP {} {shown}", r.status));
        }
        let f = json_of(
            &self
                .s
                .get(&format!("{BASE}/getFeaturesForSeller"))
                .headers(&xhr)
                .send()?,
        );
        self.csrf = text_of(f.get("csrfToken").unwrap_or(&Value::Null));
        self.seller_id = text_of(f.get("sellerId").unwrap_or(&Value::Null));
        if self.csrf.is_empty() {
            return fail("Flipkart CSRF token not found after login");
        }
        eprintln!("Logged in to Flipkart Seller Hub (seller {})", self.seller_id);
        Ok(())
    }

    fn json_headers(&self) -> [(&str, String); 4] {
        [
            ("fk-csrf-token", self.csrf.clone()),
            ("Content-Type", "application/json".into()),
            ("Origin", BASE.into()),
            ("Referer", format!("{BASE}/index.html")),
        ]
    }

    fn with_json_headers<'a>(&self, mut c: wire::Call<'a>) -> wire::Call<'a> {
        for (k, v) in self.json_headers() {
            c = c.header(k, &v);
        }
        c
    }

    fn metrics(&self, body: Value, view: &str) -> Result<Value> {
        let r = self
            .s
            .post(&format!("{BASE}/napi/metrics/search"))
            .json(body)
            .headers(&[
                ("fk-csrf-token", &self.csrf),
                ("x-view-name", view),
                ("Content-Type", "application/json"),
                ("Origin", BASE),
                ("Referer", &format!("{BASE}/index.html")),
            ])
            .send()?;
        if r.status != 200 {
            return fail(format!(
                "Flipkart metrics API failed: HTTP {} {}",
                r.status,
                head(&r, 200)
            ));
        }
        Ok(json_of(&r))
    }

    /// Seller Hub > NXT Insights > Earn More for first..last, every warehouse: gross, cancellation and return units
    /// and amounts by order date (interval MONTHLY, as the screen). All 0 = no data for the range.
    pub fn earn_more(&self, first: NaiveDate, last: NaiveDate) -> Result<BTreeMap<String, f64>> {
        let metrics = [
            "gross_units",
            "gross_amount",
            "cancellation_units",
            "cancellation_amount",
            "return_units",
            "return_amount",
        ];
        let mut total: BTreeMap<String, f64> = metrics.iter().map(|m| ((*m).to_string(), 0.0)).collect();
        let (mut page, mut pages) = (0i64, 1i64);
        while page < pages {
            let data = self.metrics(
                json!({
                    "filters": [{"field_name": "date", "filter_type": "RANGE_MATCH", "range_from": first.to_string(),
                                 "range_to": last.to_string()}],
                    "sort": [],
                    "metrics": metrics.iter().map(|m| json!({"metric_name": m, "metric_field": m, "metric_type": "longSum"}))
                        .collect::<Vec<_>>(),
                    "derived_metrics": [], "aggregate_by": "all", "interval": "MONTHLY", "pivot": ["address_state_code"],
                    "page_number": page, "page_size": 500}),
                "sell_more_aggregated_groupby_view",
            )?;
            for row in list_of(data.get("data")) {
                for m in metrics {
                    *total.entry(m.to_string()).or_default() += py_float(row.get(m));
                }
            }
            pages = match py_int(data.get("total_pages")) {
                0 => 1,
                n => n,
            };
            page += 1;
        }
        Ok(total)
    }

    /// (gross units per day, cancelled units per day) for the FBF warehouses; each day queried on its own (the API
    /// sums a range into one row). A day with no row has no entry, as in Python's Counter.
    pub fn fbf_units(
        &self,
        days: &[NaiveDate],
        locations: &[&str],
    ) -> Result<(BTreeMap<NaiveDate, i64>, BTreeMap<NaiveDate, i64>)> {
        let locations: Vec<&str> = if locations.is_empty() {
            DEFAULT_FBF_LOCATIONS.to_vec()
        } else {
            locations.to_vec()
        };
        let (mut gross, mut cancel) = (BTreeMap::new(), BTreeMap::new());
        for day in days {
            let (mut page, mut pages) = (0i64, 1i64);
            while page < pages {
                let body = json!({
                    "filters": [
                        {"field_name": "date", "filter_type": "RANGE_MATCH",
                         "range_from": day.to_string(), "range_to": day.to_string()},
                        {"field_name": "location_id", "filter_type": "FULL_TEXT_MATCH",
                         "text_match_filter_values": locations},
                    ],
                    "sort": [],
                    "metrics": [
                        {"metric_name": "gross_units", "metric_field": "gross_units", "metric_type": "longSum"},
                        {"metric_name": "cancellation_units", "metric_field": "cancellation_units",
                         "metric_type": "longSum"},
                    ],
                    "derived_metrics": [], "aggregate_by": "all", "interval": "DAILY",
                    "pivot": ["address_state_code"], "page_number": page, "page_size": 500,
                });
                let data = self.metrics(body, "sell_more_aggregated_groupby_view")?;
                for row in list_of(data.get("data")) {
                    *gross.entry(*day).or_insert(0) += py_int(row.get("gross_units"));
                    *cancel.entry(*day).or_insert(0) += py_int(row.get("cancellation_units"));
                }
                pages = match py_int(data.get("total_pages")) {
                    0 => 1,
                    n => n,
                };
                page += 1;
            }
        }
        Ok((gross, cancel))
    }

    // ---------------------------------------------------------------------------------------------- report centre

    fn report_api(&self, method: &str, path: &str, body: Option<Value>) -> Result<Resp> {
        let mut c = self.with_json_headers(self.s.request(method, &format!("{BASE}/napi/metrics/bizReport/{path}")));
        if let Some(b) = body {
            c = c.json(b);
        }
        let r = c.send()?;
        if r.text().contains("daily quota") {
            // the answer is HTTP 500 around a 429
            return Err(FlipkartError::Quota(QUOTA.into()));
        }
        if r.status != 200 {
            return fail(format!(
                "Flipkart report centre {}: HTTP {} {}",
                path.split('?').next().unwrap_or_default(),
                r.status,
                head(&r, 200)
            ));
        }
        Ok(r)
    }

    /// The report centre's one-time report requests, newest first, read group by group (the list of every group
    /// together answers HTTP 500 since 1 Nov 2026); a group whose list fails is left out.
    pub fn report_requests(&self, pages: i64, name: Option<&str>) -> Result<Vec<Value>> {
        let mut out: Vec<Value> = vec![];
        for group in REPORT_GROUPS {
            for page in 1..=pages {
                let body = json!({"reportGroup": group, "reportName": name, "enable": true, "status": null,
                                  "page_size": 50, "starting_page": page});
                let data = match self.report_api("POST", "report/getReportsV2", Some(body)) {
                    Ok(r) => json_of(&r),
                    Err(e @ (FlipkartError::Failed(_) | FlipkartError::Quota(_))) => {
                        let t: String = e.to_string().chars().take(120).collect();
                        eprintln!("Flipkart report list of {group} not read: {t}");
                        break;
                    }
                    Err(e) => return Err(e),
                };
                let rows = list_of(data.get("report_requests"));
                check_shape(
                    &rows,
                    &[
                        ("request_id", Kind::Str),
                        ("report_name", Kind::Str),
                        ("created_at", Kind::Int),
                        ("status", Kind::Str),
                        ("filters", Kind::ListOfDict),
                    ],
                    "Flipkart report request",
                    "request_id",
                )
                .map_err(FlipkartError::Changed)?;
                out.extend(rows);
                if !data.get("has_more").is_some_and(truthy) {
                    break;
                }
            }
        }
        // a request can come in more than one group: its first place, its last row
        let mut order: Vec<String> = vec![];
        let mut once: HashMap<String, Value> = HashMap::new();
        for q in out {
            let id = q.get("request_id").map_or_else(|| "None".to_string(), Value::to_string);
            if once.insert(id.clone(), q).is_none() {
                order.push(id);
            }
        }
        let mut list: Vec<Value> = order.iter().filter_map(|id| once.remove(id)).collect();
        let at = |q: &Value| q.get("created_at").and_then(Value::as_f64).unwrap_or(0.0);
        list.sort_by(|a, b| at(b).partial_cmp(&at(a)).unwrap_or(std::cmp::Ordering::Equal));
        Ok(list)
    }

    fn dates(req: &Value) -> Value {
        list_of(req.get("filters"))
            .iter()
            .find(|f| f.get("name").and_then(Value::as_str) == Some("date"))
            .map_or_else(|| json!([]), |f| f.get("value").cloned().unwrap_or(Value::Null))
    }

    /// Request id of a report centre report for exactly start..end: a finished or running request for the same
    /// dates is reused (unless fresh; with made_from only one asked for on or after that day), else one is submitted.
    pub fn request_report(
        &self,
        name: &str,
        start: NaiveDate,
        end: NaiveDate,
        fresh: bool,
        made_from: Option<NaiveDate>,
    ) -> Result<String> {
        let want = json!([start.to_string(), end.to_string()]);
        let since = made_from.map_or(0.0, |d| {
            Local
                .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default())
                .earliest()
                .map_or(0.0, |t| t.timestamp_millis() as f64)
        });
        if !fresh {
            let found = self.report_requests(3, Some(name))?.into_iter().find(|q| {
                q.get("report_name").and_then(Value::as_str) == Some(name)
                    && Self::dates(q) == want
                    && !matches!(q.get("status").and_then(Value::as_str), Some("FAILED" | "ERROR"))
                    && q.get("created_at").and_then(Value::as_f64).unwrap_or(0.0) >= since
            });
            if let Some(q) = found {
                eprintln!(
                    "Flipkart {name} {start}..{end} already requested ({})",
                    py_str(q.get("status").unwrap_or(&Value::Null))
                );
                return Ok(py_str(&q["request_id"]));
            }
        }
        let body = json!({"from_date": want[0], "to_date": want[1], "file_format": "EXCEL", "type": "ONETIME",
                          "filters": [{"values": want, "operator": "RANGE", "name": "date"}]});
        let r = self.report_api("POST", &format!("submitReport?reportName={}", quote(name)), Some(body))?;
        let rid = json_of(&r)
            .get("request_id")
            .and_then(|v| v.get("request_id"))
            .map(py_str)
            .ok_or_else(|| FlipkartError::Other("'request_id'".into()))?;
        eprintln!("Flipkart {name} {start}..{end} requested ({rid})");
        Ok(rid)
    }

    /// (file name, xlsx bytes) of a report centre report for exactly start..end, waited for until it is stored. When
    /// an existing (old) request will not download, a new one is submitted and waited for.
    pub fn report(
        &self,
        name: &str,
        start: NaiveDate,
        end: NaiveDate,
        wait_minutes: u64,
        poll_seconds: u64,
        made_from: Option<NaiveDate>,
    ) -> Result<(String, Vec<u8>)> {
        let first = self
            .request_report(name, start, end, false, made_from)
            .and_then(|rid| self.wait_report(name, start, end, &rid, wait_minutes, poll_seconds));
        match first {
            Err(e @ (FlipkartError::Failed(_) | FlipkartError::Wire(_))) => {
                eprintln!("Flipkart {name} {start}..{end} not downloaded ({e}): asking for it again");
                let rid = self.request_report(name, start, end, true, None)?;
                self.wait_report(name, start, end, &rid, wait_minutes, poll_seconds)
            }
            other => other,
        }
    }

    fn wait_report(
        &self,
        name: &str,
        start: NaiveDate,
        end: NaiveDate,
        rid: &str,
        wait_minutes: u64,
        poll_seconds: u64,
    ) -> Result<(String, Vec<u8>)> {
        let mine = |q: &Value| q.get("request_id").and_then(Value::as_str) == Some(rid);
        let mut req: Option<Value> = None;
        let deadline = Instant::now() + Duration::from_secs(wait_minutes * 60);
        let req = loop {
            // an old request can sit beyond the first page of the list
            let first = self
                .report_requests(1, Some(name))?
                .into_iter()
                .find(|q| mine(q))
                .filter(truthy);
            req = match first {
                Some(q) => Some(q),
                None => self
                    .report_requests(3, Some(name))?
                    .into_iter()
                    .find(|q| mine(q))
                    .or(req),
            };
            let status = req
                .as_ref()
                .and_then(|q| q.get("status"))
                .cloned()
                .unwrap_or(Value::Null);
            match status.as_str() {
                Some("FILE_STORED") => break req.unwrap_or_default(),
                Some(s @ ("FAILED" | "ERROR")) => return fail(format!("Flipkart {name} report {rid} {s}")),
                _ => {}
            }
            if Instant::now() > deadline {
                return fail(format!(
                    "Flipkart {name} report not ready after {wait_minutes} min ({})",
                    py_str(&status)
                ));
            }
            let shown = status.as_str().filter(|s| !s.is_empty()).unwrap_or("?");
            eprintln!("Flipkart {name} report: {shown}, waiting");
            self.s.sleep(Duration::from_secs(poll_seconds));
        };
        let file_name = format!("{rid}_{}.xlsx", py_str(&req["created_at"]));
        let r = self.report_api(
            "GET",
            &format!("downloadReport/{file_name}?token={rid}&sellerId={}", self.seller_id),
            None,
        )?;
        eprintln!("Flipkart {name} report downloaded ({} bytes)", r.body.len());
        Ok((format!("Flipkart {name} {start} to {end}.xlsx"), r.body))
    }

    // ---------------------------------------------------------------------------------------- listings and prices

    /// POST JSON; an HTTP 5xx or a dropped connection is tried again (only when tries > 1; waits 5, 10 s), any other
    /// refusal is an error.
    fn post(&self, path: &str, body: &Value, tries: u64) -> Result<Resp> {
        let label = path.split('?').next().unwrap_or_default();
        let mut n = 1;
        let r = loop {
            let sent = self
                .with_json_headers(self.s.post(&format!("{BASE}{path}")))
                .json(body.clone())
                .send();
            match sent {
                Ok(r) if r.status >= 500 && n < tries => {
                    eprintln!("Flipkart {label} failed: HTTP {} (attempt {n})", r.status);
                }
                Ok(r) => break r,
                Err(e) if n < tries && connection_dropped(&e) => {
                    eprintln!("Flipkart {label} failed: {e} (attempt {n})");
                }
                Err(e) => return Err(e.into()),
            }
            self.s.sleep(Duration::from_secs(5 * n));
            n += 1;
        };
        if r.status != 200 {
            return fail(format!("Flipkart {label}: HTTP {} {}", r.status, head(&r, 200)));
        }
        Ok(r)
    }

    fn post_json(&self, path: &str, body: &Value, tries: u64) -> Result<Value> {
        Ok(json_of(&self.post(path, body, tries)?))
    }

    /// One read for `edots-ops portal-call` (GET, or a POST the caller checked against its read-only list) on Seller
    /// Hub, with the login's CSRF headers: the HTTP status and the answer's bytes.
    pub fn read_call(
        &self,
        method: &str,
        path: &str,
        query: Vec<(String, String)>,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>)> {
        let url = format!("{BASE}{path}");
        let c = if method == "POST" {
            self.s.post(&url)
        } else {
            self.s.get(&url)
        };
        let mut c = self.with_json_headers(c).query_owned(query);
        if let Some(b) = body {
            c = c.json(b.clone());
        }
        let r = c.send()?;
        Ok((r.status, r.body))
    }

    /// The seller's tier (bronze, silver ...): the calculator and the rate card depend on it.
    pub fn tier(&self) -> Result<String> {
        let r = self
            .with_json_headers(self.s.get(&format!("{BASE}/napi/darwin/finalTier")))
            .send()?;
        if r.status != 200 {
            return fail(format!("Flipkart tier: HTTP {}", r.status));
        }
        let t = json_of(&r).get("tier").cloned().unwrap_or(Value::Null);
        Ok(if truthy(&t) { py_str(&t) } else { "bronze".into() })
    }

    /// Stock by listing id: {"FBF": [{quantity, locationId}], "NON_FBF": [{quantity, reserved, locationId}]}.
    pub fn stock(&self, listings: &[Value], chunk: usize) -> Result<Map<String, Value>> {
        let mut out = Map::new();
        for part in listings.chunks(chunk.max(1)) {
            let part: Vec<Value> = part
                .iter()
                .map(|x| {
                    let profile = x.get("service_profile").filter(|v| truthy(v)).cloned();
                    json!({"listing_id": x["listing_id"], "service_profile": profile.unwrap_or(json!("NON_FBF"))})
                })
                .collect();
            if let Value::Object(o) = self.post_json("/napi/listing/listingsStockCount", &Value::Array(part), 3)? {
                out.extend(o);
            }
        }
        // Flipkart's stock call now and then leaves listings out of its answer (21 Dec 2026: the same listings had a
        // stock in one read and none in the next, both ways), so the listings missing from it are asked once more
        let missing: Vec<Value> = listings
            .iter()
            .filter(|x| {
                let id = match &x["listing_id"] {
                    Value::String(s) => s.clone(),
                    v => v.to_string(),
                };
                !out.get(&id).is_some_and(truthy)
            })
            .cloned()
            .collect();
        if !missing.is_empty() && missing.len() < listings.len() {
            for part in missing.chunks(chunk.max(1)) {
                let part: Vec<Value> = part
                    .iter()
                    .map(|x| {
                        let profile = x.get("service_profile").filter(|v| truthy(v)).cloned();
                        json!({"listing_id": x["listing_id"], "service_profile": profile.unwrap_or(json!("NON_FBF"))})
                    })
                    .collect();
                if let Ok(Value::Object(o)) = self.post_json("/napi/listing/listingsStockCount", &Value::Array(part), 3)
                {
                    out.extend(o.into_iter().filter(|(_, v)| truthy(v)));
                }
            }
        }
        Ok(out)
    }

    /// Every listing in a state (one of STATES), unsorted pages read again and merged until all are in; a state of
    /// more than `list_max` listings read by category, then brand. An error unless every listing was read;
    /// complete=false returns what was read.
    pub fn listings(&mut self, state: &str, page_size: i64, complete: bool) -> Result<Vec<Value>> {
        let mut rows = Rows::default();
        let mut count = None;
        for n in 0..4 {
            let split: [&str; 2] = if n % 2 == 1 {
                ["brand", "vertical"]
            } else {
                ["vertical", "brand"]
            };
            let filters = Filters(vec![("internal_state".into(), json!(state))]);
            count = self.read_listings(&mut rows, &filters, page_size, &split)?;
            if count.is_some_and(|c| rows.len() >= c) {
                break;
            }
            eprintln!(
                "Flipkart listings: {} of {} read, reading again",
                rows.len(),
                count.map_or("None".into(), |c| c.to_string())
            );
        }
        self.last_count = count;
        if complete && count != Some(rows.len()) {
            return fail(format!(
                "Flipkart listings: read {} of {}",
                rows.len(),
                count.map_or("None".into(), |c| c.to_string())
            ));
        }
        let Rows { order, mut by_id } = rows;
        Ok(order.iter().filter_map(|id| by_id.remove(id)).collect())
    }

    fn read_listings(&self, rows: &mut Rows, filters: &Filters, page_size: i64, split: &[&str]) -> Result<Option<i64>> {
        let (mut page, mut count) = (0i64, None);
        loop {
            let r = self.post(
                "/napi/listing/listingsDataForStates",
                &json!({"search_text": "", "search_filters": filters.json(),
                        "column": {"pagination": {"batch_no": page, "batch_size": page_size}}}),
                3,
            )?;
            let data = json_of(&r);
            let got = list_of(data.get("listing_data_response"));
            first_packages(&r.body, &got, &self.first_package);
            if let Some(c) = data.get("count") {
                count = c.as_i64();
            }
            for x in &got {
                let id = x
                    .get("listing_id")
                    .map(py_str)
                    .ok_or_else(|| FlipkartError::Other("'listing_id'".into()))?;
                rows.put(id, x.clone());
            }
            if count.unwrap_or(0) > self.list_max {
                let Some((field, rest)) = split.split_first() else {
                    return fail(format!(
                        "Flipkart listings: {} in {}, over the {} it gives",
                        count.unwrap_or(0),
                        filters.repr(),
                        self.list_max
                    ));
                };
                let state = filters
                    .0
                    .iter()
                    .find(|(k, _)| k == "internal_state")
                    .map(|(_, v)| py_str(v))
                    .unwrap_or_default();
                for value in self.filter_values(&state, field)? {
                    let mut f = filters.clone();
                    f.put(field, json!([value]));
                    self.read_listings(rows, &f, page_size, rest)?;
                }
                return Ok(count);
            }
            page += 1;
            if got.is_empty() || page * page_size >= count.unwrap_or(0) {
                return Ok(count);
            }
        }
    }

    /// The values a listing filter (vertical, brand) has in a state, in the answer's order; verticals come as a tree
    /// of {id, display_name}.
    pub fn filter_values(&self, state: &str, field: &str) -> Result<Vec<String>> {
        let r = self.post(
            "/napi/listing/listingsFilterValues",
            &json!({"internal_state": state, "requested_filter": field, "search_filters": {}}),
            3,
        )?;
        fn walk(node: &PyVal, out: &mut Vec<String>) {
            match node {
                PyVal::Dict(d) => match d.iter().find(|(k, _)| k == "id") {
                    Some((_, id)) => {
                        let id = id.str();
                        if !out.contains(&id) {
                            out.push(id);
                        }
                    }
                    None => d.iter().for_each(|(_, v)| walk(v, out)),
                },
                PyVal::List(a) => a.iter().for_each(|v| walk(v, out)),
                PyVal::Str(s) if !out.contains(s) => out.push(s.clone()),
                _ => {}
            }
        }
        let data = PyVal::parse(&r.body).unwrap_or(PyVal::Null);
        let mut out = vec![];
        if let Some(tree) = data
            .get("search_filter_value")
            .filter(|v| v.truthy())
            .and_then(|v| v.get(field))
        {
            walk(tree, &mut out);
        }
        Ok(out)
    }

    /// Flipkart's own settlement calculator, by listing id; items {"listing_id", "selling_price"} (forward) or
    /// {"listing_id", "type": "reverse", "settlement_value"} (reverse).
    pub fn calculator(&self, items: &[Value], tier: &str, chunk: usize) -> Result<Map<String, Value>> {
        let mut out = Map::new();
        for part in items.chunks(chunk.max(1)) {
            let data = self.post_json(
                "/napi/graphql",
                &json!({
                    "operationName": "settlements_calculator_web_getAverageSettlementPrice", "query": CALC_QUERY,
                    "variables": {"listings": part, "darwin_tier": tier, "reward_params": {},
                                  "page_name": "", "include_returns": false, "new_reverse_api": true}}),
                3,
            )?;
            let got = data
                .get("data")
                .filter(|v| truthy(v))
                .and_then(|v| v.get("getAverageSettlementPrice"));
            if let Some(Value::Object(o)) = got {
                out.extend(o.clone());
            }
        }
        Ok(out)
    }

    /// The rate card of one FSN: commission, fixed (closing) fee, collection fee and reverse shipping, each with its
    /// price (asp) or weight (shippingSlab) slabs. `now` is the moment Python sends as the date.
    pub fn rate_card(
        &self,
        fsn: &str,
        tier: &str,
        service_profile: &str,
        now: NaiveDateTime,
    ) -> Result<Map<String, Value>> {
        let slab = format!("asp {{ start end agreementParameters {{ {FEE_PARAMS} }} }}");
        let ship = format!(
            "shippingSlab {{ start end {slab} agreementParameters \
             {{ localFee zonalFee nationalFee startSlab incrementalSlab }} }}"
        );
        let mut out = Map::new();
        for (field, op) in FEES {
            let q = format!(
                "query {op}($input: SettlementInput!) {{ settlement(input: $input) {{ {field} {{ displayName \
                 namespace agreementIds serviceProfile slabs {{ {slab} {ship} }} }} }} }}"
            );
            let data = self.post_json(
                "/orchestrator/graphql?",
                &json!({"operationName": op, "query": q, "variables": {"input": {
                    "serviceProfile": service_profile, "partnerContext": "flipkart", "darwinTier": tier,
                    "date": now.format("%Y-%m-%d %H:%M:%S").to_string(), "fsn": fsn}}}),
                3,
            )?;
            let got = data
                .get("data")
                .filter(|v| truthy(v))
                .and_then(|v| v.get("settlement"))
                .filter(|v| truthy(v))
                .and_then(|v| v.get(field))
                .cloned()
                .unwrap_or(Value::Null);
            out.insert(field.to_string(), got);
        }
        Ok(out)
    }

    /// Past changes of a listing's esp (settlement) or ssp (selling price), newest first.
    pub fn price_history(&self, listing_id: &str, attribute: &str) -> Result<Value> {
        let r = self
            .with_json_headers(
                self.s
                    .get(&format!("{BASE}/napi/listing/priceUpdateHistory"))
                    .query(&[("id", listing_id), ("attribute", attribute)]),
            )
            .send()?;
        if r.status != 200 {
            return fail(format!("Flipkart price history: HTTP {}", r.status));
        }
        let v = json_of(&r);
        Ok(if truthy(&v) { v } else { json!([]) })
    }

    /// CHANGES THE LIVE PRICE (only with the live switch on). Sets a listing's bank settlement (esp) with the selling
    /// price the calculator gives for it, as Seller Hub's "Edit settlement" does; `mrp` as the caller has it (a whole
    /// number or not). Not retried.
    pub fn update_settlement(
        &self,
        sku: &str,
        fsn: &str,
        mrp: &Value,
        selling_price: i64,
        esp: i64,
        user_name: &str,
    ) -> Result<Value> {
        let data = self.post_json(
            &format!("/napi/listing/updateSellingPrice?userName={}", quote(user_name)),
            &json!({"listingUpdate": {sku: {"product_id": fsn, "price": {
                "mrp": mrp, "selling_price": selling_price, "currency": "INR", "esp": esp}}},
                "priceRecoUpdate": {}}),
            1,
        )?;
        let got = data.get(sku).cloned().unwrap_or(Value::Null);
        Ok(if truthy(&got) {
            got
        } else {
            json!({"status": "FAILURE", "errors": [{"description": format!("no answer for {sku}")}]})
        })
    }

    /// The display name Seller Hub sends as userName on a price update.
    pub fn seller_name(&self) -> Result<String> {
        let f = json_of(
            &self
                .s
                .get(&format!("{BASE}/getFeaturesForSeller"))
                .header("X-Requested-With", "XMLHttpRequest")
                .send()?,
        );
        let details = f
            .get("sellerDetails")
            .filter(|v| truthy(v))
            .and_then(|v| v.get("displayName"))
            .cloned()
            .unwrap_or(Value::Null);
        if truthy(&details) {
            return Ok(py_str(&details));
        }
        let own = f.get("displayName").cloned().unwrap_or(Value::Null);
        Ok(if truthy(&own) { py_str(&own) } else { String::new() })
    }
}
