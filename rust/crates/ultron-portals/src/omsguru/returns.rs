//! OMSGuru order lookups for returns still open (Python `ultron/workings/portals/omsguru_returns.py`): search an
//! identifier, open the order page, read each item's return status and its "Return Log" line. Reads only: every
//! call is a GET (the search box and the order page), so nothing here needs the live switch beyond the client's own.
//!
//! The lookups are written against [`Orders`] so they run the same on the real client and on a test's pages.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use chrono::NaiveDate;
use regex::Regex;
use scraper::Html;
use serde::Serialize;
use serde_json::{Value, json};

use super::client::{Client, OmsGuruError};
use super::html::{children, next_sibling, root, select, select_one, text, text_of};
use super::parse::item_status;

type Result<T> = std::result::Result<T, OmsGuruError>;

static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("spaces"));
static QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Qty:\s*\d+\s+").expect("qty"));
static RETURN_LOG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Return Log\s+(RT\d+)\s*\(\s*(\d{4}-\d{2}-\d{2})\s*\)").expect("return log"));
static RETURN_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(Partial Cancelled Return Received|Cancelled Return Received|Partial Return Received|Return Received|Return Rejected|Return Init|Cancel Init)\s+Return (?:Reason|Comments)",
    )
    .expect("return label")
});
static TRACKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([A-Za-z0-9]+)\s*(?:\(\s*([^)]+?)\s*\))?").expect("tracker"));

pub const RECEIVED_LABELS: [&str; 4] = [
    "Partial Cancelled Return Received",
    "Cancelled Return Received",
    "Partial Return Received",
    "Return Received",
];

/// The report adds a brand prefix (LEA-/LA-/FSH-/MUR-...) that OMSGuru does not have.
pub fn same_sku(report_sku: &str, oms_sku: &str) -> bool {
    let (a, b) = (report_sku.to_uppercase(), oms_sku.to_uppercase());
    !a.is_empty() && !b.is_empty() && (a == b || a.ends_with(&format!("-{b}")))
}

/// One item of an order page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub sku: String,
    pub status: String,
    /// the Return Log id (RT...) once the warehouse booked the return in, else ""
    pub log: String,
    #[serde(serialize_with = "as_datetime")]
    pub received_on: Option<NaiveDate>,
}

/// The order's forward AWB, its carrier and the latest status of its history.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Order {
    pub forward_awb: String,
    pub carrier: String,
    pub latest: String,
}

/// Python keeps the receipt day as a datetime: written as "YYYY-MM-DDT00:00:00".
fn as_datetime<S: serde::Serializer>(d: &Option<NaiveDate>, s: S) -> std::result::Result<S::Ok, S::Error> {
    match d {
        Some(d) => s.serialize_str(&format!("{}T00:00:00", d.format("%Y-%m-%d"))),
        None => s.serialize_none(),
    }
}

