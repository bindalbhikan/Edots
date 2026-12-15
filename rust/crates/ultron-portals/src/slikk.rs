//! Slikk brand dashboard (Python: `ultron.workings.portals.slikk`): the token kept on the Telegram worker, the
//! login by SMS code (read from the Phone OTP sheet's SMS tab), the sales lines and the units by order date.
//!
//! Runs on a [`wire::Session`]: live only with `ULTRON_RUST_LIVE=1`; dry run on a replay (tests/wire_parity.rs).
//! Reading the SMS tab goes through the Sheets API ([`sheet_rows`]); Python reads it with gspread, whose requests
//! are not httpx's, so that one read has no dry run.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::wire::{self, Session, Wire};

use crate::util::{json_of, text_of};

pub const GATEWAY: &str = "https://gateway.api.slikkclub.com/v1/auth";
pub const API: &str = "https://dashboard-api.slikkclub.com";

static OTP_SMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)OTP:?\s*(\d{4,8}).*slikk").expect("otp regex"));

pub fn ist() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 1800).unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC"))
}

#[derive(Debug, thiserror::Error)]
pub enum SlikkError {
    #[error("{0}")]
    Failed(String),
    /// the token was refused (401 / 403)
    #[error("{0}")]
    LoggedOut(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, SlikkError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(SlikkError::Failed(msg.into()))
}

/// Settings the client reads (DASHBOARD_URL, DASHBOARD_TOKEN, SLIKK_COMPANY_ID, SLIKK_MOBILE).
#[derive(Clone, Debug, Default)]
pub struct SlikkSettings {
    pub dashboard_url: String,
    pub dashboard_token: String,
    pub company_id: Option<i64>,
    pub mobile: String,
}

impl SlikkSettings {
    pub fn from_env() -> Self {
        use ultron_core::config::env;
        Self {
            dashboard_url: env("DASHBOARD_URL", ""),
            dashboard_token: env("DASHBOARD_TOKEN", ""),
            company_id: env("SLIKK_COMPANY_ID", "").trim().parse().ok(),
            mobile: env("SLIKK_MOBILE", ""),
        }
    }
}

/// One-off calls (Python's module-level `http.post` / `http.get`: no cookies kept between them).
fn fresh(wire: &Arc<dyn Wire>, timeout: u64) -> Session {
    Session::new(wire.clone(), Duration::from_secs(timeout))
}

// ------------------------------------------------------------------ token kept on the worker

fn worker(wire: &Arc<dyn Wire>, st: &SlikkSettings, path: &str, body: Option<String>) -> Option<wire::Resp> {
    if st.dashboard_url.is_empty() || st.dashboard_token.is_empty() {
        return None;
    }
    let s = fresh(wire, 30);
    let mut call = s
        .post(&format!("{}{path}", st.dashboard_url.trim_end_matches('/')))
        .query(&[("portal", "slikk")])
        .header("authorization", &format!("Bearer {}", st.dashboard_token));
    if let Some(b) = body {
        call = call.raw(b.into_bytes()).header("content-type", "application/json");
    }
    match call.send() {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("Slikk token: worker not reached ({e})");
            None
        }
    }
}

/// The token saved on the worker ({} when none or the worker is not reached).
pub fn saved_token(wire: &Arc<dyn Wire>, st: &SlikkSettings) -> Value {
    match worker(wire, st, "/api/portal-token/read", None) {
        Some(r) if r.status == 200 => serde_json::from_slice(&r.body).unwrap_or(json!({})),
        _ => json!({}),
    }
}

