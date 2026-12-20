//! The OMSGuru session (Python: `OmsGuruClient`).
//!
//! Reads (GET) are tried again as Python does: a server error (5xx, 429) or a dropped connection up to 7 times,
//! any other refusal 3 times, waiting 3, 6, 12, 24, 48, 60 s. A POST that changes something (the login, Push
//! Inventory, an export request) is sent once: after a timeout OMSGuru may already have acted on it.

use std::io::Read;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use chrono::{NaiveDateTime, TimeDelta};
use polars::prelude::{Column, DataFrame, NamedFrom, Series};
use reqwest::blocking::Client as Http;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderValue, ORIGIN, REFERER, USER_AGENT};
use ultron_core::config::env;
use ultron_core::retry::{Policy, retry_with};

use super::parse::{self, HistRow, LayoutError, OrderRow};
use super::{BASE_URL, LIST_CAP, LIST_DAYS, MAX_PAGES, UA};

#[derive(Debug, thiserror::Error)]
pub enum OmsGuruError {
    #[error("{0}")]
    Failed(String),
    #[error("Session expired / not logged in (redirected to /login)")]
    LoggedOut,
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
}

type Result<T> = std::result::Result<T, OmsGuruError>;

/// Why one GET try failed.
#[derive(Debug)]
enum Try {
    Status(u16),
    Transport(reqwest::Error),
    LoggedOut,
}

impl std::fmt::Display for Try {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Try::Status(s) => write!(f, "HTTP {s}"),
            Try::Transport(e) => write!(f, "{e}"),
            Try::LoggedOut => write!(f, "logged out"),
        }
    }
}

/// A page read whole.
pub struct Page {
    pub url: String,
    pub body: Vec<u8>,
}

