//! Myntra partner portal, pricing side (Python `workings/portals/myntra_pricing.py`): what the Myntra calculator
//! needs. Read only: the approve / opt-in calls change a price and are not here.
//!
//! * recommendations: incentive anchors and TP events per style
//! * terms: Rate Cards > Search (commission, fixed fee, seller marketing) and the account's contract
//! * style / quote: a style's level and the portal's own settlement calculator, its GT fee slabs
//! * the "Logistics & Other Charges Rate Card" PDF in force
//!
//! Runs on the [`MyntraPortal`]'s session: live only with `ULTRON_RUST_LIVE=1` (and, as the rest of the partner
//! portal, a Chrome-like TLS to pass Akamai); dry run on a replay (tests/wire_parity.rs). Python asks in a pool of 4
//! threads; Rust asks one call after another, the same calls.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::myntra_portal::{BASE, MyntraPortal, PortalError, Result, STORE_ID, headers};
use crate::util::py_str;

const PRICING: &str = "https://partnersapi.myntrainfo.com/api/pricing";
/// A style id without an anchor or TP: the plain rate card of a brand and category.
pub const CLEAN_STYLE: i64 = 1;

static RATE_CARD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)logistics\s*&\s*other charges rate card").expect("regex"));
static EFFECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)effective\D*(\d{1,2})\s*(?:st|nd|rd|th)?\s*([a-z]{3})[a-z]*\W*(\d{2,4})").expect("regex")
});

fn head() -> Vec<(&'static str, &'static str)> {
    let mut h: Vec<(&str, &str)> = headers().to_vec();
    h.push(("x-myntra-client-id", "partner-portal"));
    h
}

pub struct Pricing<'a> {
    pub portal: &'a MyntraPortal,
    pub seller: i64,
    pub fulfilment: String,
}

impl<'a> Pricing<'a> {
    pub fn new(portal: &'a MyntraPortal, seller: i64, fulfilment: &str) -> Self {
        Self {
            portal,
            seller,
            fulfilment: fulfilment.into(),
        }
    }

    /// The answer's JSON. A dropped connection, HTTP 5xx / 429 or a page in place of data is asked again (5 tries).
    fn ask(&self, method: &str, url: &str, body: Option<&Value>, query: &[(&str, String)]) -> Result<Value> {
        let what = url.replacen(BASE, "", 1);
        self.portal.retry(
            &what,
            &|_| 5,
            &|n| 3.0 * n as f64,
            &|e| matches!(e, PortalError::PortalDown(_)),
            &mut || {
                let s = self.portal.session();
                let mut c = match method {
                    "POST" => s.post(url),
                    _ => s.get(url),
                };
                let q: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
                c = c.query(&q).headers(&head()).timeout(Duration::from_secs(90));
                if let Some(b) = body {
                    c = c.json(b.clone());
                }
                let r = c.send()?;
                if r.status == 401 || r.status == 403 {
                    return Err(PortalError::SessionExpired(format!(
                        "portal answered HTTP {}: logged out",
                        r.status
                    )));
                }
                if r.status >= 500 || r.status == 429 {
                    return Err(PortalError::PortalDown(format!("HTTP {}", r.status)));
                }
                let Ok(data) = r.json() else {
                    return Err(PortalError::PortalDown(format!(
                        "HTTP {} with a page, not data",
                        r.status
                    )));
                };
                if r.status >= 400 {
                    let msg = match &data {
                        Value::Object(m) => py_str(m.get("statusMessage").unwrap_or(&Value::Null)),
                        other => py_str(other),
                    };
                    return Err(PortalError::Refused(msg.chars().take(200).collect()));
                }
                Ok(data)
            },
        )
    }

    fn rows(v: &Value) -> Vec<Value> {
        v.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
    }