/// Saves the token on the worker. Python writes it with `json.dumps` (", " and ": " between items).
pub fn save_token(wire: &Arc<dyn Wire>, st: &SlikkSettings, data: &[(&str, String)]) {
    let body = format!(
        "{{{}}}",
        data.iter()
            .map(|(k, v)| format!("{}: {}", json!(k), json!(v)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    match worker(wire, st, "/api/portal-token", Some(body)) {
        Some(r) if r.ok() => {}
        _ => eprintln!("Slikk token not saved on the worker (next run asks for a new code)"),
    }
}

/// The access token's end (the JWT's exp; read, not verified).
pub fn expires(token: &str) -> Option<DateTime<FixedOffset>> {
    let part = token.split('.').nth(1)?;
    let mut b = part.replace('-', "+").replace('_', "/");
    while b.len() % 4 != 0 {
        b.push('=');
    }
    let claims: Value = serde_json::from_slice(&wire::unbase64(&b).ok()?).ok()?;
    let exp = match &claims["exp"] {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64))?,
        Value::String(t) => t.trim().parse().ok()?,
        _ => return None,
    };
    Some(Utc.timestamp_opt(exp, 0).single()?.with_timezone(&ist()))
}

// ------------------------------------------------------------------ the SMS code

fn sms_time(text: &str) -> Option<DateTime<FixedOffset>> {
    ["%m/%d/%Y %H:%M:%S", "%d/%m/%Y %H:%M:%S", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(text.trim(), f).ok())
        .and_then(|t| ist().from_local_datetime(&t).single())
}

/// The newest Slikk login code on the SMS tab received at `since` or later (rows: Received At, From, Message).
pub fn otp_in(rows: &[Vec<String>], since: DateTime<FixedOffset>) -> Option<String> {
    let mut found: Option<(DateTime<FixedOffset>, String)> = None;
    for row in rows {
        if row.len() < 3 {
            continue;
        }
        let (Some(at), Some(m)) = (sms_time(&row[0]), OTP_SMS.captures(&row[2])) else {
            continue;
        };
        if at >= since
            && (row[1].to_uppercase().contains("SLKCLB") || row[2].to_lowercase().contains("slikk"))
            && found.as_ref().is_none_or(|(t, _)| at >= *t)
        {
            found = Some((at, m[1].to_string()));
        }
    }
    found.map(|(_, c)| c)
}

/// The last `last` rows of a sheet's tab through the Sheets API (the SMS tab of SMS_SHEET_ID).
pub fn sheet_rows(
    wire: &Arc<dyn Wire>,
    token: &str,
    sheet_id: &str,
    tab: &str,
    last: usize,
) -> Result<Vec<Vec<String>>> {
    let s = fresh(wire, 60);
    let tab = percent_encoding::utf8_percent_encode(tab, percent_encoding::NON_ALPHANUMERIC).to_string();
    let r = s
        .get(&format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{sheet_id}/values/{tab}"
        ))
        .header("authorization", &format!("Bearer {token}"))
        .send()?;
    if !r.ok() {
        return fail(format!("SMS sheet: HTTP {}", r.status));
    }
    let rows: Vec<Vec<String>> = json_of(&r)["values"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|row| {
                    row.as_array()
                        .map(|c| c.iter().map(text_of).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(rows[rows.len().saturating_sub(last)..].to_vec())
}

/// A new token: the code is sent by SMS and read by `sms` (the SMS tab's last rows), polled every `poll` until
/// `wait` has gone by. One code per call, never resent. `device` and `now` are the run's own (Python: uuid4, now).
pub fn login(
    wire: &Arc<dyn Wire>,
    st: &SlikkSettings,
    device: &str,
    now: DateTime<FixedOffset>,
    wait: Duration,
    poll: Duration,
    mut sms: impl FnMut() -> Result<Vec<Vec<String>>>,
) -> Result<BTreeMap<String, String>> {
    let since = now - TimeDelta::seconds(60);
    let s = fresh(wire, 60);
    let r = s
        .post(&format!("{GATEWAY}/dashboard/login"))
        .json(json!({"mobile": st.mobile, "deviceId": device, "otpType": "sms"}))
        .send()?;
    let body = if r.body.is_empty() { json!({}) } else { json_of(&r) };
    if !r.ok() || body.get("success").is_none_or(|v| !truthy(v)) {
        let msg: String = text_of(body.get("message").unwrap_or(&json!("")))
            .chars()
            .take(60)
            .collect();
        return fail(format!("OTP not sent (HTTP {} {msg})", r.status));
    }
    eprintln!("Slikk OTP sent; waiting for it on the Phone OTP sheet");
    let mut waited = Duration::ZERO;
    let otp = loop {
        if let Some(code) = otp_in(&sms()?, since) {
            break code;
        }
        if waited >= wait {
            return fail(format!(
                "no Slikk OTP SMS on the Phone OTP sheet within {} s (phone off, SMS only not on, or the SMS did not come)",
                wait.as_secs()
            ));
        }
        s.sleep(poll);
        waited += poll;
    };
    let r = fresh(wire, 60)
        .post(&format!("{GATEWAY}/verify-otp"))
        .json(json!({"mobile": st.mobile, "deviceId": device, "otp": otp}))
        .send()?;
    let body = if r.body.is_empty() { json!({}) } else { json_of(&r) };
    let data = &body["data"];
    let access = text_of(&data["accessToken"]);
    if !r.ok() || access.is_empty() {
        let msg: String = text_of(body.get("message").unwrap_or(&json!("")))
            .chars()
            .take(60)
            .collect();
        return fail(format!("OTP not accepted (HTTP {} {msg})", r.status));
    }
    let saved = [
        ("accessToken", access.clone()),
        ("refreshToken", text_of(&data["refreshToken"])),
        ("deviceId", device.to_string()),
        ("savedAt", now.format("%Y-%m-%dT%H:%M:%S%:z").to_string()),
    ];
    save_token(wire, st, &saved);
    eprintln!("Slikk logged in; token saved until {:?}", expires(&access));
    Ok(saved.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect())
}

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

// ------------------------------------------------------------------ the dashboard API

pub struct Slikk {
    wire: Arc<dyn Wire>,
    token: String,
    company: Option<i64>,
}

impl Slikk {
    pub fn new(wire: Arc<dyn Wire>, token: &str, company: Option<i64>) -> Self {
        Self {
            wire,
            token: token.into(),
            company,
        }
    }

    /// The access token this client sends.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Three tries on a network failure or a refused status (not 401 / 403), waiting 5 and 10 s.
    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        let s = fresh(&self.wire, 90);
        for n in 1..=3u32 {
            let q: Vec<(String, String)> = query.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
            let sent = s
                .get(&format!("{API}{path}"))
                .query_owned(q)
                .header("authorization", &format!("Bearer {}", self.token))
                .header("accept", "application/json")
                .send();
            let why = match sent {
                Ok(r) if matches!(r.status, 401 | 403) => {
                    return Err(SlikkError::LoggedOut(format!(
                        "Slikk token refused (HTTP {})",
                        r.status
                    )));
                }
                Ok(r) if r.status < 400 => return Ok(json_of(&r)),
                Ok(r) => format!("HTTP {}", r.status),
                Err(e) if wire::may_resend(&e, true) => e.to_string(),
                Err(e) => return Err(e.into()),
            };
            if n == 3 {
                return fail(format!("Slikk {path}: {why}"));
            }
            eprintln!("Slikk {path} failed: {why} (attempt {n})");
            s.sleep(Duration::from_secs((5u64 << (n - 1)).min(30)));
        }
        fail(format!("Slikk {path}: no answer"))
    }

    pub fn company_id(&mut self) -> Result<i64> {
        if let Some(c) = self.company {
            return Ok(c);
        }
        let profile = self.get("/dashboard/user/profile", &[])?;
        let companies = profile["data"]["company"].as_array().cloned().unwrap_or_default();
        if companies.len() != 1 {
            return fail(format!(
                "Slikk profile has {} companies: set SLIKK_COMPANY_ID",
                companies.len()
            ));
        }
        let id = text_of(&companies[0]["id"])
            .parse::<i64>()
            .map_err(|e| SlikkError::Failed(e.to_string()))?;
        self.company = Some(id);
        Ok(id)
    }

    /// The sale lines of the window start .. end (end not included).
    pub fn sales(&mut self, start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>> {
        let company = self.company_id()?;
        let body = self.get(
            "/merchant/sales",
            &[
                ("from", start.to_string()),
                ("to", end.to_string()),
                ("company_id", company.to_string()),
            ],
        )?;
        let Some(lines) = body
            .get("sku_wise_sales_data")
            .and_then(Value::as_object)
            .filter(|_| body["status"] == "success")
        else {
            let text: String = body.to_string().chars().take(80).collect();
            return fail(format!("Slikk sales answer not understood ({text})"));
        };
        let rows: Vec<Value> = lines.values().cloned().collect();
        for row in &rows {
            let ok = row["sku"].is_string()
                && row["order_date"].as_str().is_some_and(plain_date)
                && (row["total_quantity"].is_number()
                    || row["total_quantity"]
                        .as_str()
                        .is_some_and(|q| q.trim().parse::<f64>().is_ok()));
            if !ok {
                let name: String = text_of(&row["sku"]).chars().take(30).collect();
                return fail(format!("Slikk sale line {name} came in another shape"));
            }
        }
        Ok(rows)
    }
}

/// A date as pydantic takes it for a `date` field: the day alone, or the day with a time of exactly midnight.
fn plain_date(text: &str) -> bool {
    let Some(day) = text.get(..10) else { return false };
    if NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() {
        return false;
    }
    let rest = &text[10..];
    let Some(time) = rest.strip_prefix(['T', 't', ' ']) else {
        return rest.is_empty();
    };
    let clock = time.split(['Z', 'z', '+', '-']).next().unwrap_or_default();
    clock.len() >= 5 && clock.chars().all(|c| matches!(c, '0' | ':' | '.'))
}

/// {day: units} by order date for the report days (a day without sale = 0). `today` is the run's own date.
pub fn units_by_day(s: &mut Slikk, days: &[NaiveDate], today: NaiveDate) -> Result<BTreeMap<NaiveDate, i64>> {
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return Ok(BTreeMap::new());
    };
    let end = (*last + TimeDelta::days(2)).min(today + TimeDelta::days(1));
    let mut units: BTreeMap<NaiveDate, i64> = days.iter().map(|d| (*d, 0)).collect();
    for row in s.sales(*first - TimeDelta::days(1), end)? {
        let text = text_of(&row["order_date"]);
        let Ok(d) = NaiveDate::parse_from_str(text.get(..10).unwrap_or_default(), "%Y-%m-%d") else {
            continue;
        };
        if let Some(u) = units.get_mut(&d) {
            let q = row["total_quantity"]
                .as_f64()
                .or_else(|| text_of(&row["total_quantity"]).trim().parse().ok())
                .unwrap_or(0.0);
            *u += q.round_ties_even() as i64;
        }
    }
    Ok(units)
}

/// A client with a working token: the saved one (an hour or more left and accepted), else a new login by SMS code.
pub fn client(
    wire: &Arc<dyn Wire>,
    st: &SlikkSettings,
    now: DateTime<FixedOffset>,
    new_login: impl FnOnce() -> Result<BTreeMap<String, String>>,
) -> Result<Slikk> {
    let saved = saved_token(wire, st);
    let token = text_of(&saved["accessToken"]);
    if !token.is_empty() && expires(&token).is_some_and(|end| end > now + TimeDelta::hours(1)) {
        let mut s = Slikk::new(wire.clone(), &token, st.company_id);
        match s.company_id() {
            Ok(_) => return Ok(s),
            Err(SlikkError::LoggedOut(_)) => eprintln!("Saved Slikk token refused: new login"),
            Err(e) => return Err(e),
        }
    }
    if st.mobile.is_empty() {
        return fail("no Slikk login: SLIKK_MOBILE not set");
    }
    let saved = new_login()?;
    Ok(Slikk::new(
        wire.clone(),
        saved.get("accessToken").map(String::as_str).unwrap_or_default(),
        st.company_id,
    ))
}
