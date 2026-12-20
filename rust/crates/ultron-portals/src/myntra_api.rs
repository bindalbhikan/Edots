//! Myntra Seller API V4, read only (Python `ultron/workings/portals/myntra_api.py`): the account's open order
//! lines, live, with the bearer token OMSGuru already holds for the account's Myntra channel. The token is borrowed,
//! never minted (`generate_token` can end OMSGuru's), read from OMSGuru at every run and never kept or written out.
//!
//! Read only by rule: no write endpoint is here. On the wire it is like Python's `urllib` (no Accept header, the
//! JSON body as Python's `json.dumps` writes it), so the dry run compares it call for call.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta};
use scraper::Html;
use serde_json::{Value, json};
use ultron_core::wire::{Session, Wire};

use crate::omsguru::html::{attr, root, select_one, text};
use crate::util::text_of;

pub const DEFAULT_DOMAIN: &str = "https://api-integration.myntra.com";
pub const DEFAULT_STORE: &str = "C45111W17453";
pub const OMSGURU: &str = "https://client.omsguru.com";
pub const OPEN_STATUSES: [&str; 4] = ["WP", "PK", "RFR", "SH"];
pub const MAX_WINDOW_DAYS: i64 = 7;
pub const CHANNELS: [(&str, &str); 4] = [
    ("MAIN", "45111"),
    ("DBCC", "47460"),
    ("FMCC", "49234"),
    ("EXIM", "64106"),
];
pub const LINE_FIELDS: [&str; 14] = [
    "orderLineId",
    "status_code",
    "createdOn",
    "packedOn",
    "packByTime",
    "shipByTime",
    "invoiceDate",
    "cancelledOn",
    "sku",
    "mrp",
    "lineFinalAmount",
    "lineSellerFinalAmount",
    "quantity",
    "warehouse",
];
const TIME_FIELDS: [&str; 6] = [
    "createdOn",
    "packedOn",
    "packByTime",
    "shipByTime",
    "invoiceDate",
    "cancelledOn",
];

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct MyntraApiError(pub String);

impl MyntraApiError {
    /// HTTP 429 (Python `MyntraApiBusy`): too many requests in a short time; the same request works after a pause.
    pub fn busy(&self) -> bool {
        self.0.contains(": HTTP 429 ")
    }
}

/// Tries of a request the API refuses with 429 (waits 2, 4, 8, 16, 30, 30 s: about 90 s in all).
pub const BUSY_TRIES: u32 = 7;

/// `backoff(2, 30)`: the wait after try n.
fn busy_wait(n: u32) -> Duration {
    Duration::from_secs_f64((2.0 * 2f64.powi(n as i32 - 1)).min(30.0))
}

type Result<T> = std::result::Result<T, MyntraApiError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(MyntraApiError(msg.into()))
}