/// Python's `str.split(" ")[0]` of the stripped text before the first " - ".
fn first_word(seg: &str) -> String {
    seg.split(" - ")
        .next()
        .unwrap_or_default()
        .trim()
        .split(' ')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The items and the order of one order page; the login page is an error (the session was lost).
pub fn parse_order_page(page: &str) -> Result<(Vec<Item>, Order)> {
    let doc = Html::parse_document(page);
    let top = root(&doc);
    if select_one(top, "#ClientIndexForm").is_some() {
        return Err(OmsGuruError::Failed(
            "Got the login page instead of the order page".into(),
        ));
    }
    let mut info: HashMap<String, String> = HashMap::new();
    for dt in select(select_one(top, "#tab-details").unwrap_or(top), "dt") {
        let key = text_of(Some(dt)).trim_end_matches(':').trim().to_lowercase();
        info.entry(key).or_insert_with(|| text_of(next_sibling(dt, "dd")));
    }
    let get = |k: &str| info.get(k).cloned().unwrap_or_default();
    let tracker_text = get("shipment tracker");
    let tracker = TRACKER.captures(&tracker_text);
    let mut latest = String::new();
    for table in select(top, "table") {
        let first = select_one(table, "tr");
        let head: Vec<String> = first
            .map(|f| {
                children(f, &["th", "td"])
                    .into_iter()
                    .map(|c| text_of(Some(c)).to_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        if head.len() >= 2 && head[0] == "status" && head[1] == "timestamp" {
            if let Some(row) = select(table, "tr").get(1) {
                latest = text_of(select_one(*row, "td, th"));
            }
            break;
        }
    }
    let group = |n: usize| tracker.as_ref().and_then(|c| c.get(n)).map(|m| m.as_str().to_string());
    let order = Order {
        forward_awb: group(1).unwrap_or_default(),
        carrier: group(2)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| get("shipping company")),
        latest,
    };

    let items_box = select_one(top, "#order-items").unwrap_or(top);
    let all = SPACES.replace_all(&text(items_box), " ").to_string();
    let items = QTY
        .split(&all)
        .skip(1)
        .map(|seg| {
            let log = RETURN_LOG.captures(seg);
            let status = match RETURN_LABEL.captures(seg) {
                Some(c) => c[1].to_string(),
                None => item_status(&seg.chars().take(300).collect::<String>()),
            };
            Item {
                sku: first_word(seg),
                status,
                log: log.as_ref().map(|c| c[1].to_string()).unwrap_or_default(),
                received_on: log
                    .as_ref()
                    .and_then(|c| NaiveDate::parse_from_str(&c[2], "%Y-%m-%d").ok()),
            }
        })
        .collect();
    Ok((items, order))
}

/// What the lookups need of OMSGuru: the search box and an order's page.
pub trait Orders: Sync {
    fn search(&self, term: &str, kind: &str) -> Result<Vec<String>>;
    fn order_page(&self, order_id: &str) -> Result<String>;
    fn workers(&self) -> usize {
        1
    }
}

impl Orders for Client {
    fn search(&self, term: &str, kind: &str) -> Result<Vec<String>> {
        Client::search(self, term, kind)
    }

    fn order_page(&self, order_id: &str) -> Result<String> {
        Ok(self
            .get(&format!("{}/orders/view/{order_id}", self.base), &[], false)?
            .text())
    }

    fn workers(&self) -> usize {
        self.workers
    }
}

/// What OMSGuru knows about one return.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    pub status: String,
    pub forward_awb: String,
    pub carrier: String,
    /// a row of the old "AJIO RETURN SHEET OMS GURU" layout when the warehouse booked the return in
    pub received_row: Option<Value>,
}

/// Return lookups on one OMSGuru client; each order page is read once per run.
pub struct ReturnLookup<'a, O: Orders> {
    pub orders: &'a O,
    pages: Mutex<HashMap<String, (Vec<Item>, Order)>>,
}

/// A return's identifier as Python's `str(term or "")`.
fn term(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(t) => t.clone(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        Value::Bool(true) => "True".into(),
        other => other.to_string(),
    }
}

impl<'a, O: Orders> ReturnLookup<'a, O> {
    pub fn new(orders: &'a O) -> Self {
        Self {
            orders,
            pages: Mutex::new(HashMap::new()),
        }
    }

    pub fn order(&self, order_id: &str) -> Result<(Vec<Item>, Order)> {
        if let Some(hit) = self.pages.lock().ok().and_then(|p| p.get(order_id).cloned()) {
            return Ok(hit);
        }
        let hit = parse_order_page(&self.orders.order_page(order_id)?)?;
        if let Ok(mut p) = self.pages.lock() {
            p.insert(order_id.to_string(), hit.clone());
        }
        Ok(hit)
    }

    /// The AJIO lookup. ret: {return_awb, forward_awb, order_id, sku, invoice}; None when no order matches.
    pub fn lookup(&self, ret: &Value) -> Result<Option<Found>> {
        let mut ids = Vec::new();
        for (key, kind) in [("return_awb", "AWB"), ("forward_awb", "AWB"), ("order_id", "order")] {
            ids = self.orders.search(&term(&ret[key]), kind)?;
            if !ids.is_empty() {
                break;
            }
        }
        let sku = term(&ret["sku"]);
        let mut best: Option<Found> = None;
        for oid in &ids {
            let (items, order) = self.order(oid)?;
            for item in items {
                if !same_sku(&sku, &item.sku) {
                    continue;
                }
                let received = (!item.log.is_empty()).then(|| {
                    let status = if RECEIVED_LABELS.contains(&item.status.as_str()) {
                        item.status.clone()
                    } else {
                        "Return Received".into()
                    };
                    let day = item.received_on.map(|d| format!("{}T00:00:00", d.format("%Y-%m-%d")));
                    let fwd = if order.forward_awb.is_empty() {
                        ret["forward_awb"].clone()
                    } else {
                        json!(order.forward_awb)
                    };
                    json!({
                        "Return Log ID": item.log, "Channel Name": "AJIO (order lookup)",
                        "Invoice Number": ret["invoice"], "Order Number": ret["order_id"],
                        "Item SkuCode": item.sku, "Return Tracker": ret["return_awb"],
                        "FWD Tracker": fwd, "Order Status": status, "Received On": day, "DATE": day,
                    })
                });
                let status = match &received {
                    Some(r) => term(&r["Order Status"]),
                    None if !item.status.is_empty() => item.status.clone(),
                    None => order.latest.clone(),
                };
                let found = Found {
                    status,
                    forward_awb: order.forward_awb.clone(),
                    carrier: order.carrier.clone(),
                    received_row: received.clone(),
                };
                if received.is_some() {
                    return Ok(Some(found));
                }
                best.get_or_insert(found);
            }
        }
        if best.is_none()
            && let Some(first) = ids.first()
        {
            // the order is found but no item has this SKU: still good for the forward AWB
            let (_, order) = self.order(first)?;
            best = Some(Found {
                status: String::new(),
                forward_awb: order.forward_awb,
                carrier: order.carrier,
                received_row: None,
            });
        }
        Ok(best)
    }

    /// The Myntra SPF lookup (its master has no SKU: any returned item of the order counts). ret: {forward_awb,
    /// return_awb, order_id}. Some((status, received)) or None when no order matches.
    pub fn myntra_lookup(&self, ret: &Value) -> Result<Option<(String, bool)>> {
        let mut ids = Vec::new();
        for (key, kind) in [("forward_awb", "AWB"), ("return_awb", "AWB"), ("order_id", "order")] {
            let t = term(&ret[key]);
            if !t.is_empty() {
                ids = self.orders.search(&t, kind)?;
                if !ids.is_empty() {
                    break;
                }
            }
        }
        let mut status = String::new();
        for oid in &ids {
            let (items, order) = self.order(oid)?;
            for item in items {
                if !item.log.is_empty() {
                    return Ok(Some(("Return Received OMSGuru".into(), true)));
                }
                if status.is_empty() {
                    status = if item.status.is_empty() {
                        order.latest.clone()
                    } else {
                        item.status.clone()
                    };
                }
            }
        }
        Ok((!ids.is_empty()).then_some((status, false)))
    }

    /// `lookup` for many returns on the client's workers, in the order of `returns`: (the returns OMSGuru knows with
    /// what it knows, the returns whose lookup failed: nothing is known of those).
    pub fn lookup_many<T: Send>(
        &self,
        returns: &[Value],
        one: impl Fn(&Self, &Value) -> Result<Option<T>> + Sync,
    ) -> (Vec<(Value, T)>, Vec<Value>) {
        let next = AtomicUsize::new(0);
        let slots: Vec<Mutex<Option<Result<Option<T>>>>> = returns.iter().map(|_| Mutex::new(None)).collect();
        std::thread::scope(|scope| {
            for _ in 0..self.orders.workers().max(1).min(returns.len().max(1)) {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(ret) = returns.get(i) else { break };
                        let got = one(self, ret);
                        if let Ok(mut s) = slots[i].lock() {
                            *s = Some(got);
                        }
                    }
                });
            }
        });
        let (mut found, mut failed) = (Vec::new(), Vec::new());
        for (ret, slot) in returns.iter().zip(slots) {
            match slot.into_inner().ok().flatten() {
                Some(Ok(Some(res))) => found.push((ret.clone(), res)),
                Some(Ok(None)) => {}
                Some(Err(e)) => {
                    eprintln!("WARNING OMSGuru lookup failed: {e}");
                    failed.push(ret.clone());
                }
                None => failed.push(ret.clone()),
            }
        }
        eprintln!(
            "INFO OMSGuru: {} returns looked up, {} found, {} failed",
            returns.len(),
            found.len(),
            failed.len()
        );
        (found, failed)
    }
}

