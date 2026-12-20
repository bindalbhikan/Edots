//! OMSGuru stock by rack (Python `ultron/workings/stock_update/oms.py`): what a rack holds, the "Update InStock
//! Qty" import (ADD / REMOVE) and the putaway an ADD waits in.
//!
//! Every call goes through the wire ([`ultron_core::wire`]), so the whole session, its login included, is refused
//! while the live switch is off (`ULTRON_RUST_LIVE`), and a test replays Python's own calls on made-up pages
//! (rust/docs/wire.md). The session is Python `OmsGuruClient`'s: its headers, its login form, and its GET tried
//! again on a server error (5xx, 429) or a dropped connection up to 7 times, any other refusal 3 times, waiting
//! 3, 6, 12, 24, 48, 60 s. The upload, the import and the putaway steps are sent once, never again by themselves:
//! what they did is read back from OMSGuru.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::{NaiveDateTime, TimeDelta};
use regex::Regex;
use scraper::{ElementRef, Html};
use serde::Serialize;
use serde_json::Value;
use ultron_core::config::env;
use ultron_core::wire::{self, Part, Resp, Session, Wire};

use super::html::{attr, root, select, select_one, text_of};
use super::{BASE_URL, UA};
use crate::util::{py_quote, truthy};

pub const STOCK_IMPORT: &str = "2";
pub const IMPORT_NAME: &str = "Update InStock Qty";
pub const COLUMNS: [&str; 8] = [
    "DropshipWarehouseId",
    "Item SkuCode",
    "InventoryAction",
    "QtyIncludesBlocked",
    "Qty",
    "RackSpace",
    "Last Purchase Price",
    "Notes",
];

static TOTAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"out of ([\d,]+) total").expect("total"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("spaces"));
static SEEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*(Unseen|Seen|Done|Dismiss Notification)\b").expect("seen"));
static AT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Z][a-z]+ \d{2}, \d{4} \d{2}:\d{2}:\d{2} [AP]M").expect("at"));

#[derive(Debug, thiserror::Error)]
pub enum StockError {
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, StockError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(StockError::Failed(msg.into()))
}

/// One bulk stock putaway of the list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Putaway {
    pub id: String,
    pub name: String,
    pub status: String,
}

/// Python `int(text.replace(",", "") or 0)`.
fn number(text: &str) -> Result<i64> {
    let t = text.replace(',', "");
    if t.is_empty() {
        return Ok(0);
    }
    t.trim()
        .parse()
        .or_else(|_| fail(format!("invalid literal for int() with base 10: {}", py_quote(&t))))
}

fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// The hidden inputs of a form, as Python's dict: the first place of a name, its last value.
fn hidden(form: ElementRef<'_>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for i in select(form, "input[name]") {
        if attr(i, "type") != Some("hidden") {
            continue;
        }
        let name = attr(i, "name").unwrap_or_default().to_string();
        let value = attr(i, "value").unwrap_or_default().to_string();
        match out.iter_mut().find(|(k, _)| *k == name) {
            Some(slot) => slot.1 = value,
            None => out.push((name, value)),
        }
    }
    out
}

fn cells(row: ElementRef<'_>, css: &str) -> Vec<String> {
    select(row, css).into_iter().map(|c| text_of(Some(c))).collect()
}

/// Python's csv.writer (minimal quoting, "\r\n" after each row).
fn csv_row(fields: &[String]) -> String {
    let quoted: Vec<String> = fields
        .iter()
        .map(|f| {
            if f.contains([',', '"', '\r', '\n']) {
                format!("\"{}\"", f.replace('"', "\"\""))
            } else {
                f.clone()
            }
        })
        .collect();
    format!("{}\r\n", quoted.join(","))
}

/// Python's csv.reader rows (quotes, doubled quotes, "\r\n" or "\n"); blank lines left out as DictReader does.
pub(crate) fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let (mut row, mut field) = (Vec::<String>::new(), String::new());
    let (mut quoted, mut started) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                quoted = true;
                started = true;
            }
            ',' => {
                row.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if started || !field.is_empty() {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                started = false;
            }
            _ => {
                field.push(c);
                started = true;
            }
        }
    }
    if started || !field.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// The CSV of an "Update InStock Qty" import: one line per SKU, in the order given.
