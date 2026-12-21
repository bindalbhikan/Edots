//! Monthly sale vs return analysis (`python run.py returns`, workings/return_analysis) as a shadow: the report and
//! returns windows, the Flipkart returns report check, the analysis rows of each portal from Business Reporting's
//! canonical order lines (reconciled.py: the order month, its delivered and customer-return units, the units checked
//! against the business report, a month not final or not known), the merged reasons, states and zones, every
//! workbook (engine.py, `returns_book`) and template, the Myntra combined and all-portal reports, the Telegram texts,
//! the dashboard's numbers (dash.py), the yearly rebuild (yearly.py) and the 7 AM request mode's messages.
//!
//! Python reads the portals, builds the canonical lines (business_report), reads the master and the cost sheet,
//! writes to Drive and sends; the shadow reads what it recorded, writes its own workbooks into a temp folder only
//! and compares. It sends and uploads nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use ops_core::telegram::esc;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::returns_book::{Prep, last_months, write_report};
use crate::shadow_kit::{Bundle, Report, as_text, parse_date, py_float_of, py_round};
use crate::xlsx_look::{Depth, Kind, Look, compare_sheet};

pub const MYNTRA_ACCOUNTS: [&str; 4] = ["MAIN", "DBCC", "FMCC", "EXIM"];
/// portals/myntra.ACCOUNTS: the accounts the 7 AM run asks (all of them are analysed too).
pub const REQUEST_ACCOUNTS: [&str; 4] = ["MAIN", "DBCC", "FMCC", "EXIM"];
pub const PORTALS: [&str; 6] = [
    "MYNTRA MAIN",
    "MYNTRA DBCC",
    "MYNTRA FMCC",
    "MYNTRA EXIM",
    "AJIO",
    "FLIPKART",
];
pub const ZONES: [&str; 4] = ["NORTH", "WEST", "EAST", "SOUTH"];

/// engine.STATE_ZONE, in its order.
pub const STATE_ZONE: [(&str, &str); 36] = [
    ("Delhi", "NORTH"),
    ("Haryana", "NORTH"),
    ("Punjab", "NORTH"),
    ("Himachal Pradesh", "NORTH"),
    ("Jammu and Kashmir", "NORTH"),
    ("Ladakh", "NORTH"),
    ("Chandigarh", "NORTH"),
    ("Uttar Pradesh", "NORTH"),
    ("Uttarakhand", "NORTH"),
    ("Rajasthan", "NORTH"),
    ("Maharashtra", "WEST"),
    ("Gujarat", "WEST"),
    ("Goa", "WEST"),
    ("Madhya Pradesh", "WEST"),
    ("Dadra and Nagar Haveli and Daman and Diu", "WEST"),
    ("West Bengal", "EAST"),
    ("Bihar", "EAST"),
    ("Jharkhand", "EAST"),
    ("Odisha", "EAST"),
    ("Chhattisgarh", "EAST"),
    ("Assam", "EAST"),
    ("Arunachal Pradesh", "EAST"),
    ("Manipur", "EAST"),
    ("Meghalaya", "EAST"),
    ("Mizoram", "EAST"),
    ("Nagaland", "EAST"),
    ("Tripura", "EAST"),
    ("Sikkim", "EAST"),
    ("Andaman and Nicobar Islands", "EAST"),
    ("Karnataka", "SOUTH"),
    ("Kerala", "SOUTH"),
    ("Tamil Nadu", "SOUTH"),
    ("Telangana", "SOUTH"),
    ("Andhra Pradesh", "SOUTH"),
    ("Puducherry", "SOUTH"),
    ("Lakshadweep", "SOUTH"),
];

/// engine.STATE_ALIASES, in its order.
pub const STATE_ALIASES: [(&str, &str); 47] = [
    ("DL", "Delhi"),
    ("HR", "Haryana"),
    ("PB", "Punjab"),
    ("HP", "Himachal Pradesh"),
    ("JK", "Jammu and Kashmir"),
    ("JAMMU & KASHMIR", "Jammu and Kashmir"),
    ("LA", "Ladakh"),
    ("CH", "Chandigarh"),
    ("UP", "Uttar Pradesh"),
    ("UT", "Uttarakhand"),
    ("UK", "Uttarakhand"),
    ("RJ", "Rajasthan"),
    ("MH", "Maharashtra"),
    ("GJ", "Gujarat"),
    ("GA", "Goa"),
    ("MP", "Madhya Pradesh"),
    ("DN", "Dadra and Nagar Haveli and Daman and Diu"),
    ("DD", "Dadra and Nagar Haveli and Daman and Diu"),
    ("DADRA AND NAGAR HAVELI", "Dadra and Nagar Haveli and Daman and Diu"),
    ("DAMAN AND DIU", "Dadra and Nagar Haveli and Daman and Diu"),
    ("WB", "West Bengal"),
    ("BR", "Bihar"),
    ("JH", "Jharkhand"),
    ("OR", "Odisha"),
    ("OD", "Odisha"),
    ("ORISSA", "Odisha"),
    ("CT", "Chhattisgarh"),
    ("CG", "Chhattisgarh"),
    ("AS", "Assam"),
    ("AR", "Arunachal Pradesh"),
    ("MN", "Manipur"),
    ("ML", "Meghalaya"),
    ("MZ", "Mizoram"),
    ("NL", "Nagaland"),
    ("TR", "Tripura"),
    ("SK", "Sikkim"),
    ("AN", "Andaman and Nicobar Islands"),
    ("KA", "Karnataka"),
    ("KL", "Kerala"),
    ("KERALAM", "Kerala"),
    ("TN", "Tamil Nadu"),
    ("TG", "Telangana"),
    ("TS", "Telangana"),
    ("AP", "Andhra Pradesh"),
    ("PY", "Puducherry"),
    ("PONDICHERRY", "Puducherry"),
    ("LD", "Lakshadweep"),
];

/// engine.REASON_GROUPS: the first pattern that matches the reason (lower case, "_" as spaces) names its group.
static REASON_GROUPS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        ("Wrong Size Delivered", r"wrong size|different size|size is different"),
        ("Size Too Big", r"size.*(larg|big)"),
        ("Size Too Small", r"size.*small"),
        ("Fit Issue", r"\bfit\b"),
        (
            "Damaged / Defective / Missing Item",
            r"damag|defect|torn|faded|missing|broken",
        ),
        ("Used / Old / Dirty Product", r"used product|looked old|dirty|stain"),
        ("Poor Quality", r"quality"),
        ("Wrong Colour Delivered", r"wrong colou?r|different colou?r received"),
        ("Colour Not As Expected", r"colou?r"),
        (
            "Wrong Product Delivered",
            r"different product|completely different|different brand",
        ),
        (
            "Product Looks Different From Image / Website",
            r"image|website|displayed",
        ),
        (
            "Not Needed / Ordered By Mistake",
            r"mistake|wrong product ordered|not need|not required|does not want|better product",
        ),
        ("Better Price Elsewhere", r"price"),
        ("Delivery Delayed", r"delay|late delivery"),
        ("Did Not Like The Product", r"not look good|not like"),
        ("Others", r"other|generic|thanos|^blank$|^$"),
    ]
    .into_iter()
    .map(|(g, p)| (g, Regex::new(p).expect("reason regex")))
    .collect()
});

static STYLE_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-[^-]*$").expect("regex"));

/// The master channels whose listing date is the launch date on each portal (engine.PORTAL_CHANNELS).
fn portal_channels(portal: &str) -> &'static [&'static str] {
    match portal {
        "MYNTRA MAIN" => &["MYNTRA", "MYNTRA PPMP"],
        "MYNTRA DBCC" => &["MYNTRA DBCC"],
        "MYNTRA FMCC" => &["MYNTRA FMCC"],
        "MYNTRA EXIM" => &["MYNTRA EXIM"],
        "AJIO" => &["AJIO", "AJIO API"],
        "FLIPKART" => &["FLIPKART"],
        _ => &[],
    }
}

/// pipeline.SHORT: the portal's name in the Telegram table.
fn short(portal: &str) -> &str {
    match portal {
        "MYNTRA MAIN" => "Myn MAIN",
        "MYNTRA DBCC" => "Myn DBCC",
        "MYNTRA FMCC" => "Myn FMCC",
        "AJIO" => "Ajio",
        "FLIPKART" => "Flipkart",
        "MYNTRA COMBINED" => "Myntra",
        "ALL PORTAL" => "ALL",
        other => other,
    }
}