    /// Every recommendation of the account (Pricing > Recommendations), read to the last page.
    pub fn recommendations(&self, size: usize) -> Result<Vec<Value>> {
        let mut out = vec![];
        for page in 0..1000 {
            let rows = Self::rows(&self.ask(
                "POST",
                &format!("{PRICING}/fetchRecommendationsFilter"),
                Some(&json!({"pageIndex": page, "pageSize": size, "tab": "ALL"})),
                &[],
            )?);
            let n = rows.len();
            out.extend(rows);
            if n < size {
                break;
            }
        }
        let wrong: BTreeSet<String> = out
            .iter()
            .map(|x| x.get("sellerId").cloned().unwrap_or(Value::Null))
            .filter(|v| !v.is_null() && v.as_i64() != Some(self.seller))
            .map(|v| crate::util::py_repr(&v))
            .collect();
        if !wrong.is_empty() {
            return Err(PortalError::Failed(format!(
                "recommendations are of seller {{{}}}, not {}",
                wrong.into_iter().collect::<Vec<_>>().join(", "),
                self.seller
            )));
        }
        Ok(out)
    }

    /// (contract id, commission model) of the account.
    pub fn contract(&self) -> Result<(String, String)> {
        let rows = Self::rows(&self.ask(
            "GET",
            &format!(
                "{BASE}/partners/vendorService/contract/v2/{STORE_ID}/STORE/{}/B2C_SELLER",
                self.seller
            ),
            None,
            &[],
        )?);
        let Some(first) = rows.first() else {
            return Err(PortalError::Failed(format!(
                "no Myntra contract for seller {}",
                self.seller
            )));
        };
        let cid = py_str(&first["id"]);
        let term = self
            .terms(&[json!({"_type": "contractinfo", "_entityId": cid})], 50)?
            .into_iter()
            .next()
            .flatten()
            .unwrap_or_else(|| json!({}));
        let model = term.get("model").map(py_str).unwrap_or_default();
        if !crate::util::truthy(term.get("model").unwrap_or(&Value::Null)) {
            return Err(PortalError::Failed(format!(
                "no commission model in the contract of seller {}",
                self.seller
            )));
        }
        Ok((cid, model))
    }

    /// The term of each query, in order; None where Myntra has no such term (code 704). Any other refusal fails.
    pub fn terms(&self, queries: &[Value], batch: usize) -> Result<Vec<Option<Value>>> {
        let mut out = vec![];
        for part in queries.chunks(batch.max(1)) {
            let got = self.ask(
                "POST",
                &format!("{BASE}/terms/search/v2/bulk"),
                Some(&Value::Array(part.to_vec())),
                &[],
            )?;
            let Some(list) = got.as_array().filter(|l| l.len() == part.len()) else {
                return Err(PortalError::Failed("rate card search: unexpected answer".into()));
            };
            for a in list {
                let term = a.get("term").filter(|x| crate::util::truthy(x));
                let e = a.get("exception").cloned().unwrap_or_else(|| json!({}));
                if term.is_none() && e.get("code").and_then(Value::as_i64) != Some(704) {
                    let msg: String = py_str(e.get("message").unwrap_or(&Value::Null))
                        .chars()
                        .take(200)
                        .collect();
                    return Err(PortalError::Failed(format!("rate card search: {msg}")));
                }
            }
            out.extend(list.iter().map(|a| a.get("term").filter(|t| !t.is_null()).cloned()));
        }
        Ok(out)
    }

    /// {commission, fixedfee, sellermarketing} terms valid on `day` of each (brand code, article code, gender).
    pub fn rate_card(&self, combos: &[(&str, &str, &str)], day: NaiveDate) -> Result<Vec<Value>> {
        let (cid, model) = self.contract()?;
        let mut queries = vec![];
        for (brand, article, gender) in combos {
            let when = day.to_string();
            queries.push(
                json!({"_type": "commission", "_entityId": STORE_ID, "brand": brand, "gender": gender,
                                "articleType": article, "_when": when, "model": model}),
            );
            queries.push(
                json!({"_type": "fixedfee", "_entityId": STORE_ID, "brand": brand, "gender": gender,
                                "articleType": article, "_when": when}),
            );
            queries.push(
                json!({"_type": "sellermarketing", "_entityId": cid, "brand": brand, "gender": gender,
                                "articleType": article, "_when": when, "agreementType": "ALL",
                                "additionalClassification": "ALL"}),
            );
        }
        let got = self.terms(&queries, 50)?;
        Ok(got
            .chunks(3)
            .map(|c| {
                let mut m = Map::new();
                for (k, v) in ["commission", "fixedfee", "sellermarketing"].iter().zip(c) {
                    m.insert((*k).into(), v.clone().unwrap_or(Value::Null));
                }
                Value::Object(m)
            })
            .collect())
    }