pub fn import_csv(warehouse: &str, rack: &str, action: &str, qty: &[(String, i64)]) -> Vec<u8> {
    let mut out = csv_row(&COLUMNS.map(String::from));
    for (sku, n) in qty {
        out.push_str(&csv_row(&[
            warehouse.into(),
            sku.clone(),
            action.into(),
            String::new(),
            n.to_string(),
            rack.into(),
            String::new(),
            String::new(),
        ]));
    }
    out.into_bytes()
}

/// The OMSGuru session of the stock steps.
pub struct OmsStock {
    pub s: Session,
    pub base: String,
    email: String,
    password: String,
    otp: String,
    pub timeout: Duration,
    /// the page's csrf token after the login (the search box's AJAX calls send it, as Python's `client.ajax`)
    csrf: std::sync::Mutex<String>,
}

impl OmsStock {
    pub fn new(wire: Arc<dyn Wire>, email: &str, password: &str, otp: &str) -> Self {
        let timeout = Duration::from_secs(60);
        let s = Session::new(wire, timeout);
        s.set_header("user-agent", UA);
        s.set_header("accept-language", "en-US,en;q=0.9");
        s.set_header(
            "accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        );
        Self {
            s,
            base: BASE_URL.into(),
            email: email.into(),
            password: password.into(),
            otp: otp.into(),
            timeout,
            csrf: std::sync::Mutex::new(String::new()),
        }
    }

    /// The real site, with OMSGURU_EMAIL / OMSGURU_PASSWORD / OMSGURU_OTP; refused while the live switch is off.
    pub fn live() -> Result<Self> {
        let (email, password) = (env("OMSGURU_EMAIL", ""), env("OMSGURU_PASSWORD", ""));
        if email.is_empty() || password.is_empty() {
            return fail("OMSGURU_EMAIL / OMSGURU_PASSWORD not set");
        }
        Ok(Self::new(
            Arc::new(wire::Live::new()?),
            &email,
            &password,
            &env("OMSGURU_OTP", ""),
        ))
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// GET with retries (see the module notes). A page that lands on /login is a lost session, not retried.
    pub fn get(&self, url: &str) -> Result<Resp> {
        self.get_with(url, &[], &[])
    }

    /// [`OmsStock::get`] with a query and extra headers.
    pub fn get_with(&self, url: &str, query: &[(&str, &str)], headers: &[(&str, &str)]) -> Result<Resp> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let limit = match self
                .s
                .get(url)
                .query(query)
                .headers(headers)
                .timeout(self.timeout)
                .send()
            {
                Ok(r) if r.status == 200 => {
                    if r.url.contains("/login") && !url.contains("/login") {
                        return fail("Session expired / not logged in (redirected to /login)");
                    }
                    return Ok(r);
                }
                Ok(r) if r.status >= 500 || r.status == 429 => 7,
                Ok(_) => 3,
                Err(e)
                    if e.downcast_ref::<wire::SwitchOff>().is_some()
                        || e.downcast_ref::<wire::ReplayMiss>().is_some() =>
                {
                    return Err(e.into());
                }
                Err(_) => 7,
            };
            if attempt >= limit {
                return fail(format!("GET failed after retries: {}", cut(url, 160)));
            }
            let wait = (3.0 * 2f64.powi(attempt - 1)).min(60.0);
            self.s.sleep(Duration::from_secs_f64(wait));
        }
    }

    fn page(&self, path: &str) -> Result<String> {
        Ok(self.get(&self.url(path))?.text())
    }

    fn post_form(&self, url: &str, form: Vec<(String, String)>, headers: &[(&str, &str)]) -> Result<Resp> {
        Ok(self
            .s
            .post(url)
            .form_owned(form)
            .headers(headers)
            .timeout(self.timeout)
            .send()?)
    }