fn brand_alias(key: String) -> String {
    if key == "fashfun clothing" {
        "fashfun".into()
    } else {
        key
    }
}

// ------------------------------------------------------------------ windows

fn month_before(today: NaiveDate) -> NaiveDate {
    let first = today.with_day(1).unwrap_or(today);
    if first.month() == 1 {
        NaiveDate::from_ymd_opt(first.year() - 1, 12, 1).unwrap_or(first)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() - 1, 1).unwrap_or(first)
    }
}

/// pipeline.report_month: YYYY-MM, else the month before today.
pub fn report_month(value: &str, today: NaiveDate) -> Result<NaiveDate> {
    if value.is_empty() {
        return Ok(month_before(today));
    }
    NaiveDate::parse_from_str(&format!("{value}-01"), "%Y-%m-%d").with_context(|| format!("month {value:?}"))
}

pub fn last_day(m: NaiveDate) -> NaiveDate {
    next_month(m) - Duration::days(1)
}

pub fn next_month(m: NaiveDate) -> NaiveDate {
    if m.month() == 12 {
        NaiveDate::from_ymd_opt(m.year() + 1, 1, 1).unwrap_or(m)
    } else {
        NaiveDate::from_ymd_opt(m.year(), m.month() + 1, 1).unwrap_or(m)
    }
}

/// A range of days.
pub type Span = (NaiveDate, NaiveDate);

/// sources.windows: (sale range, returns range, returns ranges of at most one month).
pub fn windows(month: NaiveDate, today: NaiveDate) -> Result<(Span, Span, Vec<Span>)> {
    let first = month.with_day(1).unwrap_or(month);
    let last = last_day(first);
    let nxt = last + Duration::days(1);
    let ret_end = nxt.with_day(14).unwrap_or(nxt).min(today - Duration::days(1));
    if ret_end < last {
        bail!("returns for {} cannot be read before {}", first.format("%b %Y"), nxt);
    }
    let mut parts = vec![(first, last)];
    if ret_end >= nxt {
        parts.push((nxt, ret_end));
    }
    Ok(((first, last), (first, ret_end), parts))
}

fn day(d: NaiveDate) -> Value {
    json!(d.format("%Y-%m-%d").to_string())
}

fn span(s: Span) -> Value {
    json!([day(s.0), day(s.1)])
}

// ------------------------------------------------------------------ Flipkart returns check

fn parse_when(text: &str) -> Option<NaiveDateTime> {
    let t = text.trim();
    for f in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(x) = NaiveDateTime::parse_from_str(t, f) {
            return Some(x);
        }
    }
    NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// sources.returns_complete on the Returns report's date columns: (complete, why not).
pub fn returns_complete(
    rows: usize,
    dates: &[Option<String>],
    has_cols: bool,
    start: NaiveDate,
    slack: i64,
) -> (bool, String) {
    if rows == 0 {
        return (false, "Returns report is empty".into());
    }
    if !has_cols {
        return (false, "no return dates".into());
    }
    let when: Vec<NaiveDateTime> = dates.iter().filter_map(|d| d.as_deref().and_then(parse_when)).collect();
    let Some(first) = when.iter().min().copied() else {
        return (false, "no return dates".into());
    };
    if first.date() > start + Duration::days(slack) {
        return (false, format!("Returns report starts {}", first.format("%d %b")));
    }
    let begin = start.and_hms_opt(0, 0, 0).unwrap_or_default();
    let last = when.iter().max().copied().unwrap_or(first);
    let span_days = (last - begin)
        .num_microseconds()
        .unwrap_or(0)
        .div_euclid(86_400_000_000);
    let days = (span_days + 1).max(14);
    let early = when.iter().filter(|d| **d < begin + Duration::days(14)).count();
    let expected = when.len() as f64 * 14.0 / days as f64;
    if (early as f64) < expected / 3.0 {
        return (
            false,
            format!("only {early} returns in its first 14 days (about {expected:.0} expected)"),
        );
    }
    (true, String::new())
}

// ------------------------------------------------------------------ canonical lines

/// A recorded table ({"columns", "dtypes", "rows"}).
pub struct Table {
    cols: HashMap<String, usize>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    pub fn read(v: &Value) -> Self {
        let cols = v["columns"]
            .as_array()
            .map(|c| c.iter().enumerate().map(|(i, n)| (as_text(n), i)).collect())
            .unwrap_or_default();
        let rows = v["rows"]
            .as_array()
            .map(|r| r.iter().map(|x| x.as_array().cloned().unwrap_or_default()).collect())
            .unwrap_or_default();
        Self { cols, rows }
    }

    pub fn has(&self, col: &str) -> bool {
        self.cols.contains_key(col)
    }

    pub fn get<'a>(&self, row: &'a [Value], col: &str) -> &'a Value {
        self.cols.get(col).and_then(|&i| row.get(i)).unwrap_or(&Value::Null)
    }
}

fn opt_text(v: &Value) -> Option<String> {
    (!v.is_null()).then(|| as_text(v))
}

/// One portal's canonical lines (business_report's Report, as reconciled.template_source keeps them).
pub struct Rep {
    pub portal: String,
    pub value: Option<String>,
    pub tq: BTreeSet<NaiveDate>,
    pub waiting: BTreeSet<NaiveDate>,
    pub source: Table,
}

fn dates_of(v: &Value) -> BTreeSet<NaiveDate> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| parse_date(&as_text(x))).collect())
        .unwrap_or_default()
}

impl Rep {
    pub fn read(v: &Value) -> Self {
        Self {
            portal: as_text(&v["portal"]),
            value: opt_text(&v["value"]),
            tq: dates_of(&v["tq"]),
            waiting: dates_of(&v["waiting"]),
            source: Table::read(&v["source"]),
        }
    }
}

/// A line of the analysis (reconciled.template_rows; engine.COLUMNS + STATE).
#[derive(Clone, Debug)]
pub struct Line {
    pub month: String,
    pub portal: String,
    pub brand: Option<String>,
    pub order_id: Value,
    pub seller_sku: Value,
    pub my_sku: Option<String>,
    pub qty: Option<i64>,
    pub category: Option<String>,
    pub returned: bool,
    pub reason: Option<String>,
    pub price: Option<f64>,
    pub cost: Option<f64>,
    pub state: Option<String>,
}

fn num_of(v: &Value) -> Option<f64> {
    if v.is_null() { None } else { py_float_of(v) }
}

/// engine.cost_for: the Cost Sheet is per style, so the SKU without its size first, then the whole SKU.
pub fn cost_for(my_sku: Option<&str>, cost: &HashMap<String, f64>) -> Option<f64> {
    if cost.is_empty() {
        return None;
    }
    let sku = my_sku.unwrap_or("").trim().to_uppercase();
    let style = STYLE_TAIL.replace(&sku, "").to_string();
    cost.get(&style).or_else(|| cost.get(&sku)).copied()
}

fn order_month(t: &Table, row: &[Value]) -> Option<NaiveDate> {
    parse_date(&as_text(t.get(row, "ORDER MONTH")))
}

fn counted(t: &Table, row: &[Value]) -> bool {
    matches!(
        t.get(row, "FINAL STATUS").as_str(),
        Some("Delivered" | "Customer Return")
    )
}

