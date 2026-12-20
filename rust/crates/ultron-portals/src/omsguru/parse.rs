//! OMSGuru's pages read into rows (Python: the parsing half of `ultron/portals/omsguru.py`). Every function here
//! takes the page's HTML and gives what Python gives for it; `tests/omsguru_parity.rs` checks that on saved pages
//! against answers written by the Python code itself (`rust/tools/omsguru_golden.py`).

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use chrono::NaiveDateTime;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use scraper::{ElementRef, Html};
use serde::Serialize;
use serde_json::{Value, json};

use super::PENDING_PREFIX;
use super::html::{attr, children, next_sibling, root, select, select_one, text, text_of};

static VIEW_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/orders/view/(\d+)").expect("view id"));
static VIEW_CHANNEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/channel_companies/edit/(\d+)").expect("view channel"));
static RECORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"showing \d+ records out of (\d+)").expect("records"));
static SKU_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Sku Code\s*:\s*(.+?)\s*(?:Category\s*:|$)").expect("sku code"));
static ORDER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"OrderID\s+(\S+)").expect("order id"));
static QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Qty:?\s*(\d+)").expect("qty"));
static IN_BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*([^)]+?)\s*\)").expect("brackets"));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+$").expect("digits"));
static PUSH_FAILED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)error|fail|not allowed|invalid").expect("push failed"));

/// Item statuses OMSGuru uses, longest first so "Cancelled Return Received - RTO" wins over "Cancelled" (the list
/// is Python's, sorted by length the same stable way).
pub static ITEM_STATUSES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut all = vec![
        "Pending",
        "New",
        "Packed",
        "Ready to ship",
        "Shipped",
        "In Transit",
        "Delivered",
        "Return Received - RTV",
        "Return Init - RTV",
        "Cancel Init - RTO",
        "Cancelled Return Received - RTO",
        "Cancelled Before Shipping",
        "Removed Before Shipping",
        "Cancelled",
        "Processing",
        "Return Rejected",
        "Partial Return Received",
        "Partial Cancelled Return Received",
        "Return Received",
        "Return Init",
        "Cancel Init",
        "Cancelled Return Received",
    ];
    // Python: sorted(key=len, reverse=True) keeps equal lengths in their written order
    all.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
    all
});

/// One line of the "Orders" sheet of OMSGuru's All Order Data export.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OrderRow {
    #[serde(rename = "Input Identifier")]
    pub input_identifier: String,
    #[serde(rename = "Internal Order ID")]
    pub internal_order_id: String,
    #[serde(rename = "Channel Order ID")]
    pub channel_order_id: String,
    #[serde(rename = "Sub-Order Internal ID")]
    pub sub_order_internal_id: String,
    #[serde(rename = "SKU Code")]
    pub sku_code: String,
    #[serde(rename = "Qty")]
    pub qty: i64,
    #[serde(rename = "Item Status")]
    pub item_status: String,
    #[serde(rename = "Order Date")]
    pub order_date: String,
    #[serde(rename = "Invoice Date")]
    pub invoice_date: String,
    #[serde(rename = "SLA Date")]
    pub sla_date: String,
    #[serde(rename = "Pack Log")]
    pub pack_log: String,
    #[serde(rename = "Dispatch Log")]
    pub dispatch_log: String,
    #[serde(rename = "AWB / Shipment Tracker")]
    pub awb: String,
    #[serde(rename = "Shipping Company")]
    pub shipping_company: String,
    #[serde(rename = "Warehouse")]
    pub warehouse: String,
    #[serde(rename = "Payment Mode")]
    pub payment_mode: String,
    #[serde(rename = "Channel")]
    pub channel: String,
}

/// One line of the "Status History" sheet.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HistRow {
    #[serde(rename = "Internal Order ID")]
    pub internal_order_id: String,
    #[serde(rename = "Status")]
    pub status: String,
    #[serde(rename = "Timestamp")]
    pub timestamp: String,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct LayoutError(pub String);

fn doc(html: &str) -> Html {
    Html::parse_document(html)
}

/// The list page's "showing n records out of N": N (0 when the page says none).
pub fn records(html: &str) -> u64 {
    let d = doc(html);
    RECORDS
        .captures(&text(root(&d)))
        .and_then(|m| m[1].parse().ok())
        .unwrap_or(0)
}

