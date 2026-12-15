//! Myntra Ads ("Mint Advantage", advertising.myntra.com): PLA spend, revenue and ROI, read only (Python
//! `ultron/workings/portals/myntra_ads.py`).
//!
//! The ads login is the owner's own sign-in, copied from Chrome and kept on the Telegram worker; a run renews its
//! cookies through the boot call and saves them back. Nothing here signs in. Saving the renewed login back to the
//! worker is the one write: it goes through the wire, so the live switch holds it like every other call.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone};
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::wire::{self, Resp, Session, Wire};

use crate::util::{Fields, status_error, text_of};

pub const API: &str = "https://spectrum-advertising-api.myntra.com/api";
pub const SITE: &str = "https://advertising.myntra.com";
const HOST: &str = "spectrum-advertising-api.myntra.com";
pub const KEEP: [&str; 4] = ["erp.at", "erp.rt", "session", "_xsrf"];
pub const PAGE: u32 = 50;
pub const UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const VIEW_CAMPAIGN: &str = "REPORT_VIEW_CAMPAIGN_VIEW_UNSPECIFIED";
pub const VIEW_DAILY: &str = "REPORT_VIEW_DAILY_VIEW";
pub const VIEW_PLACEMENT: &str = "REPORT_VIEW_PLACEMENT_VIEW";
pub const VIEW_ADGROUP: &str = "REPORT_VIEW_ADGROUP_VIEW";
pub const VIEW_STYLE: &str = "REPORT_VIEW_STYLE_VIEW";

static CURL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)(?:-b|--cookie)\s+(?:'(.*?)'|"(.*?)")"#).expect("curl"));
static NEXT_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^cookie[ \t]*\r?\n[ \t]*([^\r\n]+)").expect("next line"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)^[ \t]*cookie:\s*([^'"\r\n]+)"#).expect("header"));

pub fn ist() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 1800).unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC"))
}

#[derive(Debug, thiserror::Error)]
pub enum AdsError {
    /// no ads login saved, or Myntra no longer accepts it: the owner signs in again
    #[error("{0}")]
    SessionExpired(String),
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, AdsError>;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AdAccount {
    pub ad_account: String,
    pub business: String,
    pub name: String,
    pub brands: Vec<String>,
}

/// The ads cookies (erp.at, erp.rt, session, _xsrf, in the order pasted) from what the owner pasted: {"cookie"}
/// JSON, a DevTools Cookie header, a "Copy as cURL" or the bare header.
pub fn parse_cookies(text: &str) -> Fields {
    let mut text = text.trim().to_string();
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => {
            if let Some(c) = v.get("cookie").and_then(Value::as_str) {
                text = c.to_string();
            }
        }
        Err(_) => {
            let hit = CURL
                .captures(&text)
                .and_then(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string()))
                .or_else(|| NEXT_LINE.captures(&text).map(|c| c[1].to_string()))
                .or_else(|| HEADER.captures(&text).map(|c| c[1].to_string()));
            if let Some(h) = hit {
                text = h;
            }
        }
    }
    let mut out = Fields::default();
    for part in text.split(';') {
        let part = part.trim();
        if let Some((name, value)) = part.split_once('=')
            && !name.is_empty()
            && KEEP.contains(&name)
        {
            out.put(name, value);
        }
    }
    out
}

/// The IST day's first (or last) millisecond.
pub fn ms(day: NaiveDate, end: bool) -> i64 {
    let start = ist()
        .from_local_datetime(&day.and_hms_opt(0, 0, 0).unwrap_or_default())
        .single()
        .map_or(0, |t| t.timestamp_millis());
    if end { start + 86_400_000 - 1 } else { start }
}

pub fn day_of(value: &Value) -> Option<NaiveDate> {
    let n = value.as_f64().or_else(|| text_of(value).trim().parse().ok())?;
    DateTime::from_timestamp_millis(n as i64).map(|t| t.with_timezone(&ist()).date_naive())
}

/// A metric as a number: text or number, {direct, indirect, total} (the total), empty = 0.
pub fn num(value: &Value) -> f64 {
    let v = if value.is_object() { &value["total"] } else { value };
    match v {
        Value::Null => 0.0,
        Value::String(t) if t.is_empty() => 0.0,
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        other => text_of(other).trim().parse().unwrap_or(0.0),
    }
}

/// Where the login is kept: the Telegram worker (DASHBOARD_URL, DASHBOARD_TOKEN), else MYNTRA_ADS_SESSION_JSON.
#[derive(Clone, Debug, Default)]
pub struct AdsSettings {
    pub dashboard_url: String,
    pub dashboard_token: String,
    pub session_json: String,
}