/// reconciled.template_rows: the order month's delivered and customer-return lines, or why not (its ValueError).
pub fn template_rows(
    rep: &Rep,
    month: NaiveDate,
    account: &str,
    cost: &HashMap<String, f64>,
    not_final: bool,
) -> std::result::Result<Vec<Line>, String> {
    if rep.tq.contains(&month) && !(not_final && rep.waiting.contains(&month)) {
        return Err(if rep.waiting.contains(&month) {
            "the returns window to the next month's 14th is not over".into()
        } else {
            "the order month's or next month's return report is missing".into()
        });
    }
    let t = &rep.source;
    let rows: Vec<&Vec<Value>> = t
        .rows
        .iter()
        .filter(|r| order_month(t, r) == Some(month) && counted(t, r))
        .filter(|r| account.is_empty() || as_text(t.get(r, "ACCOUNT")) == account)
        .collect();
    if rows.is_empty() {
        return Err("no delivered or customer-return units for this order month".into());
    }
    let sku_col = match rep.portal.as_str() {
        "MYNTRA" => "SELLER SKU CODE",
        "FLIPKART" => "SKU",
        _ => "SELLER SKU",
    };
    let id_col = match rep.portal.as_str() {
        "MYNTRA" => "ORDER LINE ID",
        "FLIPKART" => "ORDER ITEM ID",
        _ => "CUST ORDER NO",
    };
    let name = if account.is_empty() {
        rep.portal.clone()
    } else {
        format!("MYNTRA {account}")
    };
    let tag = month.format("%m-%Y").to_string();
    Ok(rows
        .into_iter()
        .map(|r| {
            let qty = num_of(t.get(r, "QTY"))
                .filter(|x| x.is_finite())
                .map(|x| x.trunc() as i64);
            let mut price = rep.value.as_deref().and_then(|c| num_of(t.get(r, c)));
            if rep.portal != "MYNTRA" {
                price = match (price, qty) {
                    (Some(p), Some(q)) => Some(p / q as f64),
                    _ => None,
                };
            }
            let returned = t.get(r, "FINAL STATUS").as_str() == Some("Customer Return");
            let my_sku = [t.get(r, "FINAL SKU"), t.get(r, "MY SKU"), t.get(r, sku_col)]
                .into_iter()
                .find_map(opt_text);
            Line {
                month: tag.clone(),
                portal: name.clone(),
                brand: opt_text(t.get(r, "BRAND")),
                order_id: t.get(r, id_col).clone(),
                seller_sku: t.get(r, sku_col).clone(),
                cost: cost_for(my_sku.as_deref(), cost),
                my_sku,
                qty,
                category: opt_text(t.get(r, "CATEGORY")),
                returned,
                reason: Some(if returned {
                    opt_text(t.get(r, "REASON")).unwrap_or_else(|| "blank".into())
                } else {
                    "blank".into()
                }),
                price,
                state: if t.has("STATE") {
                    opt_text(t.get(r, "STATE"))
                } else {
                    None
                },
            }
        })
        .collect())
}

/// reconciled.history_rows: the portal's lines of these order months (the SKU sheets' last 12 months). A month whose
/// orders or returns are not known has none, so it shows "-", never 0 %. None when no month has any.
pub fn history_rows(rep: &Rep, months: &[NaiveDate], account: &str, not_final: bool) -> Option<Vec<Line>> {
    let none = HashMap::new();
    let mut out = vec![];
    let mut any = false;
    for m in months {
        if let Ok(l) = template_rows(rep, *m, account, &none, not_final) {
            any = true;
            out.extend(l);
        }
    }
    any.then_some(out)
}

/// reconciled.business_figures: (sold, returned) of an order month as the business report counts them.
pub fn business_figures(rep: &Rep, month: NaiveDate, account: &str) -> (f64, f64) {
    let t = &rep.source;
    let (mut s, mut r) = (0.0, 0.0);
    for row in &t.rows {
        if order_month(t, row) != Some(month) || (!account.is_empty() && as_text(t.get(row, "ACCOUNT")) != account) {
            continue;
        }
        let q = num_of(t.get(row, "QTY")).unwrap_or(0.0);
        match t.get(row, "FINAL STATUS").as_str() {
            Some("Delivered") => s += q,
            Some("Customer Return") => {
                s += q;
                r += q;
            }
            _ => {}
        }
    }
    (s, r)
}

/// Python's f"{x:,.0f}".
fn commas0(x: f64) -> String {
    let t = format!("{x:.0}");
    let (neg, digits) = t.strip_prefix('-').map_or((false, t.as_str()), |d| (true, d));
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if neg { format!("-{out}") } else { out }
}

fn units(lines: &[Line]) -> (i64, i64) {
    let s = lines.iter().filter_map(|l| l.qty).sum();
    let r = lines.iter().filter(|l| l.returned).filter_map(|l| l.qty).sum();
    (s, r)
}

/// reconciled.check_against_business: the units must be the business report's, unit for unit.
pub fn check_against_business(name: &str, lines: &[Line], sold: f64, returned: f64) -> std::result::Result<(), String> {
    let (mine, back) = units(lines);
    let (mine, back) = (mine as f64, back as f64);
    if mine != sold || back != returned {
        return Err(format!(
            "{name}: return analysis {} sold / {} returned, business report {} / {} for the same order month: not published",
            commas0(mine),
            commas0(back),
            commas0(sold),
            commas0(returned)
        ));
    }
    Ok(())
}

// ------------------------------------------------------------------ master

/// engine._date: an Excel date read as text, or typed by hand.
fn master_date(v: &Value) -> Option<NaiveDateTime> {
    let s = as_text(v);
    let s = s.trim();
    let head: String = s.chars().take(19).collect();
    if let Ok(t) = NaiveDateTime::parse_from_str(&head, "%Y-%m-%d %H:%M:%S") {
        return Some(t);
    }
    ["%Y-%m-%d", "%d-%m-%Y", "%d/%m/%Y"]
        .iter()
        .find_map(|f| NaiveDate::parse_from_str(s, f).ok())
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// The master's design numbers and listing dates (engine.load_master).
pub struct Master {
    pub design: HashMap<String, String>,
    /// (channel, FINAL SKU) -> earliest listing date
    pub launch: Vec<(String, String, NaiveDateTime)>,
}

impl Master {
    pub fn read(t: &Table) -> Self {
        let mut designs: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
        let mut launch: BTreeMap<(String, String), Option<NaiveDateTime>> = BTreeMap::new();
        for row in &t.rows {
            let Some(sku) = opt_text(t.get(row, "FINAL SKU")) else {
                continue;
            };
            if let Some(d) = opt_text(t.get(row, "DESIGN-NO")) {
                *designs.entry(sku.clone()).or_default().entry(d).or_default() += 1;
            }
            let when = t.get(row, "PORTAL LISTING DATE");
            if !when.is_null()
                && let Some(channel) = opt_text(t.get(row, "Channel Name"))
            {
                let d = master_date(when);
                let e = launch.entry((channel, sku)).or_insert(None);
                *e = match (*e, d) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
        }
        let design = designs
            .into_iter()
            .filter_map(|(sku, counts)| {
                let best = counts.values().max().copied()?;
                counts.into_iter().find(|(_, c)| *c == best).map(|(d, _)| (sku, d))
            })
            .collect();
        let launch = launch
            .into_iter()
            .filter_map(|((c, s), d)| d.map(|d| (c, s, d)))
            .collect();
        Self { design, launch }
    }

    /// engine.launch_dates: the earliest listing date of each FINAL SKU on these portals' channels.
    pub fn launch_dates(&self, portals: &[&str]) -> HashMap<String, NaiveDateTime> {
        let channels: Vec<&str> = portals
            .iter()
            .flat_map(|p| portal_channels(p).iter().copied())
            .collect();
        let mut out: HashMap<String, NaiveDateTime> = HashMap::new();
        for (c, sku, d) in &self.launch {
            if channels.contains(&c.as_str()) {
                out.entry(sku.clone()).and_modify(|x| *x = (*x).min(*d)).or_insert(*d);
            }
        }
        out
    }
}

// ------------------------------------------------------------------ report rows

/// engine.merge_one: the reason's group, or the reason itself.
pub fn merge_one(reason: &str) -> String {
    let text = reason
        .replace('_', " ")
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    REASON_GROUPS
        .iter()
        .find(|(_, p)| p.is_match(&text))
        .map_or_else(|| reason.to_string(), |(g, _)| (*g).to_string())
}

/// engine.clean_state: a state code or spelling as the name STATE_ZONE uses.
pub fn clean_state(raw: Option<&str>) -> Option<&'static str> {
    let key = raw.unwrap_or("").trim().to_uppercase();
    STATE_ALIASES
        .iter()
        .find(|(a, _)| *a == key)
        .map(|(_, s)| *s)
        .or_else(|| {
            STATE_ZONE
                .iter()
                .find(|(s, _)| s.to_uppercase() == key)
                .map(|(s, _)| *s)
        })
}

fn zone_of(state: &str) -> Option<&'static str> {
    STATE_ZONE.iter().find(|(s, _)| *s == state).map(|(_, z)| *z)
}