/// Myntra SPF's OMSGuru statuses (Python `myntra_spf.pipeline.oms_statuses`): key -> status for every open return
/// OMSGuru knows with a status; the keys whose lookup failed (no claim on those today), and the report's note.
pub fn myntra_statuses<O: Orders>(
    lookup: &ReturnLookup<'_, O>,
    wanted: &[(String, Value)],
) -> (std::collections::BTreeMap<String, String>, Vec<String>, Vec<String>) {
    let returns: Vec<Value> = wanted
        .iter()
        .map(|(k, v)| {
            let mut r = v.clone();
            if let Some(o) = r.as_object_mut() {
                o.insert("key".into(), json!(k));
            }
            r
        })
        .collect();
    let (found, failed) = lookup.lookup_many(&returns, |l, r| l.myntra_lookup(r));
    let mut notes = Vec::new();
    let unread: Vec<String> = failed.iter().map(|r| term(&r["key"])).collect();
    if !failed.is_empty() {
        notes.push(format!(
            "OMSGuru: {} of {} lookups failed: no SPF claim on those returns today",
            failed.len(),
            wanted.len()
        ));
    }
    let statuses = found
        .into_iter()
        .filter(|(_, (s, _))| !s.is_empty())
        .map(|(r, (s, _))| (term(&r["key"]), s))
        .collect();
    (statuses, unread, notes)
}