    pub fn login(&self) -> Result<()> {
        let login = self.url("/login");
        self.get(&login)?;
        let form = [
            ("_method", "POST"),
            ("data[Client][email]", self.email.as_str()),
            ("data[Client][password]", self.password.as_str()),
            ("data[Client][otp]", self.otp.as_str()),
            ("data[Client][remember_me]", "1"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
        let r = self.post_form(&login, form, &[("referer", &login), ("origin", &self.base)])?;
        let body = r.text();
        if r.status != 200 || r.url.contains("/login") || body.contains(r#"id="ClientIndexForm""#) {
            let doc = Html::parse_document(&body);
            let msg = text_of(select_one(root(&doc), ".alert, .error-message, #flashMessage"));
            let msg = if msg.is_empty() {
                "unknown reason".to_string()
            } else {
                msg
            };
            return fail(format!("OMSGuru login failed: {msg}"));
        }
        if let (Some(t), Ok(mut slot)) = (super::parse::csrf_token(&body), self.csrf.lock()) {
            *slot = t;
        }
        eprintln!("INFO Logged in to OMSGuru");
        Ok(())
    }

    /// One form POST, sent once, with no headers of its own (Python `client.s.post(url, data=...)`).
    pub fn post(&self, url: &str, form: Vec<(String, String)>) -> Result<Resp> {
        self.post_form(url, form, &[])
    }

    /// Internal order ids whose identifier of this kind matches (the search box autocomplete, Python
    /// `OmsGuruClient.search`).
    pub fn search(&self, term: &str, kind: &str) -> Result<Vec<String>> {
        if term.is_empty() {
            return Ok(vec![]);
        }
        let token = self.csrf.lock().map(|t| t.clone()).unwrap_or_default();
        let mut headers = vec![
            ("x-requested-with", "XMLHttpRequest"),
            ("accept", "application/json, text/javascript, */*"),
        ];
        if !token.is_empty() {
            headers.push(("x-csrf-token", token.as_str()));
        }
        let r = self.get_with(
            &self.url("/orders/general_search"),
            &[("f", kind), ("term", term)],
            &headers,
        )?;
        super::parse::search_hits(&r.text(), term, kind)
            .or_else(|_| fail(format!("OMSGuru search answered no JSON (HTTP {})", r.status)))
    }

    /// The warehouses (id, name) in the picker's order (Python `list(client.warehouses().items())`).
    pub fn warehouse_list(&self) -> Result<Vec<(String, String)>> {
        Ok(super::parse::warehouse_list(&self.page("/orders")?))
    }

    /// Picks the warehouse the next pages show.
    pub fn set_warehouse(&self, warehouse_id: &str) -> Result<()> {
        self.page(&format!("/orders/setCurWarehouse/{warehouse_id}"))?;
        Ok(())
    }

    /// SKU -> good pieces in stock (not blocked by an order) in this rack of the selected warehouse. Fails unless
    /// every row of the rack list was read.
    pub fn rack_stock(&self, rack: &str) -> Result<BTreeMap<String, i64>> {
        let mut rows: Vec<Vec<String>> = vec![];
        let mut total: Option<usize> = None;
        for page in 1..500 {
            let html = self.page(&format!("/rack_spaces/index/page:{page}"))?;
            let doc = Html::parse_document(&html);
            let top = root(&doc);
            let mut head = select(top, "table thead th");
            if head.is_empty() {
                head = select(top, "table th");
            }
            let head: Vec<String> = head.into_iter().map(|h| text_of(Some(h))).collect();
            let mid: Vec<&str> = head.iter().skip(1).take(3).map(String::as_str).collect();
            if mid != ["RackSpace", "Sku Code", "In Stock"] {
                let shown: Vec<String> = head.iter().map(|h| py_quote(h)).collect();
                return fail(format!("Rack list columns changed: [{}]", shown.join(", ")));
            }
            let body = text_of(select_one(top, "body"));
            let found = TOTAL
                .captures(if body.is_empty() { &html } else { &body })
                .map(|c| c[1].to_string());
            let got: Vec<Vec<String>> = select(top, "table tbody tr")
                .into_iter()
                .map(|tr| cells(tr, "td"))
                .filter(|r| r.len() > 5)
                .collect();
            let none = got.is_empty();
            rows.extend(got);
            if let Some(f) = found {
                total = Some(usize::try_from(number(&f)?).unwrap_or(0));
            }
            if none || total.is_some_and(|t| rows.len() >= t) {
                break;
            }
        }
        if !rows.is_empty() && Some(rows.len()) != total {
            let t = total.map_or("None".to_string(), |t| t.to_string());
            return fail(format!("Rack list: {} of {t} rows read", rows.len()));
        }
        let mut out = BTreeMap::new();
        for r in rows {
            if r[1].to_uppercase() == rack.to_uppercase() {
                *out.entry(r[2].to_uppercase()).or_insert(0) += number(&r[3])?;
            }
        }
        eprintln!(
            "INFO Rack {rack}: {} SKUs, {} pieces",
            out.len(),
            out.values().sum::<i64>()
        );
        Ok(out)
    }

    fn notification_rows(&self) -> Result<Vec<(String, String)>> {
        let html = self.page("/notifications")?;
        let doc = Html::parse_document(&html);
        Ok(select(root(&doc), "table tbody tr")
            .into_iter()
            .map(|tr| {
                let text = SPACES.replace_all(&text_of(Some(tr)), " ").into_owned();
                let link = select(tr, "a[href]")
                    .into_iter()
                    .filter_map(|a| attr(a, "href"))
                    .find(|h| h.contains("download"))
                    .unwrap_or_default()
                    .to_string();
                (text, link)
            })
            .collect())
    }

    /// (text, link of its file) of the finished stock imports in the notifications, newest first.
    fn results(&self) -> Result<Vec<(String, String)>> {
        Ok(self
            .notification_rows()?
            .into_iter()
            .filter(|(t, _)| t.contains("Import File") && t.contains(IMPORT_NAME) && !t.contains("We are processing"))
            // Seen / Unseen / Done changes when someone opens it: not part of the message
            .map(|(t, link)| (SEEN.replace_all(&t, "").trim().to_string(), link))
            .collect())
    }

    /// The newest stock import of the last minutes was taken and has no result yet (the portal's times are IST).
    pub fn import_running(&self, now: NaiveDateTime, minutes: i64) -> Result<bool> {
        for (text, _) in self.notification_rows()? {
            if !text.contains("Import File") || !text.contains(IMPORT_NAME) {
                continue;
            }
            let Some(at) = AT.find(&text) else {
                return fail("A stock import's notification has no time - layout changed?");
            };
            let at = NaiveDateTime::parse_from_str(at.as_str(), "%B %d, %Y %I:%M:%S %p").or_else(|_| {
                fail(format!(
                    "time data {} does not match format '%B %d, %Y %I:%M:%S %p'",
                    py_quote(at.as_str())
                ))
            })?;
            return Ok(text.contains("We are processing") && now - at < TimeDelta::minutes(minutes));
        }
        Ok(false)
    }

    /// SKU -> why, from an import's result file.
    fn file_errors(&self, link: &str) -> Result<BTreeMap<String, String>> {
        if link.is_empty() {
            return Ok(BTreeMap::new());
        }
        let url = if link.starts_with("http") {
            link.to_string()
        } else {
            self.url(link)
        };
        let body = self.get(&url)?.body;
        let text = String::from_utf8_lossy(&body);
        let rows = csv_rows(text.strip_prefix('\u{feff}').unwrap_or(&text));
        let Some((head, rows)) = rows.split_first() else {
            return Ok(BTreeMap::new());
        };
        let col = |name: &str| head.iter().position(|h| h == name);
        let (sku, why) = (col("Item SkuCode"), col("File Import Errors"));
        let cell = |r: &Vec<String>, i: Option<usize>| i.and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let mut out = BTreeMap::new();
        for r in rows {
            let err = cell(r, why).trim().to_string();
            if !err.is_empty() {
                out.insert(cell(r, sku).trim().to_uppercase(), err);
            }
        }
        Ok(out)
    }

    fn held(&self, upload: &str) -> Result<Value> {
        let r = self.get(upload)?;
        Ok(r.json()?)
    }

    /// Upload the CSV on Import Data and wait for its result: (OMSGuru's message, SKU -> error). Sent once, never
    /// again by itself: what it did is read from the rack afterwards.
    pub fn run_import(
        &self,
        name: &str,
        data: &[u8],
        wait_minutes: f64,
        now: NaiveDateTime,
    ) -> Result<(String, BTreeMap<String, String>)> {
        let upload = self.url("/import_data/upload");
        if truthy(&self.held(&upload)?) {
            return fail("Import Data already holds an uploaded file of someone else: nothing sent");
        }
        if self.import_running(now, 30)? {
            return fail("OMSGuru is still working on an earlier stock import: nothing sent");
        }
        let frame = self.url("/file_upload/file_upload/index/import_data");
        let html = self.get(&frame)?.text();
        let fields = {
            let doc = Html::parse_document(&html);
            let Some(form) = select_one(root(&doc), "form#fileupload") else {
                return fail("Import Data has no upload form - layout changed?");
            };
            hidden(form)
        };
        let before = self.results()?;
        let mut parts: Vec<Part> = fields
            .into_iter()
            .map(|(k, v)| Part {
                name: k,
                filename: None,
                content_type: None,
                data: v.into_bytes(),
            })
            .collect();
        parts.push(Part {
            name: "files[]".into(),
            filename: Some(name.into()),
            content_type: Some("text/csv".into()),
            data: data.to_vec(),
        });
        let r = self
            .s
            .post(&upload)
            .multipart(parts)
            .headers(&[
                ("referer", &frame),
                ("origin", &self.base),
                ("x-requested-with", "XMLHttpRequest"),
            ])
            .timeout(self.timeout)
            .send()?;
        let held = self.held(&upload)?;
        let (count, first_error) = match &held {
            Value::Array(a) => (a.len(), a.first().and_then(|f| f.get("error")).is_some_and(truthy)),
            Value::Object(o) if o.len() == 1 => return fail("0"),
            Value::Object(o) => (o.len(), false),
            Value::String(s) => (s.chars().count(), false),
            _ => (0, false),
        };
        if r.status != 200 || count != 1 || first_error {
            return fail(format!(
                "Stock file not uploaded: HTTP {}, {count} files held",
                r.status
            ));
        }
        let page = self.url("/import_data");
        let html = self.get(&page)?.text();
        let token = {
            let doc = Html::parse_document(&html);
            select_one(root(&doc), r#"meta[name="csrf-token"]"#)
                .map(|m| attr(m, "content").unwrap_or_default().to_string())
                .unwrap_or_default()
        };
        // the page's own call: its token as a header
        let r = self.post_form(
            &page,
            vec![("id".into(), STOCK_IMPORT.into())],
            &[
                ("referer", &page),
                ("origin", &self.base),
                ("x-requested-with", "XMLHttpRequest"),
                ("x-csrf-token", &token),
            ],
        )?;
        let fields = {
            let doc = Html::parse_document(&r.text());
            select_one(root(&doc), "form#ImportDataIndexForm")
                .map(hidden)
                .unwrap_or_default()
        };
        if fields
            .iter()
            .find(|(k, _)| k == "data[ImportData][id]")
            .map(|(_, v)| v.as_str())
            != Some(STOCK_IMPORT)
        {
            return fail("Import Data gave no stock import form - layout changed?");
        }
        let r = self.post_form(&page, fields, &[("referer", &page), ("origin", &self.base)])?;
        if r.status != 200 {
            return fail(format!("Stock import not accepted: HTTP {}", r.status));
        }
        let until = Instant::now() + Duration::from_secs_f64(wait_minutes * 60.0);
        while Instant::now() < until {
            self.s.sleep(Duration::from_secs(10));
            if let Some((text, link)) = self.results()?.into_iter().find(|x| !before.contains(x)) {
                eprintln!("INFO Stock import {name}: {text}");
                let errors = self.file_errors(&link)?;
                return Ok((text, errors));
            }
        }
        fail(format!("Stock import {name}: no result after {wait_minutes} minutes"))
    }

    /// The newest bulk stock putaways of the selected warehouse.
    pub fn putaways(&self) -> Result<Vec<Putaway>> {
        let html = self.page("/putaways")?;
        let doc = Html::parse_document(&html);
        let mut out = vec![];
        for tr in select(root(&doc), "table tbody tr") {
            let c = cells(tr, "td");
            let digits = !c.is_empty() && !c[0].is_empty() && c[0].chars().all(|ch| ch.is_ascii_digit());
            if c.len() > 4 && digits && c[1].contains("bulk_inventory") {
                out.push(Putaway {
                    id: c[0].clone(),
                    name: c[1].split_whitespace().next().unwrap_or_default().to_string(),
                    status: c[4].clone(),
                });
            }
        }
        Ok(out)
    }

    /// (rack, SKU) -> good pieces waiting on the putaway, in the order first seen.
    pub fn putaway_lines(&self, putaway: &str) -> Result<Vec<((String, String), i64)>> {
        let html = self.page(&format!("/putaways/view/{putaway}"))?;
        let doc = Html::parse_document(&html);
        let mut out: Vec<((String, String), i64)> = vec![];
        for table in select(root(&doc), "table") {
            let head = cells(table, "th");
            if head
                .iter()
                .take(4)
                .map(String::as_str)
                .ne(["Sku Id", "Title", "Rack Space", "Good"])
            {
                continue;
            }
            for tr in select(table, "tbody tr") {
                let c = cells(tr, "td");
                if c.len() > 3 && !c[0].is_empty() {
                    let key = (c[2].to_uppercase(), c[0].to_uppercase());
                    let n = number(&c[3])?;
                    match out.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1 += n,
                        None => out.push((key, n)),
                    }
                }
            }
        }
        Ok(out)
    }

    /// Assign it to the bot's login and complete it: its stock goes live.
    pub fn complete_putaway(&self, putaway: &str) -> Result<()> {
        let page = self.url(&format!("/putaways/view/{putaway}"));
        for step in ["assignToSelf", "complete"] {
            let html = self.get(&page)?.text();
            let tail = format!("/putaways/{step}/{putaway}");
            let fields = {
                let doc = Html::parse_document(&html);
                select(root(&doc), "form[action]")
                    .into_iter()
                    .find(|f| attr(*f, "action").is_some_and(|a| a.ends_with(&tail)))
                    .map(hidden)
            };
            let Some(fields) = fields else {
                if step == "assignToSelf" {
                    continue; // already assigned
                }
                return fail(format!("Putaway {putaway} has no Complete button"));
            };
            let r = self.post_form(&self.url(&tail), fields, &[("referer", &page), ("origin", &self.base)])?;
            if r.status != 200 {
                return fail(format!("Putaway {putaway} {step}: HTTP {}", r.status));
            }
        }
        for _ in 0..18 {
            if self
                .putaways()?
                .iter()
                .find(|p| p.id == putaway)
                .is_some_and(|p| p.status == "Completed")
            {
                eprintln!("INFO Putaway {putaway} completed");
                return Ok(());
            }
            self.s.sleep(Duration::from_secs(10));
        }
        fail(format!("Putaway {putaway} is not Completed after 3 minutes"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_round_trip() {
        let data = import_csv("W1", "A1", "ADD", &[("SKU,1".into(), 2), ("SKU \"2\"".into(), -1)]);
        let text = String::from_utf8(data).expect("utf8");
        assert!(text.ends_with("\r\n"));
        let rows = csv_rows(&text);
        assert_eq!(rows[1][1], "SKU,1");
        assert_eq!(rows[2][1], "SKU \"2\"");
        assert_eq!(rows[2][4], "-1");
        assert_eq!(csv_rows("a,b\n\n,\n"), vec![vec!["a", "b"], vec!["", ""]]);
    }
}