/// engine.prepare: the report's working columns.
pub fn prepare(lines: &[Line]) -> Vec<Prep> {
    lines
        .iter()
        .map(|l| {
            let state = clean_state(l.state.as_deref());
            Prep {
                portal: l.portal.clone(),
                brand: l.brand.clone().unwrap_or_else(|| "UNMAPPED".into()),
                category: l.category.clone().unwrap_or_else(|| "UNMAPPED".into()),
                my_sku: l.my_sku.clone().unwrap_or_else(|| "UNMAPPED".into()),
                qty: l.qty,
                ret: if l.returned { l.qty } else { Some(0) },
                month: NaiveDate::parse_from_str(&format!("01-{}", l.month), "%d-%m-%Y").unwrap_or_default(),
                is_return: l.returned,
                reason: if l.returned {
                    l.reason.as_deref().map(merge_one)
                } else {
                    l.reason.clone()
                },
                raw_reason: l.reason.clone(),
                state: state.map(str::to_string),
                raw_state: l.state.clone(),
                zone: state.and_then(zone_of),
            }
        })
        .collect()
}

/// engine.finish: the template's rows, sorted by MY SKU, BRAND, ORDER STATUS (blanks last).
pub fn finish(lines: &[Line]) -> Vec<Line> {
    let mut out = lines.to_vec();
    let key = |o: &Option<String>| (o.is_none(), o.clone());
    out.sort_by(|a, b| {
        key(&a.my_sku)
            .cmp(&key(&b.my_sku))
            .then_with(|| key(&a.brand).cmp(&key(&b.brand)))
            .then_with(|| status(a).cmp(status(b)))
    });
    out
}

fn status(l: &Line) -> &'static str {
    if l.returned { "Return" } else { "Delivered" }
}

fn template_cells(l: &Line) -> Vec<String> {
    let f = |x: Option<f64>| x.map(crate::shadow_kit::py_float).unwrap_or_default();
    vec![
        l.month.clone(),
        l.portal.clone(),
        l.brand.clone().unwrap_or_default(),
        as_text(&l.order_id),
        as_text(&l.seller_sku),
        l.my_sku.clone().unwrap_or_default(),
        l.qty.map(|q| q.to_string()).unwrap_or_default(),
        l.category.clone().unwrap_or_default(),
        status(l).into(),
        l.reason.clone().unwrap_or_default(),
        f(l.price),
        f(l.cost),
    ]
}

// ------------------------------------------------------------------ builds

/// One built report: the summary Python returns with it, and Rust's workbook.
pub struct Built {
    pub portal: String,
    pub month: String,
    pub sold: i64,
    pub returned: i64,
    pub rate: f64,
    pub stats: Value,
    pub lines: Option<Vec<Line>>,
    pub report: PathBuf,
}

impl Built {
    fn summary(&self) -> Value {
        json!({"portal": self.portal, "month": self.month, "sold": self.sold, "returned": self.returned,
               "rate": self.rate, "stats": self.stats})
    }
}

/// Where the shadow writes its own workbooks (never the run's folders).
pub struct Out {
    dir: PathBuf,
    n: usize,
}