/// The ?filter= value of the order list: order date window, optionally only some channels (Python
/// `order_filter`: compact JSON, every character but letters, digits and `_.-~` percent-encoded).
pub fn order_filter(start: NaiveDateTime, end: NaiveDateTime, channel_ids: &[String]) -> String {
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~');
    let when = |t: NaiveDateTime| t.format("%m/%d/%Y %I:%M %p").to_string();
    // written by hand: serde_json's map would sort the keys, Python keeps order_date first
    let mut text = format!(r#"{{"order_date":{}"#, json!([when(start), when(end)]));
    if !channel_ids.is_empty() {
        text.push_str(&format!(r#","channel_company_id":{}"#, json!(channel_ids)));
    }
    text.push('}');
    utf8_percent_encode(&ascii_json(&text), KEEP).to_string()
}

/// Python's json.dumps escapes every non-ASCII character as \uXXXX (ensure_ascii).
fn ascii_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// An order list page's address on `base` (BASE_URL).
pub fn list_page_url(base: &str, flt: &str, page: u32) -> String {
    if page == 1 {
        format!("{base}/orders?filter={flt}")
    } else {
        format!("{base}/orders/index/page:{page}?filter={flt}")
    }
}

/// One order list page: (internal order id -> channel order id, in page order; whether a next page is linked).
pub fn list_page(html: &str, page: u32) -> Result<(Vec<(String, String)>, bool), LayoutError> {
    let d = doc(html);
    let top = root(&d);
    let Some(table) = select_one(top, "#order-table") else {
        if select_one(top, "#forceWarehouseSelector").is_some() {
            return Err(LayoutError(
                "OMSGuru asks to select a warehouse first - call set_warehouse()".into(),
            ));
        }
        return Err(LayoutError("Orders table not found - page layout changed?".into()));
    };
    let mut ids: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for tr in select(table, "tr") {
        let Some(a) = select_one(tr, r#"a[href*="/orders/view/"]"#) else {
            continue;
        };
        let Some(m) = VIEW_ID.captures(attr(a, "href").unwrap_or("")) else {
            continue;
        };
        let id = m[1].to_string();
        let co = ORDER_ID
            .captures(&text_of(Some(tr)))
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        if seen.insert(id.clone()) {
            ids.push((id, co));
        }
    }
    let has_next = select_one(top, &format!(r#"a[href*="page:{}"]"#, page + 1)).is_some();
    Ok((ids, has_next))
}

/// Where the order list's SLA Date column is, found by its header.
pub fn sla_column(html: &str) -> Result<usize, LayoutError> {
    let d = doc(html);
    let heads: Vec<String> = select(root(&d), "thead th")
        .into_iter()
        .map(|th| text_of(Some(th)))
        .collect();
    heads
        .iter()
        .position(|h| h == "SLA Date")
        .ok_or_else(|| LayoutError("No SLA Date column on the order list - layout changed?".into()))
}

/// The first item status written in `text` as a whole phrase (no letter right before or after it).
pub fn item_status(text: &str) -> String {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphabetic());
    for st in ITEM_STATUSES.iter() {
        let mut from = 0;
        while let Some(i) = text[from..].find(st) {
            let at = from + i;
            let before = text[..at].chars().next_back();
            let after = text[at + st.len()..].chars().next();
            if !letter(before) && !letter(after) {
                return (*st).to_string();
            }
            from = at + text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    String::new()
}

fn dl_map(container: Option<ElementRef<'_>>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(container) = container else { return out };
    for dt in select(container, "dt") {
        let dd = next_sibling(dt, "dd");
        let key = text_of(Some(dt)).trim_end_matches(':').trim().to_lowercase();
        if !key.is_empty() && !out.contains_key(&key) {
            out.insert(key, text_of(dd));
        }
    }
    out
}

/// An order page: its lines (one per item; one empty line when it lists none) and its status history.
pub fn order_page(html: &str, order_id: &str) -> Result<(Vec<OrderRow>, Vec<HistRow>), LayoutError> {
    let d = doc(html);
    let top = root(&d);
    if select_one(top, "#ClientIndexForm").is_some() {
        return Err(LayoutError("Got the login page instead of the order page".into()));
    }
    let details = select_one(top, "#tab-details").unwrap_or(top);
    let mut info: BTreeMap<String, String> = BTreeMap::new();
    let mut blocks = select(details, ".row.separateBlock");
    if blocks.is_empty() {
        blocks.push(details);
    }
    for block in blocks {
        for (k, v) in dl_map(Some(block)) {
            info.entry(k).or_insert(v);
        }
    }
    let get = |k: &str| info.get(k).cloned().unwrap_or_default();
    let mut shipping_co = get("shipping company");
    if let Some(pop) = select_one(top, "#popover_shipment") {
        shipping_co = dl_map(Some(pop))
            .get("shipping company")
            .cloned()
            .unwrap_or(shipping_co);
    }
    let tracker = get("shipment tracker");
    if shipping_co.is_empty() {
        shipping_co = IN_BRACKETS
            .captures(&tracker)
            .map(|m| m[1].to_string())
            .unwrap_or_default();
    }
    let invoice = get("invoice number");
    let channel_order = get("order");
    let key = if !invoice.is_empty() {
        invoice
    } else {
        format!(
            "{PENDING_PREFIX}{}",
            if channel_order.is_empty() {
                order_id
            } else {
                &channel_order
            }
        )
    };
    let base = OrderRow {
        input_identifier: key,
        internal_order_id: order_id.to_string(),
        channel_order_id: channel_order.clone(),
        sub_order_internal_id: String::new(),
        sku_code: String::new(),
        qty: 1,
        item_status: String::new(),
        order_date: get("order date"),
        invoice_date: get("invoice date"),
        sla_date: get("sla date"),
        pack_log: get("pack log"),
        dispatch_log: get("dispatch log"),
        awb: tracker,
        shipping_company: shipping_co,
        warehouse: get("warehouse"),
        payment_mode: get("payment mode"),
        channel: get("channel"),
    };

    let mut items = Vec::new();
    for tr in select(top, "#order-items tbody tr[data-id]") {
        let cells = children(tr, &["td"]);
        let row_text = text_of(Some(tr));
        let qty = QTY.captures(&row_text).and_then(|m| m[1].parse().ok()).unwrap_or(1);
        let sku_text = cells.get(1).map(|c| text_of(Some(*c))).unwrap_or_default();
        items.push(OrderRow {
            sub_order_internal_id: attr(tr, "data-id").unwrap_or("").to_string(),
            sku_code: sku_text.split(" - ").next().unwrap_or("").trim().to_string(),
            qty,
            item_status: item_status(&row_text),
            ..base.clone()
        });
    }
    if items.is_empty() {
        items.push(OrderRow {
            sub_order_internal_id: order_id.to_string(),
            ..base
        });
    }

    let mut hist = Vec::new();
    let mut seen = HashSet::new();
    for table in select(top, "table") {
        let Some(first) = select_one(table, "tr") else { continue };
        let head: Vec<String> = children(first, &["th", "td"])
            .into_iter()
            .map(|c| text_of(Some(c)).to_lowercase())
            .collect();
        if head.len() < 2 || head[0] != "status" || head[1] != "timestamp" {
            continue;
        }
        for tr in select(table, "tr").into_iter().skip(1) {
            let c: Vec<String> = children(tr, &["td", "th"])
                .into_iter()
                .map(|x| text_of(Some(x)))
                .collect();
            if c.len() >= 2 && !c[0].is_empty() && seen.insert((c[0].clone(), c[1].clone())) {
                hist.push(HistRow {
                    internal_order_id: order_id.to_string(),
                    status: c[0].clone(),
                    timestamp: c[1].clone(),
                });
            }
        }
    }
    Ok((items, hist))
}

/// The listings of one UnManaged page: {id, channel, listing, listing_sku, sku}. A product's SKU code is on its
/// first listing's row only.
pub fn unmanaged_rows(html: &str) -> Vec<BTreeMap<&'static str, String>> {
    let d = doc(html);
    let mut out = Vec::new();
    let mut code_of: BTreeMap<String, String> = BTreeMap::new();
    for tr in select(root(&d), "tr.hasChild") {
        let listing = select_one(tr, "input.cListingId");
        let name = select_one(tr, "input.cSkuName");
        let key = select_one(tr, r#"input[name$="[channel_company_sku_id]"]"#);
        let link = select_one(tr, "a.PageUrl");
        let img = select_one(tr, "a.PageUrl img");
        let (Some(listing), Some(key), Some(link), Some(img)) = (listing, key, link, img) else {
            continue;
        };
        let product = attr(link, "data-id").unwrap_or("").to_string();
        if let Some(m) = SKU_CODE.captures(&text_of(Some(tr))) {
            code_of.insert(product.clone(), m[1].to_string());
        }
        let sku = name.and_then(|n| attr(n, "value")).unwrap_or("").to_string();
        let title = attr(img, "title").unwrap_or("");
        let channel = title.strip_suffix(&format!(" - {sku}")).unwrap_or(title).to_string();
        out.push(BTreeMap::from([
            ("id", attr(key, "value").unwrap_or("").to_string()),
            ("channel", channel),
            ("listing", attr(listing, "value").unwrap_or("").to_string()),
            ("listing_sku", sku),
            ("sku", code_of.get(&product).cloned().unwrap_or_default()),
        ]));
    }
    out
}

/// Whether an UnManaged page links the next one.
pub fn unmanaged_has_next(html: &str, next_page: u32) -> bool {
    let d = doc(html);
    select_one(root(&d), &format!(r#"a[href*="/index/0/page:{next_page}"]"#)).is_some()
}

/// One Channel Listings > Failed page: (rows, whether the page after `page` is linked).
pub fn failed_listings(html: &str, page: u32) -> (Vec<BTreeMap<&'static str, String>>, bool, bool) {
    let d = doc(html);
    let top = root(&d);
    let rows = select(top, "table tbody > tr");
    let mut out = Vec::new();
    for tr in &rows {
        let tds: Vec<String> = children(*tr, &["td"]).into_iter().map(|td| text_of(Some(td))).collect();
        if tds.len() >= 7 {
            out.push(BTreeMap::from([
                ("channel", tds[1].clone()),
                ("listing", tds[2].clone()),
                ("listing_sku", tds[3].clone()),
                ("sku", tds[4].clone()),
                ("qty", tds[5].clone()),
                ("failure", tds[6].clone()),
            ]));
        }
    }
    let has_next = select_one(top, &format!(r#"a[href*="page:{}"]"#, page + 1)).is_some();
    (out, !rows.is_empty(), has_next)
}

/// One channel of Channel > List Channels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub channel: String,
    pub account: String,
    pub inventory_sync: bool,
    pub status: String,
    pub active: bool,
}

/// The channels of one List Channels tab; `first_tab`: the Active tab, whose rows have no Status column.
pub fn channels(html: &str, first_tab: bool) -> Vec<Channel> {
    let d = doc(html);
    let top = root(&d);
    let head: Vec<String> = select(top, "table thead th")
        .into_iter()
        .map(|th| text_of(Some(th)))
        .collect();
    let mut col: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, h) in head.iter().enumerate() {
        col.insert(h.as_str(), i); // a repeated header: the last one, as Python's dict
    }
    let mut out = Vec::new();
    for tr in select(top, "table tbody tr") {
        let Some(a) = select_one(tr, r#"a[href*="/channel_companies/edit/"]"#) else {
            continue;
        };
        let Some(m) = VIEW_CHANNEL.captures(attr(a, "href").unwrap_or("")) else {
            continue;
        };
        let cells: Vec<String> = select(tr, "td").into_iter().map(|td| text_of(Some(td))).collect();
        let cell = |name: &str| col.get(name).and_then(|i| cells.get(*i)).cloned().unwrap_or_default();
        let mut status = cell("Status");
        if status.is_empty() && first_tab {
            status = "Active".into();
        }
        out.push(Channel {
            id: m[1].to_string(),
            name: cell("Name"),
            channel: cell("Channel"),
            account: cell("Email / UserID / Site"),
            inventory_sync: cell("Inventory Sync Enabled").to_uppercase() == "YES",
            active: status.to_uppercase() == "ACTIVE",
            status,
        });
    }
    out
}

/// Warehouse id -> name from the warehouse picker (empty when the page has none).
pub fn warehouses(html: &str) -> BTreeMap<String, String> {
    let d = doc(html);
    let top = root(&d);
    let picker = select_one(top, "#forceWarehouseSelector")
        .or_else(|| select_one(top, r#"select[id*="arehouse" i], select[name*="arehouse" i]"#));
    let mut out = BTreeMap::new();
    for o in picker.map(|p| select(p, "option")).unwrap_or_default() {
        let value = attr(o, "value").unwrap_or("");
        if DIGITS.is_match(value) {
            out.insert(value.to_string(), text_of(Some(o)));
        }
    }
    out
}

/// The warehouse picker's (id, name) in page order, as Python's dict keeps them (an id twice: first place, last name).
pub fn warehouse_list(html: &str) -> Vec<(String, String)> {
    let d = doc(html);
    let top = root(&d);
    let picker = select_one(top, "#forceWarehouseSelector")
        .or_else(|| select_one(top, r#"select[id*="arehouse" i], select[name*="arehouse" i]"#));
    let mut out: Vec<(String, String)> = Vec::new();
    for o in picker.map(|p| select(p, "option")).unwrap_or_default() {
        let value = attr(o, "value").unwrap_or("");
        if DIGITS.is_match(value) {
            match out.iter_mut().find(|(k, _)| k == value) {
                Some(slot) => slot.1 = text_of(Some(o)),
                None => out.push((value.to_string(), text_of(Some(o)))),
            }
        }
    }
    out
}

/// The search box's answer: the internal order ids that match (an AWB only when its label is the term, any case).
pub fn search_hits(body: &str, term: &str, kind: &str) -> Result<Vec<String>, LayoutError> {
    if body.trim().is_empty() {
        return Ok(Vec::new()); // OMSGuru's answer for no match
    }
    let hits: Value = serde_json::from_str(body)
        .map_err(|_| LayoutError("OMSGuru search answered no JSON (the login or an error page)".into()))?;
    let id_text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let truthy = |v: &Value| match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Bool(true) => true,
    };
    let mut out = Vec::new();
    for h in hits.as_array().into_iter().flatten() {
        let Some(obj) = h.as_object() else { continue };
        let Some(id) = obj.get("id").filter(|v| truthy(v)) else {
            continue;
        };
        if kind == "AWB" {
            let label = obj.get("label").map(id_text).unwrap_or_default();
            if label.to_uppercase() != term.to_uppercase() {
                continue;
            }
        }
        out.push(id_text(id));
    }
    Ok(out)
}

/// The form inputs (name -> value) and action of the first form matching `css`.
pub fn form(html: &str, css: &str) -> Option<(String, Vec<(String, String)>)> {
    let d = doc(html);
    let f = select_one(root(&d), css)?;
    let inputs = select(f, "input[name]")
        .into_iter()
        .map(|i| {
            (
                attr(i, "name").unwrap_or("").to_string(),
                attr(i, "value").unwrap_or("").to_string(),
            )
        })
        .collect();
    Some((attr(f, "action").unwrap_or("").to_string(), inputs))
}

/// The message OMSGuru shows after Push Inventory: the first flash text on the answer page that was not already
/// on the channel's page before (site-wide banners are not the push result). An error message is an error.
pub fn push_message(before: &str, after: &str) -> Result<String, LayoutError> {
    const FLASH: &str = "#flashMessage, .alert, .message, .error-message";
    let b = doc(before);
    let banners: HashSet<String> = select(root(&b), FLASH).into_iter().map(|e| text_of(Some(e))).collect();
    let a = doc(after);
    let msg = select(root(&a), FLASH)
        .into_iter()
        .map(|e| text_of(Some(e)))
        .find(|t| !t.is_empty() && !banners.contains(t))
        .unwrap_or_default();
    if PUSH_FAILED.is_match(&msg) {
        return Err(LayoutError(format!(
            "Push Inventory: {}",
            msg.chars().take(200).collect::<String>()
        )));
    }
    Ok(msg)
}

/// Download links on an exports page, and the text of the list item each sits in.
pub fn download_links(html: &str) -> Vec<(String, String)> {
    let d = doc(html);
    select(root(&d), r#"a[href*="/orders/download/"]"#)
        .into_iter()
        .map(|a| {
            let item = super::html::parent_of(a, "li").unwrap_or(a);
            (attr(a, "href").unwrap_or("").to_string(), text(item))
        })
        .collect()
}

/// The login page's error text, when a login failed.
pub fn login_error(html: &str) -> String {
    let d = doc(html);
    let msg = text_of(select_one(root(&d), ".alert, .error-message, #flashMessage"));
    if msg.is_empty() { "unknown reason".into() } else { msg }
}

/// The CSRF token a logged-in page carries.
pub fn csrf_token(html: &str) -> Option<String> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"name="csrf-token" content="([^"]+)""#).expect("csrf"));
    TOKEN.captures(html).map(|m| m[1].to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn warehouse_list_keeps_page_order() {
        let html = r#"<select id="forceWarehouseSelector"><option value="">pick</option><option value="9">B</option><option value="3">A</option><option value="9">B2</option></select>"#;
        assert_eq!(
            super::warehouse_list(html),
            vec![("9".to_string(), "B2".to_string()), ("3".to_string(), "A".to_string())]
        );
    }

    use super::*;

    #[test]
    fn longest_status_wins() {
        assert_eq!(
            item_status("x Cancelled Return Received - RTO y"),
            "Cancelled Return Received - RTO"
        );
        assert_eq!(item_status("Status: Cancelled"), "Cancelled");
        assert_eq!(item_status("NewDelhi"), "");
        assert_eq!(item_status("is New today"), "New");
    }

    #[test]
    fn filter_encoding() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("time");
        let f = order_filter(
            t("2026-12-01 00:00"),
            t("2026-12-08 13:30"),
            &["12".into(), "34".into()],
        );
        assert_eq!(
            f,
            "%7B%22order_date%22%3A%5B%2212%2F01%2F2026%2012%3A00%20AM%22%2C%2212%2F08%2F2026%2001%3A30%20PM%22%5D%2C%22channel_company_id%22%3A%5B%2212%22%2C%2234%22%5D%7D"
        );
    }
}