    /// The style's brand / article codes, level and gender; None when the portal does not know the style.
    pub fn style(&self, style_id: i64) -> Result<Option<Value>> {
        match self.ask(
            "POST",
            &format!("{PRICING}/settlement-pricing/view"),
            Some(&json!({"styleId": style_id})),
            &[],
        ) {
            Ok(v) => Ok(v.get("result").cloned().filter(|r| !r.is_null())),
            Err(PortalError::Refused(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn quote(&self, kind: &str, style: &Value, style_id: i64, value: (&str, Value)) -> Result<Value> {
        let mut body = Map::new();
        for k in [
            "brand",
            "article",
            "articleTypeName",
            "gender",
            "masterCategory",
            "articleLevel",
        ] {
            body.insert(k.into(), style.get(k).cloned().unwrap_or(Value::Null));
        }
        let got = self.portal.retry(
            &format!("{kind} quote"),
            &|_| 3,
            &|n| 2.0 * n as f64,
            &|e| matches!(e, PortalError::PortalDown(_)),
            &mut || {
                let now: DateTime<Utc> =
                    DateTime::from_timestamp_micros((self.portal.time() * 1e6).round() as i64).unwrap_or_default();
                let mut b = body.clone();
                b.insert("styleId".into(), json!(style_id));
                b.insert("mrp".into(), json!(100_000));
                b.insert(
                    "startTime".into(),
                    json!(format!("{}.000Z", now.format("%Y-%m-%dT%H:%M:%S"))),
                );
                let end = now + chrono::Duration::days(180);
                b.insert(
                    "endTime".into(),
                    json!(format!("{}.000Z", end.format("%Y-%m-%dT%H:%M:%S"))),
                );
                b.insert(value.0.into(), value.1.clone());
                let got = self.ask(
                    "POST",
                    &format!("{PRICING}/settlement-pricing/calculate/{kind}"),
                    Some(&Value::Object(b)),
                    &[],
                )?;
                let result = got
                    .get("result")
                    .cloned()
                    .filter(crate::util::truthy)
                    .unwrap_or_else(|| json!({}));
                let split = result
                    .get("fulfillmentBreakdowns")
                    .and_then(|f| f.get(&self.fulfilment))
                    .filter(|x| crate::util::truthy(x))
                    .cloned();
                // now and then an answer without it (MAIN, 8 Dec 2026); asked again it comes
                let Some(Value::Object(mut split)) = split else {
                    return Err(PortalError::PortalDown(format!(
                        "no {} breakdown for style {style_id}",
                        self.fulfilment
                    )));
                };
                let card = result.get("rateCardType").filter(|x| crate::util::truthy(x)).cloned();
                split.insert("card".into(), card.unwrap_or_else(|| json!("")));
                Ok(Value::Object(split))
            },
        );
        got.map_err(|e| match e {
            PortalError::PortalDown(m) => PortalError::Refused(m),
            other => other,
        })
    }

    /// The portal's breakdown (gtaFee, commissionPercentage, fixedFee, settlementAmount, ...) of a selling price.
    pub fn settlement_at(&self, style: &Value, price: f64, style_id: i64) -> Result<Value> {
        let p = if price.fract() == 0.0 {
            json!(price as i64)
        } else {
            json!(price)
        };
        self.quote("CALCULATE_SETTLEMENT_AMOUNT", style, style_id, ("sellingPrice", p))
    }

    /// GT fee of the style's level: [(from this selling price, fee)], each edge found to the rupee.
    pub fn gt_slabs(&self, style: &Value, top: i64, step: i64) -> Result<Vec<(i64, f64)>> {
        let mut seen: BTreeMap<i64, f64> = BTreeMap::new();
        let points: Vec<i64> = (100..=top).step_by(step.max(1) as usize).collect();
        for w in points.windows(2) {
            self.edges(style, w[0], w[1], &mut seen)?;
        }
        let mut out: Vec<(i64, f64)> = vec![];
        for (price, fee) in seen {
            if out.last().is_none_or(|l| l.1 != fee) {
                out.push((if out.is_empty() { 0 } else { price }, fee));
            }
        }
        Ok(out)
    }

    fn fee(&self, style: &Value, price: i64, seen: &mut BTreeMap<i64, f64>) -> Result<f64> {
        if let Some(f) = seen.get(&price) {
            return Ok(*f);
        }
        let got = self.settlement_at(style, price as f64, CLEAN_STYLE)?;
        let f = match got.get("gtaFee") {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(t)) => t.trim().parse().unwrap_or(0.0),
            _ => 0.0,
        };
        seen.insert(price, f);
        Ok(f)
    }

    fn edges(&self, style: &Value, lo: i64, hi: i64, seen: &mut BTreeMap<i64, f64>) -> Result<()> {
        if self.fee(style, lo, seen)? == self.fee(style, hi, seen)? {
            return Ok(());
        }
        let (mut a, mut b) = (lo, hi);
        let at_lo = self.fee(style, lo, seen)?;
        while b - a > 1 {
            let mid = (a + b) / 2;
            if self.fee(style, mid, seen)? == at_lo {
                a = mid;
            } else {
                b = mid;
            }
        }
        self.edges(style, b, hi, seen)
    }

    /// (name, PDF) of the Logistics & Other Charges Rate Card in force on `day` (Charges and Policies).
    pub fn logistics_rate_card(&self, day: NaiveDate) -> Result<(String, Vec<u8>)> {
        let rows = Self::rows(&self.ask(
            "GET",
            &format!("{BASE}/partners/rate-cards/ratecard/user"),
            None,
            &[("storeId", STORE_ID.to_string())],
        )?);
        let card = card_in_force(&rows, day)?;
        let url = py_str(&card["documentURL"]);
        let r = self
            .portal
            .session()
            .get(&format!("{BASE}/file-manager/getDownloadUrl"))
            .query(&[("url", url.as_str())])
            .headers(&head())
            .timeout(Duration::from_secs(90))
            .send()?;
        if r.status != 200 || !r.body.starts_with(b"%PDF") {
            return Err(PortalError::Failed(format!(
                "logistics rate card not downloaded: HTTP {}",
                r.status
            )));
        }
        let name = py_str(&card["name"]);
        let desc = card
            .get("description")
            .filter(|x| crate::util::truthy(x))
            .map(py_str)
            .unwrap_or_default();
        Ok((format!("{} ({})", name.trim(), desc.trim()), r.body))
    }
}

/// The newest enabled logistics rate card whose "Effective 1st Nov'26" is not after `day`.
pub fn card_in_force(rows: &[Value], day: NaiveDate) -> Result<Value> {
    let mut found: Vec<(NaiveDate, f64, &Value)> = vec![];
    for x in rows {
        let desc = x.get("description").and_then(Value::as_str).unwrap_or("");
        let name = x.get("name").and_then(Value::as_str).unwrap_or("");
        let Some(m) = EFFECTIVE.captures(desc) else { continue };
        if !(crate::util::truthy(x.get("enabled").unwrap_or(&Value::Null)) && RATE_CARD.is_match(name)) {
            continue;
        }
        let y: i32 = m[3].parse().unwrap_or(0);
        let year = y + if m[3].len() == 2 { 2000 } else { 0 };
        let d: u32 = m[1].parse().unwrap_or(0);
        let Ok(start) = NaiveDate::parse_from_str(&format!("{d} {} {year}", &m[2]), "%d %b %Y") else {
            return Err(PortalError::Value(format!(
                "time data '{d} {} {year}' does not match format '%d %b %Y'",
                title(&m[2])
            )));
        };
        if start <= day {
            let modified = x.get("lastModifiedOn").and_then(Value::as_f64).unwrap_or(0.0);
            found.push((start, modified, x));
        }
    }
    found
        .into_iter()
        .max_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap_or(std::cmp::Ordering::Equal))
        .map(|f| f.2.clone())
        .ok_or_else(|| PortalError::Failed("no logistics rate card in force on the portal".into()))
}

fn title(t: &str) -> String {
    let mut c = t.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase())
        .unwrap_or_default()
}