impl Out {
    pub fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "edots-ops-returns-shadow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir, n: 0 })
    }

    fn path(&mut self, name: &str) -> PathBuf {
        self.n += 1;
        let d = self.dir.join(self.n.to_string());
        let _ = std::fs::create_dir_all(&d);
        d.join(name)
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A report's last 12 months: the rows of those order months and the months themselves.
pub type Hist<'a> = (Option<&'a [Line]>, &'a [NaiveDate]);

#[allow(clippy::too_many_arguments)]
fn report_of(
    out: &mut Out,
    lines: &[Line],
    name: &str,
    tag: &str,
    master: &Master,
    launch_for: &[&str],
    hist: Hist,
) -> Result<PathBuf> {
    let path = out.path(&format!("{name} SALE RETURN ANALYSIS {tag}.xlsx"));
    let old = hist.0.map(prepare);
    write_report(
        &path,
        &prepare(lines),
        &master.design,
        &master.launch_dates(launch_for),
        old.as_deref(),
        hist.1,
    )?;
    Ok(path)
}

fn rate_of(sold: i64, returned: i64) -> f64 {
    if sold != 0 {
        returned as f64 / sold as f64 * 100.0
    } else {
        0.0
    }
}

/// engine.write_combined: MYNTRA COMBINED and ALL PORTAL from the portals' lines, one spelling per brand.
/// `hist`: each portal's lines of `months` (the SKU sheets' last 12 months).
pub fn write_combined(
    out: &mut Out,
    built: &[(String, Vec<Line>)],
    master: &Master,
    tag: &str,
    hist: &HashMap<String, Option<Vec<Line>>>,
    months: &[NaiveDate],
) -> Result<Vec<Built>> {
    let mut results = vec![];
    let myntra: Vec<&(String, Vec<Line>)> = built.iter().filter(|b| b.0.starts_with("MYNTRA")).collect();
    let all: Vec<&(String, Vec<Line>)> = built.iter().collect();
    for (name, parts) in [("MYNTRA COMBINED", myntra), ("ALL PORTAL", all)] {
        if parts.len() < 2 {
            continue;
        }
        let mut lines: Vec<Line> = parts.iter().flat_map(|p| p.1.iter().cloned()).collect();
        let key = |b: &str| brand_alias(b.trim().to_lowercase());
        let mut counts: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
        for l in &lines {
            if let Some(b) = &l.brand {
                *counts.entry(key(b)).or_default().entry(b.clone()).or_default() += 1;
            }
        }
        let best: HashMap<String, String> = counts
            .into_iter()
            .filter_map(|(k, c)| {
                let top = c.values().max().copied()?;
                c.into_iter().find(|(_, n)| *n == top).map(|(b, _)| (k, b))
            })
            .collect();
        for l in &mut lines {
            l.brand = l.brand.as_deref().and_then(|b| best.get(&key(b)).cloned());
        }
        // the older months keep a spelling the report's own month does not have
        let old: Vec<&Vec<Line>> = parts
            .iter()
            .filter_map(|p| hist.get(&p.0).and_then(Option::as_ref))
            .collect();
        let old: Option<Vec<Line>> = (!old.is_empty()).then(|| {
            old.into_iter()
                .flatten()
                .cloned()
                .map(|mut l| {
                    l.brand = l
                        .brand
                        .as_deref()
                        .map(|b| best.get(&key(b)).cloned().unwrap_or_else(|| b.to_string()));
                    l
                })
                .collect()
        });
        let portals: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
        let report = report_of(out, &lines, name, tag, master, &portals, (old.as_deref(), months))?;
        let (sold, returned) = units(&lines);
        results.push(Built {
            portal: name.into(),
            month: tag.into(),
            sold,
            returned,
            rate: rate_of(sold, returned),
            stats: json!({}),
            lines: None,
            report,
        });
    }
    Ok(results)
}

/// The month's results and the portals left out (with why).
pub type Month = (Vec<Built>, Vec<(String, String)>);

/// reconciled.build_month on the recorded canonical lines: the results and the portals left out.
pub fn build_month(
    out: &mut Out,
    month: NaiveDate,
    reps: &[Rep],
    allowed: Option<&BTreeSet<String>>,
    cost: &HashMap<String, f64>,
    master: &Master,
) -> Result<Month> {
    let tag = month.format("%b-%y").to_string().to_uppercase();
    let (mut built, mut results, mut skipped) = (vec![], vec![], vec![]);
    let months = last_months(month, 12);
    let mut hist: HashMap<String, Option<Vec<Line>>> = HashMap::new();
    for rep in reps {
        let names: Vec<String> = if rep.portal == "MYNTRA" {
            MYNTRA_ACCOUNTS.iter().map(|a| format!("MYNTRA {a}")).collect()
        } else {
            vec![rep.portal.clone()]
        };
        for name in names {
            if allowed.is_some_and(|a| !a.contains(&name)) {
                continue;
            }
            let account = if rep.portal == "MYNTRA" {
                name.rsplit(' ').next().unwrap_or("")
            } else {
                ""
            };
            let lines = match template_rows(rep, month, account, cost, true) {
                Ok(l) => l,
                Err(e) => {
                    skipped.push((name, e));
                    continue;
                }
            };
            let (sold_b, ret_b) = business_figures(rep, month, account);
            if let Err(e) = check_against_business(&name, &lines, sold_b, ret_b) {
                skipped.push((name, e));
                continue;
            }
            let mut stats = Map::new();
            stats.insert("source".into(), json!("Business Reporting order lines"));
            if rep.waiting.contains(&month) {
                stats.insert(
                    "not_final".into(),
                    json!(format!(
                        "{name}: not final, the returns window to the next month's 14th is not over (the business report shows these returns as - until then)"
                    )),
                );
            }
            let old = history_rows(rep, &months, account, true);
            let report = report_of(
                out,
                &lines,
                &name,
                &tag,
                master,
                &[name.as_str()],
                (old.as_deref(), &months),
            )?;
            hist.insert(name.clone(), old);
            let (sold, returned) = units(&lines);
            results.push(Built {
                portal: name.clone(),
                month: tag.clone(),
                sold,
                returned,
                rate: returned as f64 / sold as f64 * 100.0,
                stats: Value::Object(stats),
                lines: Some(lines.clone()),
                report,
            });
            built.push((name, lines));
        }
    }
    results.extend(write_combined(out, &built, master, &tag, &hist, &months)?);
    Ok((results, skipped))
}

/// engine.build_period: a report per portal over several months plus the combined ones, all named `tag`.
/// `hist`: each portal's lines of `months`, the last 12 order months.
pub fn build_period(
    out: &mut Out,
    frames: &[(String, Vec<Line>)],
    tag: &str,
    master: &Master,
    hist: &HashMap<String, Option<Vec<Line>>>,
    months: &[NaiveDate],
) -> Result<Vec<Built>> {
    let mut results = vec![];
    for (portal, lines) in frames {
        let old = hist.get(portal).and_then(Option::as_deref);
        let report = report_of(out, lines, portal, tag, master, &[portal.as_str()], (old, months))?;
        let (sold, returned) = units(lines);
        results.push(Built {
            portal: portal.clone(),
            month: tag.into(),
            sold,
            returned,
            rate: rate_of(sold, returned),
            stats: json!({}),
            lines: None,
            report,
        });
    }
    results.extend(write_combined(out, frames, master, tag, hist, months)?);
    Ok(results)
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// datetime.strptime(text, "%b-%y").date(), with Python's error text.
fn mon_yy(text: &str) -> std::result::Result<NaiveDate, String> {
    let bad = || {
        format!(
            "time data {} does not match format '%b-%y'",
            crate::shadow_kit::py_repr(&json!(text))
        )
    };
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 6 || chars[3] != '-' || !chars[4].is_ascii_digit() || !chars[5].is_ascii_digit() {
        return Err(bad());
    }
    let m: String = chars[..3].iter().collect::<String>().to_lowercase();
    let Some(i) = MONTHS.iter().position(|x| *x == m) else {
        return Err(bad());
    };
    if chars.len() > 6 {
        let rest: String = chars[6..].iter().collect();
        return Err(format!("unconverted data remains: {rest}"));
    }
    let yy: i32 = chars[4..6].iter().collect::<String>().parse().map_err(|_| bad())?;
    let year = if yy < 69 { 2000 + yy } else { 1900 + yy };
    NaiveDate::from_ymd_opt(year, i as u32 + 1, 1).ok_or_else(bad)
}

/// What yearly.rebuild_year gives: the reports, their months and notes.
pub struct Year {
    pub results: Vec<Built>,
    pub months: Vec<String>,
    pub notes: Vec<String>,
    pub frames: Vec<(String, Vec<Line>)>,
}

/// yearly.rebuild_year from the names of the saved months (Drive Yearly/<YYYY>/) and the canonical lines.
pub fn rebuild_year(
    out: &mut Out,
    names: Option<&[String]>,
    year: i32,
    reps: &[Rep],
    cost: &HashMap<String, f64>,
    master: &Master,
) -> std::result::Result<Option<Year>, String> {
    let Some(names) = names else { return Ok(None) };
    let mut months: Vec<(&str, BTreeSet<NaiveDate>)> = vec![];
    for portal in PORTALS {
        let mut got = BTreeSet::new();
        for n in names {
            if n.starts_with(&format!("{portal} ")) && n.ends_with(".csv") {
                let inner: String = n.chars().skip(portal.chars().count() + 1).collect();
                let inner: String = inner.chars().take(inner.chars().count().saturating_sub(4)).collect();
                got.insert(mon_yy(&inner)?);
            }
        }
        months.push((portal, got));
    }
    if months.iter().all(|(_, m)| m.is_empty()) {
        return Ok(None);
    }
    let latest = months.iter().flat_map(|(_, m)| m.iter().copied()).max();
    let last = latest.map(|l| last_months(l, 12)).unwrap_or_default();
    let mut hist: HashMap<String, Option<Vec<Line>>> = HashMap::new();
    let mut notes = vec![];
    let mut frames: Vec<(String, Vec<Line>)> = vec![];
    for (portal, values) in &months {
        let (source, account) = portal.split_once(' ').unwrap_or((portal, ""));
        let Some(rep) = reps.iter().find(|r| r.portal == source) else {
            if !values.is_empty() {
                notes.push(format!("{portal} left out: canonical source unavailable"));
            }
            continue;
        };
        let mut lines = vec![];
        for m in values {
            match template_rows(rep, *m, account, cost, false) {
                Ok(l) => lines.extend(l),
                Err(e) => notes.push(format!(
                    "{portal} {} left out: {e}",
                    m.format("%b-%y").to_string().to_uppercase()
                )),
            }
        }
        if !lines.is_empty() {
            frames.push((portal.to_string(), lines));
            hist.insert(portal.to_string(), history_rows(rep, &last, account, false));
        }
    }
    if frames.is_empty() {
        return Ok(None);
    }
    let results = build_period(out, &frames, &year.to_string(), master, &hist, &last).map_err(|e| format!("{e:#}"))?;
    let months: Vec<String> = frames
        .iter()
        .flat_map(|(_, l)| l.iter().map(|x| x.month.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(Some(Year {
        results,
        months,
        notes,
        frames,
    }))
}

// ------------------------------------------------------------------ texts

fn table_lines(results: &[(String, i64, i64, f64)]) -> String {
    let mut lines = vec![format!("{:<9}{:>6}{:>5}{:>5}", "Portal", "Sale", "Ret", "%")];
    for (portal, sold, returned, rate) in results {
        if portal == "MYNTRA COMBINED" || portal == "ALL PORTAL" {
            lines.push("-".repeat(25));
        }
        let name: String = short(portal).chars().take(9).collect();
        lines.push(format!("{name:<9}{sold:>6}{returned:>5}{rate:>5.1}"));
    }
    lines.join("\n")
}

fn notes_block(out: &mut Vec<String>, notes: &[String]) {
    if !notes.is_empty() {
        out.push(String::new());
        out.push("⚠️ <b>Notes</b>".into());
        out.extend(notes.iter().map(|n| format!("• {}", esc(n))));
    }
}

/// pipeline.summary_text: the month's Telegram table.
pub fn summary_text(results: &[(String, i64, i64, f64)], tag: &str, sale: Span, ret: Span, notes: &[String]) -> String {
    let f = |d: NaiveDate| d.format("%d %b").to_string();
    let mut out = vec![
        format!("📦 <b>Return Analysis · {}</b>", esc(tag)),
        format!(
            "<i>sale {} - {} · returns {} - {}</i>",
            f(sale.0),
            f(sale.1),
            f(ret.0),
            f(ret.1)
        ),
        String::new(),
        format!("<pre>{}</pre>", esc(&table_lines(results))),
        String::new(),
        format!("📁 Drive: RETURN ANALYSIS / Output / {}", esc(tag)),
    ];
    notes_block(&mut out, notes);
    out.join("\n")
}

/// pipeline.yearly_text: the year's table.
pub fn yearly_text(
    results: &[(String, i64, i64, f64)],
    months: &[String],
    year: i32,
    notes: &[String],
    heading: &str,
) -> String {
    let m = |t: &str| NaiveDate::parse_from_str(&format!("01-{t}"), "%d-%m-%Y").ok();
    let span = match (months.first().and_then(|x| m(x)), months.last().and_then(|x| m(x))) {
        (Some(a), Some(b)) => format!("{} - {}", a.format("%b"), b.format("%b %Y")),
        _ => year.to_string(),
    };
    let mut out = vec![
        format!(
            "📅 <b>{} · {year}</b>",
            if heading.is_empty() {
                "Yearly Return Analysis"
            } else {
                heading
            }
        ),
        format!("<i>{span} ({} months)</i>", months.len()),
        String::new(),
        format!("<pre>{}</pre>", esc(&table_lines(results))),
        String::new(),
        format!("📁 Drive: RETURN ANALYSIS / Output / {year}"),
    ];
    notes_block(&mut out, notes);
    out.join("\n")
}

/// sale.pipeline.session_alert: the Myntra sessions that ended.
pub fn session_alert(alerts: &[String]) -> String {
    let mut out = vec!["🔐 <b>Myntra partner portal session</b>".to_string()];
    out.extend(alerts.iter().map(|a| format!("• {}", esc(a))));
    out.push(String::new());
    out.push(
        "Renew it: log in on the Myntra partner portal with that account, copy the <code>cookie:</code> request header \
         (DevTools > Network > a partnersapi request), then run <code>python scripts/myntra/myntra_session.py ACCOUNT</code> \
         (MAIN / DBCC / FMCC)."
            .into(),
    );
    out.join("\n")
}

/// pipeline.run_request's messages: the sessions that ended, then the requests that failed.
pub fn request_messages(problems: &[String], alerts: &[String]) -> Vec<String> {
    let mut msgs = vec![];
    if !alerts.is_empty() {
        msgs.push(session_alert(alerts));
    }
    if !problems.is_empty() {
        msgs.push(format!(
            "📦 <b>Return Analysis · report request</b>\n<i>the report run will try again</i>\n\n{}",
            problems
                .iter()
                .map(|p| format!("• {}", esc(p)))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    msgs
}

// ------------------------------------------------------------------ dashboard (dash.py)

const TOP: usize = 8;

fn dash_rate(sold: f64, returned: f64) -> f64 {
    if sold != 0.0 {
        py_round(returned / sold * 100.0, 2)
    } else {
        0.0
    }
}

/// dash._labels: one spelling per value (its most common; of equally common ones the smallest).
fn labels(values: &[Option<String>], brand: bool) -> Vec<String> {
    let v: Vec<String> = values
        .iter()
        .map(|x| x.as_deref().unwrap_or("-").trim().to_string())
        .collect();
    let key = |x: &str| {
        if brand {
            brand_alias(x.to_lowercase())
        } else {
            x.to_lowercase()
        }
    };
    let mut counts: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
    for x in &v {
        *counts.entry(key(x)).or_default().entry(x.clone()).or_default() += 1;
    }
    let best: HashMap<String, String> = counts
        .into_iter()
        .filter_map(|(k, c)| {
            let top = c.values().max().copied()?;
            c.into_iter().find(|(_, n)| *n == top).map(|(b, _)| (k, b))
        })
        .collect();
    v.iter().map(|x| best[&key(x)].clone()).collect()
}

fn ranked(groups: BTreeMap<String, (i64, i64)>) -> Vec<(String, i64, i64)> {
    let mut g: Vec<(String, i64, i64)> = groups.into_iter().map(|(k, (q, r))| (k, q, r)).collect();
    g.sort_by_key(|x| std::cmp::Reverse(x.1));
    g
}

fn split(df: &[Line], column: &str) -> Value {
    if df.is_empty() {
        return json!([]);
    }
    let values: Vec<Option<String>> = df
        .iter()
        .map(|l| match column {
            "BRAND" => l.brand.clone(),
            "CATEGORY" => l.category.clone(),
            _ => l.state.clone(),
        })
        .collect();
    let names = labels(&values, column == "BRAND");
    let mut g: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for (l, name) in df.iter().zip(names) {
        let e = g.entry(name).or_default();
        e.0 += l.qty.unwrap_or(0);
        if l.returned {
            e.1 += l.qty.unwrap_or(0);
        }
    }
    let g: BTreeMap<String, (i64, i64)> = g.into_iter().filter(|(_, (q, _))| *q >= 20).collect();
    Value::Array(
        ranked(g)
            .into_iter()
            .take(TOP)
            .map(|(k, q, r)| json!({"name": k, "sold": q, "returned": r, "rate": dash_rate(q as f64, r as f64)}))
            .collect(),
    )
}

/// dash._reason: AJIO / Flipkart reason codes read like Myntra's.
fn dash_reason(text: Option<&str>) -> String {
    let t = text.unwrap_or("").trim().to_string();
    if t.is_empty() || ["nan", "none", "-"].contains(&t.to_lowercase().as_str()) {
        return "Not given".into();
    }
    let has_cased = t.chars().any(|c| c.is_lowercase() || c.is_uppercase());
    let upper = has_cased && !t.chars().any(char::is_lowercase);
    if t.contains('_') || upper {
        let low = t.replace('_', " ").trim().to_lowercase();
        let mut cs = low.chars();
        return match cs.next() {
            Some(c) => c.to_uppercase().chain(cs).collect(),
            None => String::new(),
        };
    }
    t
}

fn reasons(df: &[Line]) -> Value {
    let ret: Vec<&Line> = df.iter().filter(|l| l.returned).collect();
    if ret.is_empty() {
        return json!([]);
    }
    let mut g: BTreeMap<String, i64> = BTreeMap::new();
    for l in &ret {
        *g.entry(dash_reason(l.reason.as_deref())).or_default() += l.qty.unwrap_or(0);
    }
    let total: i64 = g.values().sum();
    let mut v: Vec<(String, i64)> = g.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    Value::Array(
        v.into_iter()
            .take(TOP)
            .map(|(k, q)| {
                json!({"name": k.chars().take(60).collect::<String>(), "qty": q, "share": dash_rate(total as f64, q as f64)})
            })
            .collect(),
    )
}

fn by_month(df: &[Line]) -> Value {
    let mut g: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for l in df {
        let Ok(d) = NaiveDate::parse_from_str(&format!("01-{}", l.month), "%d-%m-%Y") else {
            continue;
        };
        let e = g.entry(d.format("%Y-%m").to_string()).or_default();
        e.0 += l.qty.unwrap_or(0);
        if l.returned {
            e.1 += l.qty.unwrap_or(0);
        }
    }
    Value::Array(
        g.into_iter()
            .map(|(m, (s, r))| json!({"month": m, "sold": s, "returned": r, "rate": dash_rate(s as f64, r as f64)}))
            .collect(),
    )
}

fn portal_block(df: &[Line]) -> Value {
    let (sold, returned) = units(df);
    json!({"sold": sold, "returned": returned, "rate": dash_rate(sold as f64, returned as f64),
           "months": by_month(df), "reasons": reasons(df), "brands": split(df, "BRAND"),
           "categories": split(df, "CATEGORY"), "states": split(df, "STATE")})
}

/// dash.details: per portal, plus MYNTRA COMBINED and ALL PORTAL when there is more than one.
pub fn details(frames: &[(String, Vec<Line>)]) -> Value {
    let frames: Vec<&(String, Vec<Line>)> = frames.iter().filter(|f| !f.1.is_empty()).collect();
    let mut out = Map::new();
    for (name, df) in &frames {
        out.insert(name.clone(), portal_block(df));
    }
    let myntra: Vec<&(String, Vec<Line>)> = frames.iter().copied().filter(|f| f.0.starts_with("MYNTRA")).collect();
    if myntra.len() > 1 {
        let all: Vec<Line> = myntra.iter().flat_map(|f| f.1.iter().cloned()).collect();
        out.insert("MYNTRA COMBINED".into(), portal_block(&all));
    }
    if frames.len() > 1 {
        let all: Vec<Line> = frames.iter().flat_map(|f| f.1.iter().cloned()).collect();
        out.insert("ALL PORTAL".into(), portal_block(&all));
    }
    Value::Object(out)
}

fn portals_of(results: &[Built]) -> Value {
    Value::Array(
        results
            .iter()
            .map(|r| json!({"portal": r.portal, "sold": r.sold, "returned": r.returned, "rate": r.rate}))
            .collect(),
    )
}

fn table_of(results: &[Built]) -> Vec<(String, i64, i64, f64)> {
    results
        .iter()
        .map(|r| (r.portal.clone(), r.sold, r.returned, r.rate))
        .collect()
}

// ------------------------------------------------------------------ comparing

fn texts(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(as_text).collect())
        .unwrap_or_default()
}

fn pair_list(v: &Value) -> Value {
    Value::Array(v.as_array().cloned().unwrap_or_default())
}

/// The `<mergeCell ref>` of each sheet (both writers save sheet N as xl/worksheets/sheetN.xml, in order).
fn merges(path: &Path, sheets: usize) -> Result<Vec<Vec<String>>> {
    use std::io::Read;
    static MERGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<mergeCell ref="([^"]+)""#).expect("regex"));
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let mut out = vec![];
    for i in 1..=sheets {
        let mut s = String::new();
        if let Ok(mut f) = zip.by_name(&format!("xl/worksheets/sheet{i}.xml")) {
            f.read_to_string(&mut s)?;
        }
        out.push(MERGE.captures_iter(&s).map(|c| c[1].to_string()).collect());
    }
    Ok(out)
}

/// Python's workbook against Rust's: sheet names, every sheet cell by cell with its style, the merged cells and the
/// saved results of the formulas. One check.
fn same_workbook(r: &mut Report, label: &str, python: &Path, rust: &Path) {
    let run = || -> Result<(bool, String, Value)> {
        let (p, q) = (Look::read(python)?, Look::read(rust)?);
        let names = |l: &Look| l.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        if names(&p) != names(&q) {
            return Ok((
                false,
                "sheets differ".into(),
                json!({"python": names(&p), "rust": names(&q)}),
            ));
        }
        let mut scratch = Report::new("returns");
        for (a, b) in p.sheets.iter().zip(&q.sheets) {
            compare_sheet(&mut scratch, &a.name, (&p, a), (&q, b), Depth::Full);
            let mut results = vec![];
            for (at, c) in &a.cells {
                if let Some(d) = b.cells.get(at)
                    && c.formula.is_some()
                    && d.formula.is_some()
                {
                    let same = match (&c.kind, &d.kind) {
                        (Kind::Num(x), Kind::Num(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
                        (x, y) => x == y,
                    };
                    if !same {
                        results.push(json!({"cell": format!("{}{}", crate::xlsx_look::letter(at.1), at.0),
                                            "python": format!("{:?}", c.kind), "rust": format!("{:?}", d.kind)}));
                    }
                }
            }
            scratch.add(
                &format!("{} formula results", a.name),
                results.is_empty(),
                String::new(),
                Value::Array(results),
            );
        }
        let (mp, mq) = (merges(python, p.sheets.len())?, merges(rust, q.sheets.len())?);
        scratch.add(
            "merged cells",
            mp == mq,
            String::new(),
            if mp == mq {
                Value::Null
            } else {
                json!({"python": mp, "rust": mq})
            },
        );
        let bad: Vec<Value> = scratch
            .checks
            .iter()
            .filter(|c| !c.same)
            .map(|c| json!({"sheet": c.name, "summary": c.summary, "detail": c.detail}))
            .collect();
        Ok((
            bad.is_empty(),
            format!("{} sheets, {} checks differ", p.sheets.len(), bad.len()),
            Value::Array(bad),
        ))
    };
    match run() {
        Ok((same, summary, detail)) => r.add(label, same, summary, detail),
        Err(e) => r.failed(label, &e),
    }
}

/// A CSV as polars writes it, read back as rows of cells.
fn read_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
        } else {
            match c {
                '"' => quoted = true,
                ',' => row.push(std::mem::take(&mut cell)),
                '\n' => {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                '\r' => {}
                c => cell.push(c),
            }
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

fn same_cell(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => (x.is_nan() && y.is_nan()) || x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
        _ => false,
    }
}

const COLUMNS: [&str; 12] = [
    "MONTH",
    "PORTAL",
    "BRAND",
    "ORDER ID",
    "SELLER SKU CODE",
    "MY SKU",
    "QTY",
    "CATEGORY",
    "ORDER STATUS",
    "RETURN/EXCHANGE REASON",
    "SALE PRICE",
    "COST",
];

/// Python's template CSV against Rust's rows.
fn same_template(r: &mut Report, label: &str, python: &Path, lines: &[Line]) {
    let text = match std::fs::read_to_string(python) {
        Ok(t) => t,
        Err(e) => return r.failed(label, &anyhow::anyhow!("reading {}: {e}", python.display())),
    };
    let rows = read_csv(&text);
    let mut diffs = vec![];
    let header: Vec<String> = COLUMNS.iter().map(|c| c.to_string()).collect();
    if rows.first() != Some(&header) {
        diffs.push(json!({"row": 0, "python": rows.first(), "rust": header}));
    }
    let want: Vec<Vec<String>> = finish(lines).iter().map(template_cells).collect();
    let got = rows.get(1..).unwrap_or_default();
    for i in 0..want.len().max(got.len()) {
        match (got.get(i), want.get(i)) {
            (Some(a), Some(b)) if a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_cell(x, y)) => {}
            (a, b) => diffs.push(json!({"row": i + 1, "python": a, "rust": b})),
        }
    }
    let n = diffs.len();
    diffs.truncate(crate::shadow_kit::LIST_CAP);
    r.add(
        label,
        n == 0,
        if n == 0 {
            format!("{} rows", want.len())
        } else {
            format!("{n} rows differ")
        },
        if n == 0 { Value::Null } else { Value::Array(diffs) },
    );
}

fn request_shadow(r: &mut Report, b: &Bundle, sale: Span, parts: &[Span]) {
    // the reports asked for, per account (a request that failed records no line)
    let ids = (12, 4); // portals/myntra.py RETURNS_REPORT_ID, REPORT_ID
    let mut want: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in REQUEST_ACCOUNTS {
        want.insert(
            a.into(),
            vec![
                format!("{a} report {} {}..{}", ids.0, parts[0].0, parts[0].1),
                format!("{a} report {} {}..{}", ids.1, sale.0, sale.1),
            ],
        );
    }
    let ret = b.value("windows")["returns"].clone();
    let ret = (parse_date(&as_text(&ret[0])), parse_date(&as_text(&ret[1])));
    if let (Some(a), Some(c)) = ret {
        want.insert(
            "Flipkart".into(),
            vec![
                format!("Flipkart Sales Report {}..{}", sale.0, sale.1),
                format!("Flipkart Returns {a}..{c}"),
            ],
        );
    }
    let mut got: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in texts(b.value("requested")) {
        let head = line.split(": ").next().unwrap_or("").to_string();
        got.entry(head.split(' ').next().unwrap_or("").to_string())
            .or_default()
            .push(head);
    }
    let rust: Map<String, Value> = got
        .keys()
        .map(|k| (k.clone(), json!(want.get(k).cloned().unwrap_or_default())))
        .collect();
    let python: Map<String, Value> = got.into_iter().map(|(k, v)| (k, json!(v))).collect();
    r.same_value("reports requested", &Value::Object(python), &Value::Object(rust));
    let msgs = request_messages(&texts(b.value("problems")), &texts(b.value("alerts")));
    r.same_value("Telegram messages", b.value("messages"), &json!(msgs));
}

fn complete_shadow(r: &mut Report, b: &Bundle) {
    let Some(checks) = b.value("flipkart_complete").as_array() else {
        return;
    };
    let (mut python, mut rust) = (vec![], vec![]);
    for c in checks {
        let start = parse_date(&as_text(&c["start"])).unwrap_or_default();
        let t = Table::read(&c["dates"]);
        let cols = texts(&c["columns"]);
        let dates: Vec<Option<String>> = t
            .rows
            .iter()
            .map(|row| cols.iter().find_map(|col| opt_text(t.get(row, col))))
            .collect();
        let rows = crate::shadow_kit::num_i64(&c["rows"]).unwrap_or(0) as usize;
        let (ok, why) = returns_complete(
            rows,
            &dates,
            !cols.is_empty(),
            start,
            crate::shadow_kit::num_i64(&c["slack_days"]).unwrap_or(7),
        );
        python.push(c["answer"].clone());
        rust.push(json!([ok, why]));
    }
    r.same_value("Flipkart returns complete", &Value::Array(python), &Value::Array(rust));
}

fn path_of(v: &Value) -> Option<PathBuf> {
    v.as_str().map(PathBuf::from)
}

fn report_shadow(r: &mut Report, b: &Bundle, month: NaiveDate, sale: Span, ret: Span) -> Result<()> {
    let reps: Vec<Rep> = b
        .value("reports")
        .as_array()
        .map(|a| a.iter().map(Rep::read).collect())
        .unwrap_or_default();
    let allowed: Option<BTreeSet<String>> = b.value("allowed").as_array().map(|a| a.iter().map(as_text).collect());
    let cost: HashMap<String, f64> = b
        .value("cost")
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((as_text(&p[0]), py_float_of(&p[1])?)))
                .collect()
        })
        .unwrap_or_default();
    let master = Master::read(&Table::read(b.value("master")));
    let mut out = Out::new()?;
    let (results, skipped) = build_month(&mut out, month, &reps, allowed.as_ref(), &cost, &master)?;
    r.same_value(
        "results",
        &pair_list(b.value("results")).as_array().map_or(json!([]), |a| {
            Value::Array(
                a.iter()
                    .map(|x| {
                        json!({"portal": x["portal"], "month": x["month"], "sold": x["sold"],
                                               "returned": x["returned"], "rate": x["rate"], "stats": x["stats"]})
                    })
                    .collect(),
            )
        }),
        &Value::Array(results.iter().map(Built::summary).collect()),
    );
    let skipped_json = json!(skipped.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>());
    r.same_value("portals left out", b.value("skipped"), &skipped_json);

    // the notes: Python's from before the build, the months not final, the portals left out
    let mut notes = texts(b.value("notes_in"));
    notes.extend(results.iter().filter_map(|x| x.stats.get("not_final").map(as_text)));
    let report_skipped = b.value("report_skipped").as_array().cloned().unwrap_or_default();
    let all_skipped: Vec<(String, String)> = report_skipped
        .iter()
        .map(|x| (as_text(&x[0]), as_text(&x[1])))
        .chain(skipped.iter().cloned())
        .collect();
    for (portal, reason) in &all_skipped {
        if !notes.iter().any(|n| n.starts_with(portal.as_str())) {
            notes.push(format!("{portal} left out: {reason}"));
        }
    }
    if results.is_empty() {
        let rust = format!("no portal could be built: {}", notes.join("; "));
        r.same_text("run stopped", &as_text(b.value("error")), &rust);
        return Ok(());
    }
    if b.value("no_upload").as_bool().unwrap_or(false) {
        notes.push("not uploaded to Drive (test run): output/returns".into());
    }
    r.same_value("notes", b.value("notes"), &json!(notes));

    // each workbook and template
    let py_results = b.value("results").as_array().cloned().unwrap_or_default();
    for x in &results {
        let Some(py) = py_results.iter().find(|p| as_text(&p["portal"]) == x.portal) else {
            continue;
        };
        if let Some(path) = path_of(&py["report"]) {
            same_workbook(r, &format!("workbook {}", x.portal), &path, &x.report);
        }
        if let (Some(path), Some(lines)) = (path_of(&py["template"]), &x.lines) {
            same_template(r, &format!("template {}", x.portal), &path, lines);
        }
    }

    let tag = results[0].month.clone();
    let text = summary_text(&table_of(&results), &tag, sale, ret, &notes);
    r.same_text("Telegram report", &as_text(b.value("text")), &text);
    let alerts = texts(b.value("alerts"));
    let alert = if alerts.is_empty() {
        Value::Null
    } else {
        json!(session_alert(&alerts))
    };
    r.same_value("Telegram session alert", b.value("alert_text"), &alert);
    let caption = results
        .iter()
        .find(|x| x.portal == "ALL PORTAL")
        .map_or(Value::Null, |x| {
            json!(format!(
                "<b>{}</b>",
                esc(&format!("ALL PORTAL SALE RETURN ANALYSIS {}", x.month))
            ))
        });
    r.same_value("Telegram workbook caption", b.value("caption"), &caption);

    // the yearly rebuild (not on a test run)
    if !b.value("no_upload").as_bool().unwrap_or(false) && !b.has("yearly_names") && b.has("yearly_error") {
        // the month's data was not saved (Drive), so the rebuild never ran: outside the port
        r.add(
            "Telegram yearly failure",
            true,
            "before the rebuild (Drive)".into(),
            Value::Null,
        );
    } else if !b.value("no_upload").as_bool().unwrap_or(false) {
        let names: Option<Vec<String>> = b
            .value("yearly_names")
            .as_array()
            .map(|a| a.iter().map(as_text).collect());
        match rebuild_year(&mut out, names.as_deref(), month.year(), &reps, &cost, &master) {
            Ok(Some(year)) => {
                let py = b.value("yearly");
                let rust_results: Vec<Value> = year
                    .results
                    .iter()
                    .map(|x| {
                        json!({"portal": x.portal, "month": x.month, "sold": x.sold, "returned": x.returned,
                                     "rate": x.rate, "months": year.months, "notes": year.notes})
                    })
                    .collect();
                let py_results: Vec<Value> = py["results"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|x| {
                                json!({"portal": x["portal"], "month": x["month"], "sold": x["sold"],
                                             "returned": x["returned"], "rate": x["rate"], "months": x["months"],
                                             "notes": x["notes"]})
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                r.same_value("yearly results", &json!(py_results), &json!(rust_results));
                for x in &year.results {
                    let path = py["results"]
                        .as_array()
                        .and_then(|a| a.iter().find(|p| as_text(&p["portal"]) == x.portal))
                        .and_then(|p| path_of(&p["report"]));
                    if let Some(path) = path {
                        same_workbook(r, &format!("yearly workbook {}", x.portal), &path, &x.report);
                    }
                }
                let text = yearly_text(&table_of(&year.results), &year.months, month.year(), &year.notes, "");
                r.same_text("Telegram yearly report", &as_text(&py["text"]), &text);
                let payload = json!({"year": month.year(), "notes": year.notes, "portals": portals_of(&year.results),
                                     "details": details(&year.frames)});
                r.same_value("dashboard year", b.value("dash_year"), &payload);
            }
            Ok(None) => {
                r.same_value("yearly results", b.value("yearly"), &Value::Null);
            }
            Err(e) => {
                let short: String = e.chars().take(300).collect();
                let msg = format!(
                    "⚠️ <b>Yearly return analysis {} not updated</b>\n\n<code>{}</code>",
                    month.year(),
                    esc(&short)
                );
                r.same_text("Telegram yearly failure", &as_text(b.value("yearly_error")), &msg);
            }
        }
    }

    let frames: Vec<(String, Vec<Line>)> = results
        .iter()
        .filter_map(|x| Some((x.portal.clone(), x.lines.clone()?)))
        .collect();
    let payload = json!({"month": tag, "sale": span(sale), "returns": span(ret), "notes": notes,
                         "portals": portals_of(&results), "details": details(&frames)});
    r.same_value("dashboard", b.value("dash"), &payload);
    Ok(())
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("returns");
    let today = b.date("today")?;
    let month = report_month(&b.text("month_arg").unwrap_or_default(), today)?;
    let (sale, ret, parts) = windows(month, today)?;
    let w = b.value("windows");
    let rust_w =
        json!({"sale": span(sale), "returns": span(ret), "parts": parts.iter().map(|p| span(*p)).collect::<Vec<_>>()});
    r.same_value("windows", w, &rust_w);
    if b.text("mode")? == "request" {
        request_shadow(&mut r, b, sale, &parts);
        return Ok(r);
    }
    complete_shadow(&mut r, b);
    if !b.has("reports") {
        if b.has("error") {
            r.add("run stopped", true, "before the analysis".into(), Value::Null);
        }
        return Ok(r);
    }
    if let Err(e) = report_shadow(&mut r, b, month, sale, ret) {
        r.failed("report", &e);
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day_of(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("date")
    }

    #[test]
    fn reasons_states_and_months() {
        assert_eq!(merge_one("Size_Too_Large"), "Size Too Big");
        assert_eq!(merge_one("wrong size delivered"), "Wrong Size Delivered");
        assert_eq!(merge_one("blank"), "Others");
        assert_eq!(merge_one("Something odd"), "Something odd");
        assert_eq!(clean_state(Some(" delhi ")), Some("Delhi"));
        assert_eq!(clean_state(Some("ORISSA")), Some("Odisha"));
        assert_eq!(clean_state(None), None);
        assert_eq!(mon_yy("NOV-26").ok(), NaiveDate::from_ymd_opt(2026, 11, 1));
        assert_eq!(
            mon_yy("NOV-26 (1)").err().as_deref(),
            Some("unconverted data remains:  (1)")
        );
        assert_eq!(
            dash_reason(Some("DOES_NOT_LOOK_GOOD_ON_ME")),
            "Does not look good on me"
        );
        assert_eq!(dash_reason(Some("nan")), "Not given");
        assert_eq!(commas0(1234567.0), "1,234,567");
        let (s, r, p) = windows(day_of(2026, 11, 1), day_of(2026, 12, 10)).expect("windows");
        assert_eq!(s.1, day_of(2026, 11, 30));
        assert_eq!(r.1, day_of(2026, 12, 9));
        assert_eq!(p.len(), 2);
    }
}