/// Python's truth of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python's `urllib.parse.quote` (letters, digits, `_.-~` and `/` kept).
pub fn quote(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub struct MyntraApi {
    session: Session,
    token: String,
    pub store: String,
    pub domain: String,
}

impl MyntraApi {
    pub fn new(wire: Arc<dyn Wire>, token: &str, store: &str, domain: &str) -> Result<Self> {
        if token.is_empty() {
            return fail("no Myntra API token (MyntraApi.for_account reads it from OMSGuru)");
        }
        if store.is_empty() {
            return fail("no x-partner-store code (MYNTRA_API_STORE)");
        }
        let session = Session::new(wire, Duration::from_secs(60));
        session.remove_header("accept"); // urllib sends none
        Ok(Self {
            session,
            token: token.into(),
            store: store.into(),
            domain: domain.trim_end_matches('/').into(),
        })
    }

    /// `path` carries its own query, as Python's (so errors name it the same way).
    fn call(&self, method: &str, path: &str, partner: Option<&str>, body: Option<Value>) -> Result<Value> {
        let mut c = self
            .session
            .request(method, &format!("{}{path}", self.domain))
            .header("access_token", &self.token)
            .header("x-partner-store", partner.unwrap_or(&self.store))
            .header("content-type", "application/json");
        if let Some(b) = body {
            c = c.raw(b.to_string().into_bytes());
        }
        let r = c.send().map_err(|e| MyntraApiError(format!("{method} {path}: {e}")))?;
        if r.status >= 400 {
            let text: String = String::from_utf8_lossy(&r.body).chars().take(300).collect();
            let msg = match serde_json::from_str::<Value>(&text) {
                Ok(j) => {
                    let pick = |k: &str| j.get(k).filter(|v| truthy(v)).map(text_of);
                    pick("statusMessage")
                        .or_else(|| pick("message"))
                        .unwrap_or(text.clone())
                }
                Err(_) => text,
            };
            return fail(format!("{method} {path}: HTTP {} {msg}", r.status));
        }
        let payload: Value =
            serde_json::from_slice(&r.body).map_err(|e| MyntraApiError(format!("{method} {path}: {e}")))?;
        if payload.get("statusType").and_then(Value::as_str) == Some("ERROR") {
            let pick = |k: &str| payload.get(k).filter(|v| truthy(v)).map(text_of);
            let msg = pick("statusMessage")
                .or_else(|| pick("message"))
                .unwrap_or_else(|| "None".into());
            return fail(format!("{method} {path}: {msg}"));
        }
        Ok(payload)
    }

    /// One page of getOrderList (dates as YYYY-MM-DD; the end is not included).
    pub fn order_list_page(&self, status: &str, start: NaiveDate, end: NaiveDate, page: u32) -> Result<Value> {
        let qs = ultron_core::wire::encode_form(&[
            ("page".into(), page.to_string()),
            ("statusCode".into(), status.into()),
            ("startDate".into(), start.to_string()),
            ("endDate".into(), end.to_string()),
        ]);
        let path = format!("/partner/v4/order/getOrderList?{qs}");
        let mut n = 1u32;
        loop {
            match self.call("GET", &path, None, None) {
                Err(e) if e.busy() && n < BUSY_TRIES => {
                    eprintln!("Myntra API order list {status} failed: {e} (attempt {n})");
                    self.session.sleep(busy_wait(n));
                    n += 1;
                }
                other => return other,
            }
        }
    }

    /// Every order of a status in a date range, across pages.
    pub fn order_list(&self, status: &str, start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut page = 0u32;
        loop {
            let answer = self.order_list_page(status, start, end, page)?;
            let rows = answer["data"].as_array().cloned().unwrap_or_default();
            let empty = rows.is_empty();
            out.extend(rows);
            let pages = answer.get("pages").and_then(Value::as_i64);
            match pages {
                Some(p) if !empty && i64::from(page) < p - 1 => page += 1,
                _ => break,
            }
        }
        Ok(out)
    }

    /// The full order (holds customer data: never log or print it).
    pub fn order(&self, seller_order_id: &str) -> Result<Value> {
        self.call(
            "GET",
            &format!("/partner/v4/order/{}", quote(seller_order_id)),
            None,
            None,
        )
    }

    pub fn packet(&self, packet_id: &str) -> Result<Value> {
        self.call("GET", &format!("/partner/v4/packet/{}", quote(packet_id)), None, None)
    }

    pub fn invoice_details(&self, packet_id: &str) -> Result<Value> {
        self.call(
            "GET",
            &format!("/partner/v4/packet/{}/getInvoiceDetails/", quote(packet_id)),
            None,
            None,
        )
    }

    /// returnRecon (dates DD-MM-YYYY; needs a token scoped for returns, which OMSGuru's is not).
    pub fn return_recon(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        return_type: &str,
        warehouses: &[String],
        page: u32,
    ) -> Result<Value> {
        let ids: Vec<String> = if warehouses.is_empty() {
            vec![self.store.clone()]
        } else {
            warehouses.to_vec()
        };
        let body = json!({"startDate": start.format("%d-%m-%Y").to_string(), "endDate": end.format("%d-%m-%Y").to_string(),
                          "destinationWarehouseIds": ids, "page": page, "returnType": return_type});
        self.call("POST", "/partner/v4/returns/returnRecon", Some("MYNTRA"), Some(body))
    }

    /// Every order line now open with activity between start and end, in 7-day windows; each order read once.
    pub fn open_lines(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        statuses: &[&str],
        workers: usize,
    ) -> Result<Vec<Value>> {
        let mut windows = Vec::new();
        let mut a = start;
        while a < end {
            let b = end.min(a + TimeDelta::days(MAX_WINDOW_DAYS));
            windows.push((a, b));
            a = b;
        }
        let (mut ids, mut seen) = (Vec::new(), HashSet::new());
        for status in statuses {
            for (ws, we) in &windows {
                for row in self.order_list(status, *ws, *we)? {
                    for line in row["orderLines"].as_array().cloned().unwrap_or_default() {
                        let so = text_of(&line["sellerOrderId"]);
                        if !so.is_empty() && seen.insert(so.clone()) {
                            ids.push(so);
                        }
                    }
                }
            }
        }
        self.lines_of(&ids, workers, false)
    }

    fn detail_with_retry(&self, so: &str) -> Result<Value> {
        let mut n = 1u32;
        loop {
            match self.order(so) {
                Ok(v) => return Ok(v),
                // 15 Dec 2026 (Python): a busy day's orders went over the request limit; 429 is waited out
                Err(e) if n < if e.busy() { BUSY_TRIES } else { 3 } => {
                    eprintln!(
                        "Myntra API order {}... failed: {e} (attempt {n})",
                        so.chars().take(8).collect::<String>()
                    );
                    self.session.sleep(busy_wait(n));
                    n += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The order lines of these orders, customer data left out. skip_failed: an order whose detail still fails is
    /// left out instead of stopping the read.
    pub fn lines_of(&self, ids: &[String], workers: usize, skip_failed: bool) -> Result<Vec<Value>> {
        let next = AtomicUsize::new(0);
        let slots: Vec<Mutex<Option<Result<Value>>>> = ids.iter().map(|_| Mutex::new(None)).collect();
        std::thread::scope(|s| {
            for _ in 0..workers.max(1).min(ids.len().max(1)) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(so) = ids.get(i) else { break };
                        let got = self.detail_with_retry(so);
                        if let Ok(mut slot) = slots[i].lock() {
                            *slot = Some(got);
                        }
                    }
                });
            }
        });
        let mut out = Vec::new();
        for (so, slot) in ids.iter().zip(slots) {
            let detail = match slot.into_inner().ok().flatten() {
                Some(Ok(d)) => d,
                Some(Err(_)) | None if skip_failed => continue,
                Some(Err(e)) => return Err(e),
                None => return fail(format!("Myntra API order {so}: not read")),
            };
            let data = if detail["data"].is_object() {
                &detail["data"]
            } else {
                &detail
            };
            for entry in data["orderLineEntries"].as_array().cloned().unwrap_or_default() {
                out.push(order_line(so, &entry));
            }
        }
        Ok(out)
    }
}

/// The accounts' OMSGuru Myntra channels, with MYNTRA_OMSGURU_CHANNELS ("EXIM=64106,...") over them.
pub fn channels(extra: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = CHANNELS.iter().map(|(a, c)| ((*a).into(), (*c).into())).collect();
    for part in extra.split(',') {
        if let Some((k, v)) = part.split_once('=') {
            out.insert(k.trim().to_uppercase(), v.trim().into());
        }
    }
    out
}

/// The API's "22-11-2026 09:18:39" (None when empty or another shape).
pub fn api_time(v: &Value) -> Option<NaiveDateTime> {
    let t = text_of(v);
    if t.is_empty() || v == &json!(0) || v == &json!(false) {
        return None;
    }
    NaiveDateTime::parse_from_str(t.trim(), "%d-%m-%Y %H:%M:%S").ok()
}

/// One order line: only its order fields (no customer data), times as "YYYY-MM-DDTHH:MM:SS".
pub fn order_line(seller_order_id: &str, entry: &Value) -> Value {
    let mut line = serde_json::Map::new();
    line.insert("sellerOrderId".into(), json!(seller_order_id));
    for key in LINE_FIELDS {
        let v = entry.get(key).cloned().unwrap_or(Value::Null);
        let v = if TIME_FIELDS.contains(&key) {
            api_time(&v).map_or(Value::Null, |t| json!(t.format("%Y-%m-%dT%H:%M:%S").to_string()))
        } else {
            v
        };
        line.insert(key.into(), v);
    }
    Value::Object(line)
}

/// The token OMSGuru holds for the account's Myntra channel, read from its channel page now (`page` reads an OMSGuru
/// page: the bots' OMSGuru login). `now` is the run's own clock (naive local, as Python's `datetime.now()`).
pub fn borrowed_token(
    account: &str,
    extra_channels: &str,
    now: NaiveDateTime,
    page: impl FnOnce(&str) -> std::result::Result<String, String>,
) -> Result<String> {
    let Some(cid) = channels(extra_channels).get(&account.to_uppercase()).cloned() else {
        return fail(format!(
            "no OMSGuru Myntra channel for {account} (MYNTRA_OMSGURU_CHANNELS)"
        ));
    };
    let html = page(&format!("{OMSGURU}/channel_companies/edit/{cid}/1/1")).map_err(MyntraApiError)?;
    let doc = Html::parse_document(&html);
    let raw = select_one(root(&doc), r#"[name="data[ChannelCompany][api_token]"]"#)
        .map(|f| {
            attr(f, "value")
                .filter(|v| !v.is_empty())
                .map(String::from)
                .unwrap_or_else(|| text(f))
        })
        .unwrap_or_default();
    let token = if raw.trim().starts_with('{') {
        serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|j| j.get("access_token").cloned())
            .map(|t| text_of(&t))
            .unwrap_or_default()
    } else {
        raw.trim().to_string()
    };
    if token.is_empty() {
        return fail(format!("OMSGuru channel {cid} ({account}) holds no Myntra API token"));
    }
    if let Some(part) = token.split('.').nth(1)
        && let Some(exp) = jwt_exp(part)
        && let Some(end) = DateTime::from_timestamp(exp, 0).map(|t| t.with_timezone(&chrono::Local).naive_local())
        && end <= now
    {
        return fail(format!(
            "OMSGuru's Myntra API token for {account} expired {}",
            end.format("%d %b %Y")
        ));
    }
    Ok(token)
}

fn jwt_exp(part: &str) -> Option<i64> {
    let mut b = part.replace('-', "+").replace('_', "/");
    while !b.len().is_multiple_of(4) {
        b.push('=');
    }
    let raw = ultron_core::wire::unbase64(&b).ok()?;
    let claims: Value = serde_json::from_slice(&raw).ok()?;
    claims["exp"]
        .as_i64()
        .or_else(|| claims["exp"].as_f64().map(|f| f as i64))
}