impl AdsSettings {
    pub fn from_env() -> Self {
        use ultron_core::config::env;
        Self {
            dashboard_url: env("DASHBOARD_URL", ""),
            dashboard_token: env("DASHBOARD_TOKEN", ""),
            session_json: env("MYNTRA_ADS_SESSION_JSON", ""),
        }
    }
}

fn worker(wire: &Arc<dyn Wire>, st: &AdsSettings, path: &str, body: Option<String>) -> Option<Resp> {
    if st.dashboard_url.is_empty() || st.dashboard_token.is_empty() {
        return None;
    }
    let s = Session::new(wire.clone(), Duration::from_secs(30));
    let mut call = s
        .post(&format!("{}{path}", st.dashboard_url.trim_end_matches('/')))
        .query(&[("portal", "myntra_ads")])
        .header("authorization", &format!("Bearer {}", st.dashboard_token));
    if let Some(b) = body {
        call = call.raw(b.into_bytes()).header("content-type", "application/json");
    }
    match call.send() {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("Myntra Ads login: worker not reached ({e})");
            None
        }
    }
}

/// The login saved on the worker, else MYNTRA_ADS_SESSION_JSON (a local run).
pub fn saved_session(wire: &Arc<dyn Wire>, st: &AdsSettings) -> String {
    match worker(wire, st, "/api/portal-token/read", None) {
        Some(r) if r.status == 200 => r.text(),
        _ => st.session_json.clone(),
    }
}

/// Saves the login back on the worker. `now` is the run's clock (IST).
pub fn save_session(
    wire: &Arc<dyn Wire>,
    st: &AdsSettings,
    cookies: &Fields,
    source: &str,
    now: DateTime<FixedOffset>,
) -> bool {
    let cookie = cookies
        .0
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let body = json!({"savedAt": now.format("%Y-%m-%dT%H:%M:%S%:z").to_string(), "source": source, "cookie": cookie});
    match worker(wire, st, "/api/portal-token", Some(body.to_string())) {
        Some(r) if r.ok() => true,
        r => {
            let code = r.map_or("-".to_string(), |r| r.status.to_string());
            eprintln!("Myntra Ads login not saved on the worker (HTTP {code})");
            false
        }
    }
}

/// One API call as `_call` gets it.
struct Ask<'a> {
    method: &'a str,
    path: &'a str,
    acc: Option<&'a AdAccount>,
    query: &'a [(&'a str, &'a str)],
    body: &'a Option<Value>,
    extra: &'a [(&'a str, &'a str)],
}

pub struct MyntraAds {
    session: Session,
    start: Fields,
    pub user: Value,
    pub accounts: Vec<AdAccount>,
}

impl MyntraAds {
    pub fn new(wire: Arc<dyn Wire>, cookies: &Fields) -> Result<Self> {
        let has = |k: &str| cookies.0.iter().any(|(n, v)| n == k && !v.is_empty());
        if !has("erp.at") && !has("session") {
            return Err(AdsError::SessionExpired(
                "no Myntra Ads login saved (python scripts/myntra/myntra_session.py ADS)".into(),
            ));
        }
        let session = Session::new(wire, Duration::from_secs(60));
        for (k, v) in [
            ("x-myntra-app-name", "mintadvantage"),
            ("x-requested-with", "XMLHttpRequest"),
            ("accept", "application/json"),
            ("origin", SITE),
            ("referer", &format!("{SITE}/")),
            ("user-agent", UA),
        ] {
            session.set_header(k, v);
        }
        for (name, value) in &cookies.0 {
            session.set_cookie(name, value, HOST);
        }
        Ok(Self {
            session,
            start: cookies.clone(),
            user: Value::Null,
            accounts: vec![],
        })
    }

    /// The login as it is now: the boot call renews erp.at / erp.rt / session.
    pub fn cookies(&self) -> Fields {
        let mut out = self.start.clone();
        for (name, value) in self.session.cookies() {
            if KEEP.contains(&name.as_str()) {
                out.put(&name, &value);
            }
        }
        out
    }