impl Page {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub struct Client {
    email: String,
    password: String,
    otp: String,
    pub workers: usize,
    pub delay: Duration,
    timeout: Duration,
    http: Http,
    ajax: Mutex<HeaderMap>,
    /// waits between GET tries; the tests set it to zero
    pub policy: Policy,
    /// the site: BASE_URL, or a local test server
    pub base: String,
}

impl Client {
    pub fn new(email: &str, password: &str, otp: &str) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(UA));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        );
        let timeout = Duration::from_secs(60);
        let http = Http::builder()
            .default_headers(headers)
            .cookie_store(true)
            .timeout(timeout)
            .build()?;
        Ok(Self {
            email: email.into(),
            password: password.into(),
            otp: otp.into(),
            workers: 4,
            delay: Duration::from_millis(200),
            timeout,
            http,
            ajax: Mutex::new(HeaderMap::new()),
            policy: Policy::backoff(7, 3.0, 60.0),
            base: BASE_URL.to_string(),
        })
    }

    pub fn from_env() -> Result<Self> {
        let c = Self::new(
            &env("OMSGURU_EMAIL", ""),
            &env("OMSGURU_PASSWORD", ""),
            &env("OMSGURU_OTP", ""),
        )?;
        if c.email.is_empty() || c.password.is_empty() {
            return Err(OmsGuruError::Failed("OMSGURU_EMAIL / OMSGURU_PASSWORD not set".into()));
        }
        Ok(c)
    }

    /// GET with retries (see the module notes). A page that lands on /login is a lost session, not retried.
    pub fn get(&self, url: &str, query: &[(&str, &str)], ajax: bool) -> Result<Page> {
        let short: String = url.chars().take(120).collect();
        let extra = if ajax {
            self.ajax.lock().map(|h| h.clone()).unwrap_or_default()
        } else {
            HeaderMap::new()
        };
        let out = retry_with(
            &self.policy,
            &format!("GET {short}"),
            |e: &Try| !matches!(e, Try::LoggedOut),
            |e: &Try| match e {
                Try::Status(s) if !(*s >= 500 || *s == 429) => 3,
                _ => 7,
            },
            std::thread::sleep,
            || {
                let r = self
                    .http
                    .get(url)
                    .query(query)
                    .headers(extra.clone())
                    .timeout(self.timeout)
                    .send()
                    .map_err(Try::Transport)?;
                let status = r.status().as_u16();
                if status != 200 {
                    return Err(Try::Status(status));
                }
                let landed = r.url().to_string();
                if landed.contains("/login") && !url.contains("/login") {
                    return Err(Try::LoggedOut);
                }
                let body = r.bytes().map_err(Try::Transport)?.to_vec();
                Ok(Page { url: landed, body })
            },
        );
        out.map_err(|e| match e {
            Try::LoggedOut => OmsGuruError::LoggedOut,
            _ => OmsGuruError::Failed(format!(
                "GET failed after retries: {}",
                url.chars().take(160).collect::<String>()
            )),
        })
    }

    fn page(&self, path: &str) -> Result<String> {
        Ok(self.get(&format!("{}{path}", self.base), &[], false)?.text())
    }

    /// One POST of a form, sent once.
    fn post_form(&self, url: &str, form: &[(String, String)], referer: &str) -> Result<(u16, String, String)> {
        let r = self
            .http
            .post(url)
            .form(form)
            .header(REFERER, referer)
            .header(ORIGIN, self.base.as_str())
            .timeout(self.timeout)
            .send()?;
        let status = r.status().as_u16();
        let landed = r.url().to_string();
        Ok((status, landed, r.text()?))
    }

    pub fn login(&self) -> Result<()> {
        self.page("/login")?;
        let form: Vec<(String, String)> = [
            ("_method", "POST"),
            ("data[Client][email]", self.email.as_str()),
            ("data[Client][password]", self.password.as_str()),
            ("data[Client][otp]", self.otp.as_str()),
            ("data[Client][remember_me]", "1"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
        let login = format!("{}/login", self.base);
        let (status, landed, body) = self.post_form(&login, &form, &login)?;
        if status != 200 || landed.contains("/login") || body.contains(r#"id="ClientIndexForm""#) {
            return Err(OmsGuruError::Failed(format!(
                "OMSGuru login failed: {}",
                parse::login_error(&body)
            )));
        }
        let mut ajax = HeaderMap::new();
        ajax.insert("X-Requested-With", HeaderValue::from_static("XMLHttpRequest"));
        ajax.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/javascript, */*"),
        );
        if let Some(token) = parse::csrf_token(&body).and_then(|t| HeaderValue::from_str(&t).ok()) {
            ajax.insert("X-CSRF-Token", token);
        }
        if let Ok(mut h) = self.ajax.lock() {
            *h = ajax;
        }
        eprintln!("INFO Logged in to OMSGuru");
        Ok(())
    }

    /// Internal order ids whose identifier of this kind matches (the search box autocomplete).
    pub fn search(&self, term: &str, kind: &str) -> Result<Vec<String>> {
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let page = self.get(
            &format!("{}/orders/general_search", self.base),
            &[("f", kind), ("term", term)],
            true,
        )?;
        Ok(parse::search_hits(&page.text(), term, kind)?)
    }

    /// [`Client::search`] for many terms on `workers` threads, in the warehouse set now (reads only: each search is
    /// a GET, tried again after a timeout as every GET). The ids in the order of `terms`, each once; a failed term
    /// is an error line, never the end of the run (Python searches them one by one).
    pub fn search_many(&self, terms: &[String], kind: &str) -> (Vec<String>, Vec<String>) {
        type One = std::result::Result<Vec<String>, String>;
        let results: Vec<Mutex<Option<One>>> = terms.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..self.workers.max(1).min(terms.len().max(1)) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(term) = terms.get(i) else { break };
                        let one = self.search(term, kind).map_err(|e| e.to_string());
                        if let Ok(mut slot) = results[i].lock() {
                            *slot = Some(one);
                        }
                        std::thread::sleep(self.delay);
                    }
                });
            }
        });
        let (mut ids, mut errors) = (Vec::new(), Vec::new());
        let mut seen = std::collections::HashSet::new();
        for (term, slot) in terms.iter().zip(results) {
            match slot.into_inner().ok().flatten() {
                Some(Ok(found)) => ids.extend(found.into_iter().filter(|i| seen.insert(i.clone()))),
                Some(Err(e)) => errors.push(format!("search {term}: {e}")),
                None => errors.push(format!("search {term}: not run")),
            }
        }
        (ids, errors)
    }

    pub fn warehouses(&self) -> Result<std::collections::BTreeMap<String, String>> {
        Ok(parse::warehouses(&self.page("/orders")?))
    }

    /// The warehouse ids in the picker's order (Python `list(client.warehouses())`).
    pub fn warehouse_ids(&self) -> Result<Vec<String>> {
        Ok(parse::warehouse_list(&self.page("/orders")?)
            .into_iter()
            .map(|(k, _)| k)
            .collect())
    }

    pub fn set_warehouse(&self, warehouse_id: &str) -> Result<()> {
        self.page(&format!("/orders/setCurWarehouse/{warehouse_id}"))?;
        Ok(())
    }

    /// Channel > List Channels; only the Active ones unless `every`.
    pub fn channels(&self, every: bool) -> Result<Vec<parse::Channel>> {
        let mut out = Vec::new();
        for (tab, first) in [("/index/4", false), ("", true)] {
            out = parse::channels(&self.page(&format!("/channel_companies{tab}"))?, first);
            if !out.is_empty() {
                break;
            }
        }
        Ok(if every {
            out
        } else {
            out.into_iter().filter(|c| c.active).collect()
        })
    }

    /// Channel Listings > Failed.
    pub fn failed_listings(&self) -> Result<Vec<std::collections::BTreeMap<&'static str, String>>> {
        let mut out = Vec::new();
        for page in 1..30 {
            let suffix = if page > 1 {
                format!("/page:{page}")
            } else {
                String::new()
            };
            let (rows, any, has_next) =
                parse::failed_listings(&self.page(&format!("/channel_listings/index/2{suffix}"))?, page);
            out.extend(rows);
            if !any || !has_next {
                break;
            }
        }
        Ok(out)
    }

    pub fn unmanaged_count(&self) -> Result<u64> {
        Ok(parse::records(&self.page("/channel_listings/index/0")?))
    }

    /// Channel Listings > UnManaged, every page; an error unless every listing was read.
    pub fn unmanaged_listings(&self) -> Result<Vec<std::collections::BTreeMap<&'static str, String>>> {
        let mut out: indexmap_lite::Ordered = indexmap_lite::Ordered::default();
        let mut total = None;
        let mut page = 1;
        loop {
            let suffix = if page > 1 {
                format!("/page:{page}")
            } else {
                String::new()
            };
            let html = self.page(&format!("/channel_listings/index/0{suffix}"))?;
            total.get_or_insert(parse::records(&html));
            let rows = parse::unmanaged_rows(&html);
            let empty = rows.is_empty();
            for r in rows {
                out.insert(r["id"].clone(), r);
            }
            page += 1;
            if empty || !parse::unmanaged_has_next(&html, page) {
                break;
            }
        }
        let total = total.unwrap_or(0);
        if out.len() as u64 != total {
            return Err(OmsGuruError::Failed(format!(
                "OMSGuru UnManaged listings: read {} of {total}",
                out.len()
            )));
        }
        Ok(out.into_values())
    }

    /// Related Actions > Push Inventory on a channel's page. Sent once, never again by itself.
    pub fn push_inventory(&self, channel_id: &str) -> Result<String> {
        if !ultron_core::wire::may_send_to(&self.base) {
            return Err(OmsGuruError::Failed(
                ultron_core::wire::SwitchOff(format!("OMSGuru Push Inventory on channel {channel_id}")).to_string(),
            ));
        }
        let page = format!("{}/channel_companies/edit/{channel_id}", self.base);
        let before = self.get(&page, &[], false)?.text();
        let css = format!(r#"form[action$="/channel_companies/pushInventory/{channel_id}"]"#);
        let (action, data) = parse::form(&before, &css).ok_or_else(|| {
            OmsGuruError::Failed(format!(
                "No Push Inventory form on channel {channel_id}'s page - layout changed?"
            ))
        })?;
        let (status, landed, body) = self.post_form(&format!("{}{action}", self.base), &data, &page)?;
        if status != 200 || landed.contains("/login") {
            return Err(OmsGuruError::Failed(format!(
                "Push Inventory for channel {channel_id}: HTTP {status}"
            )));
        }
        Ok(parse::push_message(&before, &body)?)
    }

    /// Submit an export form, wait for its download link in the notifications, and give the zip's CSV.
    pub fn queued_export(
        &self,
        path: &str,
        form_css: &str,
        link_text: &str,
        what: &str,
        wait: Duration,
        poll: Duration,
    ) -> Result<Vec<u8>> {
        if !ultron_core::wire::may_send_to(&self.base) {
            return Err(OmsGuruError::Failed(
                ultron_core::wire::SwitchOff(format!("OMSGuru {what} export request")).to_string(),
            ));
        }
        let page = format!("{}{path}", self.base);
        let html = self.get(&page, &[], false)?.text();
        let (action, data) = parse::form(&html, form_css)
            .ok_or_else(|| OmsGuruError::Failed(format!("No {what} export form on {page} - layout changed?")))?;
        let before: std::collections::HashSet<String> =
            parse::download_links(&html).into_iter().map(|(h, _)| h).collect();
        let (status, _, body) = self.post_form(&format!("{}{action}", self.base), &data, &page)?;
        if status != 200 || !body.to_lowercase().contains("queued") {
            return Err(OmsGuruError::Failed(format!("{what} export not queued: HTTP {status}")));
        }
        let wanted = regex::RegexBuilder::new(link_text)
            .case_insensitive(true)
            .build()
            .map_err(|e| OmsGuruError::Failed(e.to_string()))?;
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            std::thread::sleep(poll);
            let html = self.get(&page, &[], false)?.text();
            for (href, item) in parse::download_links(&html) {
                if !before.contains(&href) && wanted.is_match(&item) {
                    let blob = self.get(&href, &[], false)?.body;
                    return csv_in_zip(&blob);
                }
            }
        }
        Err(OmsGuruError::Failed(format!(
            "{what} export not ready after {} minutes",
            wait.as_secs() / 60
        )))
    }

    /// The current warehouse's inventory CSV.
    pub fn export_inventory(&self) -> Result<Vec<u8>> {
        self.queued_export(
            "/skus/inventory",
            r#"form[action*="/skus/exportInventory/"]"#,
            "inventory file",
            "Inventory",
            Duration::from_secs(12 * 60),
            Duration::from_secs(20),
        )
    }

    /// Every mapped channel listing (a CSV).
    pub fn export_listings(&self) -> Result<Vec<u8>> {
        self.queued_export(
            "/channel_listings",
            r#"form[action*="/skus/download_skus/"]"#,
            "channel_listing_mapping",
            "Channel listing",
            Duration::from_secs(15 * 60),
            Duration::from_secs(20),
        )
    }

    /// Internal order id -> channel order id for the window, in pieces of LIST_DAYS days (first seen kept).
    pub fn list_orders(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        channel_ids: &[String],
    ) -> Result<Vec<(String, String)>> {
        let mut ids = Listed::default();
        let mut a = start;
        while a < end {
            let b = (a + TimeDelta::days(LIST_DAYS)).min(end);
            self.list_piece(a, b, channel_ids, &mut ids)?;
            a = b;
        }
        Ok(ids.items)
    }

    fn list_piece(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        channel_ids: &[String],
        ids: &mut Listed,
    ) -> Result<()> {
        let window = self.list_window(start, end, channel_ids)?;
        let near_cap = window.len() >= LIST_CAP && end - start > TimeDelta::hours(12);
        for (id, co) in &window {
            ids.add(id, co);
        }
        if near_cap {
            let mid = start + (end - start) / 2;
            eprintln!(
                "INFO {} orders {start}..{end}, near the list limit: listed in two halves",
                window.len()
            );
            self.list_piece(start, mid, channel_ids, ids)?;
            self.list_piece(mid, end, channel_ids, ids)?;
        }
        Ok(())
    }

    fn list_window(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        channel_ids: &[String],
    ) -> Result<Vec<(String, String)>> {
        let flt = parse::order_filter(start, end, channel_ids);
        let mut ids = Listed::default();
        for page in 1..=MAX_PAGES {
            let url = parse::list_page_url(&self.base, &flt, page);
            let html = self.get(&url, &[], false)?.text();
            let (rows, has_next) = parse::list_page(&html, page)?;
            let before = ids.items.len();
            for (id, co) in &rows {
                ids.add(id, co);
            }
            let added = ids.items.len() - before;
            eprintln!("INFO List page {page}: +{added} orders (total {})", ids.items.len());
            if added == 0 || !has_next {
                break;
            }
            std::thread::sleep(self.delay);
        }
        Ok(ids.items)
    }

    pub fn fetch_order(&self, order_id: &str) -> Result<(Vec<OrderRow>, Vec<HistRow>)> {
        let html = self.page(&format!("/orders/view/{order_id}"))?;
        std::thread::sleep(self.delay);
        Ok(parse::order_page(&html, order_id)?)
    }

    /// Order pages on `workers` threads; one bad page is an error line, never the end of the run. Rows come in
    /// the order of `order_ids`.
    pub fn fetch_orders(&self, order_ids: &[String]) -> (Vec<OrderRow>, Vec<HistRow>, Vec<String>) {
        type One = std::result::Result<(Vec<OrderRow>, Vec<HistRow>), String>;
        let results: Vec<Mutex<Option<One>>> = order_ids.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..self.workers.max(1) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(oid) = order_ids.get(i) else { break };
                        let one = self.fetch_order(oid).map_err(|e| e.to_string());
                        if let Ok(mut slot) = results[i].lock() {
                            *slot = Some(one);
                        }
                        let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                        if n.is_multiple_of(50) {
                            eprintln!("INFO Fetched {n}/{} order pages", order_ids.len());
                        }
                    }
                });
            }
        });
        let (mut orders, mut hist, mut errors) = (Vec::new(), Vec::new(), Vec::new());
        for (oid, slot) in order_ids.iter().zip(results) {
            match slot.into_inner().ok().flatten() {
                Some(Ok((o, h))) => {
                    orders.extend(o);
                    hist.extend(h);
                }
                Some(Err(e)) => {
                    eprintln!("WARNING Order {oid} failed: {e}");
                    errors.push(format!("{oid}: {e}"));
                }
                None => errors.push(format!("{oid}: not fetched")),
            }
        }
        (orders, hist, errors)
    }
}

/// Ids in first-seen order, each once (Python's dict.setdefault / update keep the first insertion's place).
#[derive(Default)]
struct Listed {
    items: Vec<(String, String)>,
    seen: std::collections::HashSet<String>,
}

impl Listed {
    fn add(&mut self, id: &str, co: &str) {
        if self.seen.insert(id.to_string()) {
            self.items.push((id.to_string(), co.to_string()));
        }
    }
}

mod indexmap_lite {
    use std::collections::{BTreeMap, HashMap};

    /// Insertion-ordered map with Python dict's "update keeps the first place, takes the last value".
    #[derive(Default)]
    pub struct Ordered {
        place: HashMap<String, usize>,
        rows: Vec<BTreeMap<&'static str, String>>,
    }

    impl Ordered {
        pub fn insert(&mut self, key: String, row: BTreeMap<&'static str, String>) {
            match self.place.get(&key) {
                Some(&i) => self.rows[i] = row,
                None => {
                    self.place.insert(key, self.rows.len());
                    self.rows.push(row);
                }
            }
        }
        pub fn len(&self) -> usize {
            self.rows.len()
        }
        pub fn into_values(self) -> Vec<BTreeMap<&'static str, String>> {
            self.rows
        }
    }
}

fn csv_in_zip(blob: &[u8]) -> Result<Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(blob))
        .map_err(|e| OmsGuruError::Failed(format!("export is not a zip: {e}")))?;
    let name = z
        .file_names()
        .filter_map(|n| n.ok().map(|c| c.into_owned()))
        .find(|n| n.to_lowercase().ends_with(".csv"))
        .ok_or_else(|| OmsGuruError::Failed("export zip has no CSV".into()))?;
    let mut out = Vec::new();
    z.by_name(&name)
        .map_err(|e| OmsGuruError::Failed(e.to_string()))?
        .read_to_end(&mut out)
        .map_err(|e| OmsGuruError::Failed(e.to_string()))?;
    Ok(out)
}

/// The "Orders" rows as a table: every field text, Qty a whole number (Python `fetch_orders`' frame).
pub fn orders_frame(rows: &[OrderRow]) -> polars::prelude::PolarsResult<DataFrame> {
    let text = |name: &str, f: &dyn Fn(&OrderRow) -> &str| -> Column {
        Series::new(name.into(), rows.iter().map(|r| f(r).to_string()).collect::<Vec<_>>()).into()
    };
    let cols = vec![
        text("Input Identifier", &|r| &r.input_identifier),
        text("Internal Order ID", &|r| &r.internal_order_id),
        text("Channel Order ID", &|r| &r.channel_order_id),
        text("Sub-Order Internal ID", &|r| &r.sub_order_internal_id),
        text("SKU Code", &|r| &r.sku_code),
        Series::new("Qty".into(), rows.iter().map(|r| r.qty).collect::<Vec<_>>()).into(),
        text("Item Status", &|r| &r.item_status),
        text("Order Date", &|r| &r.order_date),
        text("Invoice Date", &|r| &r.invoice_date),
        text("SLA Date", &|r| &r.sla_date),
        text("Pack Log", &|r| &r.pack_log),
        text("Dispatch Log", &|r| &r.dispatch_log),
        text("AWB / Shipment Tracker", &|r| &r.awb),
        text("Shipping Company", &|r| &r.shipping_company),
        text("Warehouse", &|r| &r.warehouse),
        text("Payment Mode", &|r| &r.payment_mode),
        text("Channel", &|r| &r.channel),
    ];
    DataFrame::new_infer_height(cols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_has_python_columns() {
        let (rows, _) = parse::order_page("<html><body></body></html>", "7").expect("page");
        let df = orders_frame(&rows).expect("frame");
        assert_eq!(
            df.get_column_names().iter().map(|n| n.as_str()).collect::<Vec<_>>(),
            super::super::ORDER_COLS
        );
        assert_eq!(df.height(), 1);
    }
}