    /// Up to `tries` sends while the connection fails (a refused status is an answer), waiting first, 2 x first...
    fn send(&self, ask: &Ask<'_>, tries: u32, first: f64, cap: f64) -> Result<Resp> {
        let Ask {
            method,
            path,
            acc,
            query,
            body,
            extra,
        } = ask;
        let mut n = 1;
        loop {
            let mut c = self.session.request(method, &format!("{API}{path}")).query(query);
            if let Some(a) = acc {
                c = c
                    .header("ad-account-id", &a.ad_account)
                    .header("business-account-id", &a.business);
            }
            for (k, v) in extra.iter() {
                c = c.header(k, v);
            }
            if let Some(b) = body {
                c = c.json(b.clone());
            }
            match c.send() {
                Ok(r) => return Ok(r),
                Err(e) if n < tries && wire::may_resend(&e, true) => {
                    eprintln!("Myntra Ads {path} failed: {e} (attempt {n})");
                    self.session
                        .sleep(Duration::from_secs_f64((first * 2f64.powi(n as i32 - 1)).min(cap)));
                    n += 1;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        acc: Option<&AdAccount>,
        query: &[(&str, &str)],
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> Result<Value> {
        let ask = Ask {
            method,
            path,
            acc,
            query,
            body: &body,
            extra,
        };
        let mut r = self.send(&ask, 3, 5.0, 30.0)?;
        if matches!(r.status, 401 | 403) {
            return Err(AdsError::SessionExpired(format!(
                "Myntra Ads login ended (HTTP {} on {path}): sign in again and run python scripts/myntra/myntra_session.py ADS",
                r.status
            )));
        }
        if r.status >= 500 {
            // one more try: the reporting service answers 5xx at times
            r = self.send(&ask, 2, 20.0, 20.0)?;
        }
        if let Some(e) = status_error(&r) {
            return Err(AdsError::Failed(e));
        }
        let data: Value = serde_json::from_slice(&r.body).map_err(|e| AdsError::Failed(e.to_string()))?;
        let status = if data.is_object() {
            data.get("status").cloned().unwrap_or(json!({}))
        } else {
            json!({})
        };
        let status = if status.is_null() { json!({}) } else { status };
        let kind = status
            .get("statusType")
            .map_or("SUCCESS".to_string(), text_of)
            .to_uppercase();
        if !(kind == "SUCCESS" || kind.is_empty()) {
            // Python shows the status as its dict when it has no message: keys in the order Myntra sent them
            let ordered = serde_json::from_slice::<Head>(&r.body)
                .ok()
                .and_then(|h| h.status)
                .map_or_else(|| py_repr(&status), |o| o.repr());
            let msg = status
                .get("statusMessage")
                .filter(|m| !m.is_null() && *m != &json!(""))
                .map_or(ordered, text_of);
            return Err(AdsError::Failed(format!("Myntra Ads {path}: {msg}")));
        }
        Ok(data)
    }

    /// Renews the login and lists the ad accounts it may open (user.teams).
    pub fn boot(&mut self) -> Result<Vec<AdAccount>> {
        let data = self.call(
            "GET",
            "/boot/mintadvantage",
            None,
            &[],
            None,
            &[("x-myntra-knuth", "yes")],
        )?;
        self.user = data.get("user").cloned().unwrap_or(Value::Null);
        if self.user.as_object().is_none_or(|u| u.is_empty()) {
            return Err(AdsError::SessionExpired(
                "Myntra Ads boot call has no user: the login ended, sign in again".into(),
            ));
        }
        let mut found: Vec<AdAccount> = Vec::new();
        for team in self.user["teams"].as_array().cloned().unwrap_or_default() {
            let mut ids: Vec<(String, String)> = Vec::new();
            for v in team["values"].as_array().cloned().unwrap_or_default() {
                let val = &v["value"];
                if v.is_object() && !val.is_null() && val != &json!("") && val != &json!(0) && val != &json!(false) {
                    let t = text_of(val);
                    let key: String = t.chars().take(2).collect();
                    ids.retain(|(k, _)| *k != key);
                    ids.push((key, t));
                }
            }
            let get = |k: &str| {
                ids.iter()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            let acc = AdAccount {
                ad_account: get("AA"),
                business: get("BA"),
                name: String::new(),
                brands: vec![],
            };
            if !acc.ad_account.is_empty() && !acc.business.is_empty() && !found.contains(&acc) {
                found.push(acc);
            }
        }
        Ok(found)
    }

    pub fn details(&self, acc: &AdAccount) -> Result<AdAccount> {
        let d = self.call(
            "GET",
            "/mint/accounts/ad-account/details",
            Some(acc),
            &[("adAccountId", &acc.ad_account), ("enrichPartnerDetails", "false")],
            None,
            &[],
        )?;
        let d = &d["data"];
        let name = if d["accountName"].is_null() {
            String::new()
        } else {
            text_of(&d["accountName"]).trim().to_string()
        };
        let brands = d["brandCodes"]
            .as_array()
            .map(|b| b.iter().map(text_of).collect())
            .unwrap_or_default();
        Ok(AdAccount {
            ad_account: acc.ad_account.clone(),
            business: acc.business.clone(),
            name,
            brands,
        })
    }

    /// {overall_summary, detailed_summary[], last_updated_*}.
    pub fn summary(&self, acc: &AdAccount, start: NaiveDate, end: NaiveDate) -> Result<Value> {
        let body = json!({"ad_account_id": acc.ad_account, "date_filter": {"start_date": ms(start, false), "end_date": ms(end, true)}});
        Ok(or_empty(
            self.call("POST", "/mint/reporting/getSummary", Some(acc), &[], Some(body), &[])?["data"].clone(),
        ))
    }

    /// Every row of a report view, page by page; `filters` (campaign_id / ad_group_id) narrow it.
    pub fn report(
        &self,
        acc: &AdAccount,
        view: &str,
        start: NaiveDate,
        end: NaiveDate,
        filters: &[(&str, Value)],
    ) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let mut page = 1u32;
        loop {
            let mut body = json!({"ad_account_id": acc.ad_account,
                "pagination_context": {"page_number": page, "page_size": PAGE},
                "date_filter": {"start_date": ms(start, false), "end_date": ms(end, true)}, "report_view": view, "sorting": []});
            for (k, v) in filters {
                body[*k] = v.clone();
            }
            let data = or_empty(
                self.call("POST", "/mint/reporting/getReport", Some(acc), &[], Some(body), &[])?["data"].clone(),
            );
            let level_key = text_of(&data["report_data"]);
            let level = or_empty(data.get(&level_key).cloned().unwrap_or(Value::Null));
            let got: Vec<Value> = level
                .as_object()
                .and_then(|o| o.values().find_map(|v| v.as_array().filter(|a| !a.is_empty()).cloned()))
                .unwrap_or_default();
            let empty = got.is_empty();
            rows.extend(got);
            let total = data["total_records"]
                .as_i64()
                .or_else(|| text_of(&data["total_records"]).parse().ok())
                .unwrap_or(0);
            if empty || rows.len() as i64 >= total {
                return Ok(rows);
            }
            page += 1;
        }
    }

    pub fn wallet(&self, acc: &AdAccount) -> Result<Value> {
        Ok(or_empty(
            self.call(
                "GET",
                "/mint/getWalletSummary",
                Some(acc),
                &[("ad_account_id", &acc.ad_account)],
                None,
                &[],
            )?["data"]
                .clone(),
        ))
    }

    pub fn action_cards(&self, acc: &AdAccount) -> Result<Vec<Value>> {
        let body = json!({"ad_account_id": acc.ad_account, "pagination": {"page": 0, "size": 20}, "filter": {"insightIds": []}});
        let data = self.call("POST", "/mint/khabri/getActionCards", Some(acc), &[], Some(body), &[])?;
        Ok(or_empty(data["data"].clone())["cards"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    }
}

/// Python's `x or {}` for a JSON value.
fn or_empty(v: Value) -> Value {
    match &v {
        Value::Null | Value::Bool(false) => json!({}),
        Value::String(t) if t.is_empty() => json!({}),
        Value::Object(o) if o.is_empty() => json!({}),
        Value::Array(a) if a.is_empty() => json!({}),
        _ => v,
    }
}

/// The answer's status object with its keys in the order sent (serde_json's own map sorts them).
#[derive(serde::Deserialize)]
struct Head {
    #[serde(default)]
    status: Option<Ordered>,
}

struct Ordered(Vec<(String, Value)>);

impl<'de> serde::Deserialize<'de> for Ordered {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Ordered;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut m: M) -> std::result::Result<Ordered, M::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, Value>()? {
                    out.retain(|(n, _): &(String, Value)| *n != k);
                    out.push((k, v));
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(Visit)
    }
}

impl Ordered {
    fn repr(&self) -> String {
        format!(
            "{{{}}}",
            self.0
                .iter()
                .map(|(k, v)| format!("'{k}': {}", py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// Python's `str()` of a small dict of text (the status shown when it has no message).
fn py_repr(v: &Value) -> String {
    match v {
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("'{k}': {}", py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::String(t) => format!("'{t}'"),
        Value::Null => "None".into(),
        Value::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        other => other.to_string(),
    }
}

/// The ads API on the saved login, renewed and saved back; SessionExpired when there is none or it ended.
pub fn connect(wire: &Arc<dyn Wire>, st: &AdsSettings, now: DateTime<FixedOffset>) -> Result<MyntraAds> {
    let cookies = parse_cookies(&saved_session(wire, st));
    let mut ads = MyntraAds::new(wire.clone(), &cookies)?;
    ads.accounts = ads.boot()?;
    let renewed = ads.cookies();
    if renewed.0 != cookies.0 {
        save_session(wire, st, &renewed, "bot", now);
    }
    Ok(ads)
}
