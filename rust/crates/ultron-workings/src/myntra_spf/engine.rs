//! The MYNTRA SPF MASTER build (Python `myntra_spf/engine.py`, the hand-run tool's `main()` with
//! `--in-transit n`, as the bot's `run_engine` calls it): input/ tidied, the previous master as the base, every
//! report read (returns, delivery, tickets, payments, orders, the ERP's GRN and dispatch, the courier POD sheet,
//! the manual and legacy sheets), rows merged and filled, the returns the portal has not delivered on their own
//! sheet, one row per order line, the workbook written with xlsxwriter's cells and formats (SUMMARY with its
//! COUNTIFS / SUMIFS and their worked-out values, the account sheets and RETURN IN TRANSIT with their formulas),
//! the bot's data file (TICKETS, INPUT LOG, the SJIT / FBM rows) and the reports used deleted.

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use regex::Regex;
use rust_xlsxwriter::{Workbook, Worksheet};

use super::book::{self, Formats, col_name};
use super::{V, blank, cut, dt_min, midnight, norm, norm_text, or_text, truthy};
use crate::shadow_kit::py_round;

pub const MASTER_NAME: &str = "MYNTRA SPF MASTER.xlsx";
pub const DATA_NAME: &str = "MYNTRA SPF BOT DATA.xlsx";
pub const SHEETS: [&str; 3] = ["MAIN", "DBCC", "FMCC"];
pub const PARKED_SHEET: &str = "RETURN IN TRANSIT";
const OLD_PARKED_SHEETS: [&str; 1] = ["YOUNG IN TRANSIT"];
pub const PARKED_ACCOUNT: &str = "ACCOUNT";
const FIRST_DATA_ROW: usize = 3;
pub const DETAIL_SHEET: &str = "TICKETS";
pub const INPUT_LOG_SHEET: &str = "INPUT LOG";
const INPUT_LOG_COLS: [&str; 6] = ["ACCOUNT", "REPORT", "FROM", "TO", "FILE", "PROCESSED ON"];

pub const RAW: [&str; 16] = [
    "seller_id",
    "warehouse_id",
    "model",
    "seller_order_id",
    "order_group_id",
    "order_line_id",
    "return_id",
    "return_created_date",
    "RETURN MONTH",
    "deliver_to_seller_date",
    "type",
    "status",
    "return_status",
    "forward_tracking_number",
    "forward_tracking_number_2",
    "return_tracking_number",
];
const WORK: [&str; 17] = [
    "AGE (DAYS)",
    "CLAIM STATUS",
    "CLAIM TYPE",
    "OMSGURU STATUS",
    "MANUAL RETURN STATUS",
    "FINAL RETURN STATUS",
    "TICKET ID",
    "CLAIM TAT",
    "STATUS",
    "REJECTION REASON",
    "ORDER AMOUNT",
    "ORDER SETTLEMENT",
    "RETURN DEBIT",
    "RETURN CHARGE",
    "SPF PAID",
    "NET",
    "UTR NO",
];
const DISPATCH_COLS: [&str; 3] = ["DISPATCH STATUS", "DISPATCH DATE", "DISPATCH VOUCHER"];
const POD_TYPES: [&str; 2] = ["PICKUP POD", "RETURN POD"];
const RETURN_POD_DATE: &str = "RETURN POD DATE";
pub const FORMULA_COLS: [&str; 6] = [
    "RETURN MONTH",
    "AGE (DAYS)",
    "CLAIM STATUS",
    "CLAIM TYPE",
    "FINAL RETURN STATUS",
    "NET",
];
const MANUAL_COLS: [&str; 2] = ["OMSGURU STATUS", "MANUAL RETURN STATUS"];
const TICKET_COLS: [&str; 4] = ["TICKET ID", "CLAIM TAT", "STATUS", "REJECTION REASON"];
const PAYMENT_COLS: [&str; 5] = [
    "SPF PAID",
    "UTR NO",
    "RETURN CHARGE",
    "ORDER SETTLEMENT",
    "RETURN DEBIT",
];
const ORDER_COLS: [&str; 5] = [
    "ORDER AMOUNT",
    "STORE ORDER ID",
    "DISPATCH STATUS",
    "DISPATCH DATE",
    "DISPATCH VOUCHER",
];
const DATE_COLS: [&str; 3] = ["return_created_date", "DISPATCH DATE", RETURN_POD_DATE];
const DTIME_COLS: [&str; 1] = ["deliver_to_seller_date"];
const NUM_COLS: [&str; 8] = [
    "seller_id",
    "warehouse_id",
    "order_group_id",
    "order_line_id",
    "return_id",
    "forward_tracking_number",
    "forward_tracking_number_2",
    "return_tracking_number",
];
const MONEY_COLS: [&str; 6] = [
    "ORDER AMOUNT",
    "ORDER SETTLEMENT",
    "RETURN DEBIT",
    "RETURN CHARGE",
    "SPF PAID",
    "NET",
];
const JUNK: [&str; 13] = [
    "#N/A", "#N/A!", "N/A", "#VALUE!", "#REF!", "#NAME?", "#DIV/0!", "NA", "NULL", "NONE", "NAN", "-", "",
];
const DUMMY_DATES: [&str; 3] = ["1970-01-01", "1970-01-01 00:00:00", "1970-01-01 00:00:00.000"];
pub const NOT_WORKED_MODELS: [&str; 2] = ["SJIT", "FBM"];
pub const SPF_ACCEPTED: [&str; 3] = ["ACCEPT", "INVOICE_INITIATED", "PAYMENT_COMPLETED"];
const GRN_STATUS: &str = "Return Received ERP";
const MASTER_ID_COLS: [&str; 2] = ["order_line_id", "return_id"];
pub const MASTER_AWB_COLS: [&str; 3] = [
    "forward_tracking_number",
    "forward_tracking_number_2",
    "return_tracking_number",
];
const MANUAL_ID_COLS: [&str; 3] = ["order_line_id", "return_id", "order_id"];
const MANUAL_AWB_COLS: [&str; 2] = ["forward_tracking_number", "return_tracking_number"];
const TRANSIT_ONLY: [&str; 5] = [
    "model",
    "return_status",
    "seller_order_id",
    "order_group_id",
    "forward_tracking_number",
];
pub const PORTAL_TICKET_FILES: [&str; 3] = [
    "SPF Tickets (portal).xlsx",
    "SPF Tickets (new).xlsx",
    "SPF Tickets (raised by bot).xlsx",
];
pub const NOT_PICKED_MARK: &str = "NOT PICKED BY MYNTRA";
pub const NOT_PICKED_STATUS: &str = "Return Received (Not picked by Myntra)";
pub const PICKUP_CHECK: &str = "PICKUP CHECK";
const ORDER_KEEP_DAYS: i64 = 90;

/// The master's columns in order (engine `HEADERS`).
pub static HEADERS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let at = RAW.iter().position(|h| *h == "seller_order_id").unwrap_or(3) + 1;
    let mut h: Vec<&str> = RAW[..at].to_vec();
    h.push("STORE ORDER ID");
    h.extend_from_slice(&RAW[at..]);
    h.extend_from_slice(&DISPATCH_COLS);
    h.extend_from_slice(&WORK);
    h.extend_from_slice(&POD_TYPES);
    h.push(RETURN_POD_DATE);
    h
});

/// Column letter of a header.
fn c(h: &str) -> String {
    col_name(HEADERS.iter().position(|x| *x == h).unwrap_or(0))
}

static PERIOD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})(?:_| to )(\d{4}-\d{2}-\d{2})(?:\s*\(\d+\))?\.\w+$").expect("re"));
static SELLER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_Report_(\d+)_\d{4}-\d{2}-\d{2}_").expect("re"));
static EXTERNAL_FORMULA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^=.*\[\d+\]").expect("re"));
static GRN_ITEM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{7})-(\d{7})-(\d{7})-\d+$").expect("re"));
static INT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?\d+$").expect("re"));
static YMD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2})").expect("re"));

pub type Key = (String, String);
/// A TICKETS row (header -> value).
pub type Detail = BTreeMap<String, V>;

// ------------------------------------------------------------------------------------------------ values

/// engine `clean`: Excel error litter, empty text, the 1970 placeholder and formulas linking another workbook as
/// None; text stripped.
pub fn clean(v: Option<&V>) -> Option<V> {
    match v? {
        V::Float(f) if f.is_nan() => None,
        V::Str(s) => {
            let t = s.trim();
            if JUNK.contains(&t.to_uppercase().as_str()) || DUMMY_DATES.contains(&t) || EXTERNAL_FORMULA.is_match(t) {
                None
            } else {
                Some(V::s(t))
            }
        }
        other => Some(other.clone()),
    }
}

fn pick(row: &HashMap<String, Option<V>>, names: &[&str]) -> Option<V> {
    names.iter().filter_map(|n| row.get(*n)).find_map(|v| clean(v.as_ref()))
}

const DATE_FMTS: [&str; 5] = ["%Y-%m-%d", "%d-%m-%Y", "%m/%d/%Y", "%d/%m/%Y", "%Y/%m/%d"];
const DTIME_FMTS: [&str; 6] = [
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%dT%H:%M:%S%.fZ",
    "%Y-%m-%dT%H:%M:%SZ",
    "%m-%d-%Y %H:%M:%S",
    "%d-%m-%Y %H:%M:%S",
];

fn strptime(s: &str, f: &str) -> Option<NaiveDateTime> {
    if f.contains("%H") {
        // Python's %f takes 1 to 6 digits; chrono's %.f any: cut what Python would refuse
        if f.contains("%.f")
            && let Some((_, frac)) = s.rsplit_once('.')
            && frac.trim_end_matches('Z').len() > 6
        {
            return None;
        }
        NaiveDateTime::parse_from_str(s, f).ok()
    } else {
        NaiveDate::parse_from_str(s, f).ok().map(midnight)
    }
}

/// engine `to_dt`.
pub fn to_dt(v: &V, fmts: &[&str]) -> Option<NaiveDateTime> {
    if let V::Dt(t) = v {
        return Some(*t);
    }
    let s = v.text();
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    for f in fmts {
        if let Some(t) = strptime(s, f) {
            return Some(t);
        }
    }
    let m = YMD_RE.captures(s)?;
    NaiveDate::from_ymd_opt(m[1].parse().ok()?, m[2].parse().ok()?, m[3].parse().ok()?).map(midnight)
}

fn date_dtime() -> Vec<&'static str> {
    DATE_FMTS.iter().chain(DTIME_FMTS.iter()).copied().collect()
}

fn dtime_date() -> Vec<&'static str> {
    DTIME_FMTS.iter().chain(DATE_FMTS.iter()).copied().collect()
}

/// engine `typed`: a report value for one column.
pub fn typed(col: &str, v: Option<&V>) -> Option<V> {
    let v = clean(v)?;
    if DATE_COLS.contains(&col) {
        return to_dt(&v, &date_dtime()).map(|d| V::Dt(midnight(d.date())));
    }
    if DTIME_COLS.contains(&col) {
        return to_dt(&v, &dtime_date()).map(V::Dt);
    }
    if NUM_COLS.contains(&col) {
        let s = v.text();
        if INT_RE.is_match(&s) {
            return Some(match s.parse::<i64>() {
                Ok(n) if n.unsigned_abs() < (1u64 << 53) => V::Int(n),
                _ => V::Str(s),
            });
        }
        return Some(V::Str(s));
    }
    Some(V::Str(v.text()))
}

/// engine `to_money`.
pub fn to_money(v: Option<&V>) -> Option<f64> {
    match clean(v)? {
        V::Int(n) => Some(py_round(n as f64, 2)),
        V::Float(f) => Some(py_round(f, 2)),
        V::Bool(b) => Some(if b { 1.0 } else { 0.0 }),
        V::Str(s) => py_float_parse(&s).map(|f| py_round(f, 2)),
        V::Dt(_) => None,
    }
}

/// Python `float(text)` (spaces around allowed).
pub fn py_float_parse(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t.contains('_') {
        return None;
    }
    t.parse::<f64>().ok()
}

fn is_delivered_status(v: Option<&V>) -> bool {
    norm(v).contains("DELIVERED")
}

/// A record (one master row): its cells, which report it came from, the formula cells typed over by hand, the date
/// of its ticket and the worked-out formula values.
#[derive(Debug, Clone, Default)]
pub struct Rec {
    pub f: HashMap<String, V>,
    pub kind: String,
    pub locked: BTreeSet<String>,
    pub ticket_created: Option<NaiveDateTime>,
    pub calc: Option<HashMap<String, V>>,
}

impl Rec {
    pub fn get(&self, h: &str) -> Option<&V> {
        self.f.get(h)
    }

    /// `rec[h] = v` (None removes: a None cell is never written).
    pub fn set(&mut self, h: &str, v: Option<V>) {
        match v {
            Some(v) => {
                self.f.insert(h.into(), v);
            }
            None => {
                self.f.remove(h);
            }
        }
    }

    pub fn key(&self) -> Key {
        (norm(self.get("order_line_id")), norm(self.get("return_id")))
    }

    /// `_value`: a formula column's worked-out value, else the data.
    pub fn value(&self, h: &str) -> Option<&V> {
        if let Some(calc) = &self.calc
            && let Some(v) = calc.get(h)
        {
            return Some(v);
        }
        self.get(h)
    }

    pub fn day(&self, h: &str) -> Option<NaiveDate> {
        self.get(h).and_then(V::dt).map(|t| t.date())
    }
}

fn too_old(rec: &Rec) -> bool {
    rec.get("return_created_date")
        .and_then(V::dt)
        .is_some_and(|t| t < midnight(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap_or_default()))
}

/// An insertion-ordered map (a Python dict).
#[derive(Debug, Clone, Default)]
pub struct Ordered<K: std::hash::Hash + Eq + Clone, T> {
    keys: Vec<K>,
    map: HashMap<K, T>,
}

impl<K: std::hash::Hash + Eq + Clone, T> Ordered<K, T> {
    pub fn new() -> Self {
        Self {
            keys: Vec::new(),
            map: HashMap::new(),
        }
    }
    pub fn get(&self, k: &K) -> Option<&T> {
        self.map.get(k)
    }
    pub fn get_mut(&mut self, k: &K) -> Option<&mut T> {
        self.map.get_mut(k)
    }
    pub fn contains(&self, k: &K) -> bool {
        self.map.contains_key(k)
    }
    pub fn insert(&mut self, k: K, v: T) {
        if self.map.insert(k.clone(), v).is_none() {
            self.keys.push(k);
        }
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&K, &T)> {
        self.keys.iter().filter_map(|k| self.map.get(k).map(|v| (k, v)))
    }
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.keys.iter().filter_map(|k| self.map.get(k))
    }
    pub fn into_values(mut self) -> Vec<T> {
        self.keys.iter().filter_map(|k| self.map.remove(k)).collect()
    }
}

// ------------------------------------------------------------------------------------------------ report files

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Grn,
    Dispatch,
    Pod,
    Order,
    Payment,
    Legacy,
    Manual,
    Ticket,
    Delivered,
    Transit,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Grn => "GRN",
            Kind::Dispatch => "DISPATCH",
            Kind::Pod => "POD",
            Kind::Order => "ORDER",
            Kind::Payment => "PAYMENT",
            Kind::Legacy => "LEGACY",
            Kind::Manual => "MANUAL",
            Kind::Ticket => "TICKET",
            Kind::Delivered => "DELIVERED",
            Kind::Transit => "TRANSIT",
        }
    }
}

/// engine `detect_kind`.
pub fn detect_kind(headers: &[String]) -> Option<Kind> {
    let h: HashSet<&str> = headers.iter().map(String::as_str).collect();
    let all = |m: &[&str]| m.iter().all(|x| h.contains(x));
    if all(&["Voucher No.", "Order Tracking Id", "Stock Type"]) {
        return Some(Kind::Grn);
    }
    if all(&["Voucher No.", "Order ID", "Created By", "Order Portal Name"]) {
        return Some(Kind::Dispatch);
    }
    if all(&["Tracking ID", "DATE", "TYPE"]) {
        return Some(Kind::Pod);
    }
    if all(&["order line id", "final amount", "total mrp"]) {
        return Some(Kind::Order);
    }
    if all(&["utrNumber", "paymentAmount", "NOD_Comment"]) {
        return Some(Kind::Payment);
    }
    if all(&["order_line_id", "OMSGURU STATUS"]) {
        return Some(Kind::Legacy);
    }
    if all(&["RECD"]) {
        return Some(Kind::Manual);
    }
    if all(&["ticketId", "orderLineId"]) || all(&["ticketId", "issueCategory"]) {
        return Some(Kind::Ticket);
    }
    if all(&["deliver_to_seller_date", "forward_tracking_number_1"]) {
        return Some(Kind::Delivered);
    }
    if all(&["return_status", "forward_tracking_number", "model"]) {
        return Some(Kind::Transit);
    }
    None
}

/// How one file is read: (sheet, header row, headers, kind).
#[derive(Debug, Clone)]
struct Found {
    sheet: Option<String>,
    hrow: usize,
    headers: Vec<String>,
    kind: Option<Kind>,
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

fn base_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The reading side of one build: the input folder and what each file was found to be.
pub struct Inputs {
    pub root: PathBuf,
    found: HashMap<PathBuf, Found>,
}

impl Inputs {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            found: HashMap::new(),
        }
    }

    /// engine `_find_report`.
    fn find(path: &Path) -> Found {
        let ext = ext_of(path);
        if ext == ".csv" {
            let hdr = book::csv(path)
                .ok()
                .and_then(|r| r.into_iter().next())
                .map(|r| {
                    let mut h: Vec<String> = r.iter().map(|x| x.trim().to_string()).collect();
                    while h.last().is_some_and(String::is_empty) {
                        h.pop();
                    }
                    h
                })
                .unwrap_or_default();
            let kind = detect_kind(&hdr);
            return Found {
                sheet: None,
                hrow: 1,
                headers: hdr,
                kind,
            };
        }
        let none = Found {
            sheet: None,
            hrow: 1,
            headers: Vec::new(),
            kind: None,
        };
        if ext != ".xlsx" && ext != ".xlsm" {
            return none;
        }
        let mut fallback: Option<Found> = None;
        for sheet in book::sheet_names(path) {
            let Ok(rows) = book::rows(path, Some(&sheet), false) else {
                continue;
            };
            for n in 0..2 {
                let Some(row) = rows.get(n) else { break };
                let hdr = book::header_of(row);
                if let Some(kind) = detect_kind(&hdr) {
                    return Found {
                        sheet: Some(sheet),
                        hrow: n + 1,
                        headers: hdr,
                        kind: Some(kind),
                    };
                }
                if fallback.is_none() {
                    fallback = Some(Found {
                        sheet: Some(sheet.clone()),
                        hrow: n + 1,
                        headers: hdr,
                        kind: None,
                    });
                }
            }
        }
        fallback.unwrap_or(none)
    }

    fn report(&mut self, path: &Path) -> Found {
        if let Some(f) = self.found.get(path) {
            return f.clone();
        }
        let f = Self::find(path);
        self.found.insert(path.to_path_buf(), f.clone());
        f
    }

    fn kind(&mut self, path: &Path) -> Option<Kind> {
        self.report(path).kind
    }

    /// engine `iter_report`: the recognised report of a file as rows of {header: value} (only `cols` when given).
    fn read(&mut self, path: &Path, cols: Option<&[&str]>) -> Result<Vec<HashMap<String, Option<V>>>> {
        let f = self.report(path);
        if f.headers.is_empty() {
            return Ok(Vec::new());
        }
        let take: Vec<(String, usize)> = f
            .headers
            .iter()
            .enumerate()
            .filter(|(_, h)| !h.is_empty() && cols.is_none_or(|c| c.contains(&h.as_str())))
            .map(|(i, h)| (h.clone(), i))
            .collect();
        let mut out = Vec::new();
        if ext_of(path) == ".csv" {
            for row in book::csv(path)?.into_iter().skip(f.hrow) {
                out.push(
                    take.iter()
                        .map(|(h, i)| {
                            let v = row.get(*i).filter(|s| !s.is_empty()).map(|s| V::s(s.as_str()));
                            (h.clone(), v)
                        })
                        .collect(),
                );
            }
            return Ok(out);
        }
        for row in book::rows(path, f.sheet.as_deref(), false)?.into_iter().skip(f.hrow) {
            let rec: HashMap<String, Option<V>> = take
                .iter()
                .map(|(h, i)| (h.clone(), row.get(*i).cloned().flatten()))
                .collect();
            if rec.values().any(Option::is_some) {
                out.push(rec);
            }
        }
        Ok(out)
    }

    /// engine `walk_reports`: every report file under root, oldest first (an archive folder and Office's lock files
    /// left out).
    pub fn walk(root: &Path) -> Vec<PathBuf> {
        fn go(dir: &Path, out: &mut Vec<(f64, String, PathBuf)>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for e in entries.flatten() {
                let p = e.path();
                let name = base_name(&p);
                if p.is_dir() {
                    if name.to_lowercase() != "archive" {
                        go(&p, out);
                    }
                    continue;
                }
                if name.starts_with("~$") || ![".csv", ".xlsx", ".xlsm"].contains(&ext_of(&p).as_str()) {
                    continue;
                }
                out.push((mtime(&p), p.to_string_lossy().into_owned(), p));
            }
        }
        let mut out = Vec::new();
        if root.is_dir() {
            go(root, &mut out);
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        out.into_iter().map(|(_, _, p)| p).collect()
    }

    fn files_of(&mut self, kind: Kind) -> Vec<PathBuf> {
        Self::walk(&self.root.clone())
            .into_iter()
            .filter(|p| self.kind(p) == Some(kind))
            .collect()
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_string_lossy().into_owned())
    }
}

fn mtime(p: &Path) -> f64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

// ------------------------------------------------------------------------------------------------ the build

/// What a build gets from the bot: the day, OMSGuru's statuses of open returns and the TICKETS rows read now.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    pub today: NaiveDate,
    pub oms: HashMap<Key, String>,
    pub details: Vec<Detail>,
}

/// What a build leaves for the bot's own record and the rehearsal.
#[derive(Debug, Default)]
pub struct Built {
    /// account / in-transit rows (account, sheet, rows) as written, with their worked-out values
    pub data: BTreeMap<String, Vec<Rec>>,
    pub parked: BTreeMap<String, Vec<Rec>>,
    /// the order line ids before the duplicate drop, as the shadow records them
    pub before: serde_json::Value,
    pub summary: serde_json::Value,
    pub log: Vec<String>,
}

struct Payments {
    by_oli: HashMap<String, (Option<f64>, Option<V>)>,
    by_soi: HashMap<String, (Option<f64>, Option<V>)>,
    chg_rid: HashMap<String, f64>,
    chg_oli: HashMap<String, f64>,
    settled: HashMap<String, f64>,
    deb_rid: HashMap<String, f64>,
    deb_oli: HashMap<String, f64>,
}

type PodTypes = Ordered<String, Option<NaiveDateTime>>;

fn pod_merge(types: &mut PodTypes, typ: &str, when: Option<NaiveDateTime>) {
    let k = typ.to_string();
    let prev = types.get(&k).copied();
    match prev {
        None => types.insert(k, when),
        Some(p) => {
            if let Some(w) = when
                && p.is_none_or(|p| w < p)
            {
                types.insert(k, Some(w));
            }
        }
    }
}

/// One work folder's build.
pub struct Engine {
    pub work: PathBuf,
    pub inputs: Inputs,
    pub opts: Opts,
    pub log: Vec<String>,
}

impl Engine {
    pub fn new(work: &Path, opts: Opts) -> Self {
        Self {
            work: work.to_path_buf(),
            inputs: Inputs::new(&work.join("input")),
            opts,
            log: Vec::new(),
        }
    }

    fn say(&mut self, line: String) {
        println!("{line}");
        self.log.push(line);
    }

    fn master(&self) -> PathBuf {
        self.work.join(MASTER_NAME)
    }

    fn data(&self) -> PathBuf {
        self.work.join(DATA_NAME)
    }

    /// `_data_book`: the data file holding the sheet, else the master.
    fn data_book(&self, sheet: &str) -> Option<PathBuf> {
        [self.data(), self.master()]
            .into_iter()
            .find(|p| p.exists() && book::sheet_names(p).iter().any(|s| s == sheet))
    }

    // -------------------------------------------------------------------------------------------- input folder

    fn home(&self, path: &Path, kind: Option<Kind>) -> Option<PathBuf> {
        let kind = kind?;
        if matches!(kind, Kind::Grn | Kind::Dispatch | Kind::Pod) {
            return Some(self.inputs.root.clone());
        }
        let sub = match kind {
            Kind::Transit => "Return In Transit",
            Kind::Delivered => "Return Delivered",
            Kind::Order => "Order Report",
            Kind::Ticket | Kind::Payment => "",
            _ => return None,
        };
        let name = base_name(path);
        let mut account = SELLER_RE.captures(&name).and_then(|m| match &m[1] {
            "19170" => Some("MAIN"),
            "32207" => Some("DBCC"),
            "35426" => Some("FMCC"),
            _ => None,
        });
        if account.is_none()
            && let Ok(rel) = path.strip_prefix(&self.inputs.root)
        {
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            if parts.len() > 1 {
                account = SHEETS.iter().find(|s| **s == parts[0]).copied();
            }
        }
        let home = self.inputs.root.join(account?);
        Some(if sub.is_empty() { home } else { home.join(sub) })
    }

    /// engine `organize_inputs`: every report to its folder, the portal exports named by their period; an exact copy
    /// of a file already there deleted.
    pub fn organize(&mut self) -> Result<()> {
        let (mut moved, mut dupes) = (0, 0);
        for path in Inputs::walk(&self.inputs.root.clone()) {
            let found = self.inputs.report(&path);
            let kind = found.kind;
            let rel = self.inputs.rel(&path);
            let Some(home) = self.home(&path, kind) else {
                if matches!(
                    kind,
                    Some(Kind::Transit | Kind::Delivered | Kind::Order | Kind::Ticket | Kind::Payment)
                ) {
                    self.say(format!("  {:<58} account not known - left where it is", cut(&rel, 58)));
                }
                continue;
            };
            let mut name = base_name(&path);
            if matches!(kind, Some(Kind::Transit | Kind::Delivered | Kind::Order))
                && let Some(m) = PERIOD_RE.captures(&name)
            {
                name = format!("{} to {}{}", &m[1], &m[2], ext_of(&path));
            }
            let (stem, ext) = match name.rfind('.') {
                Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
                _ => (name.clone(), String::new()),
            };
            let mut dest = home.join(&name);
            let mut n = 2;
            let mut dup = false;
            let mut stay = false;
            loop {
                if same_path(&dest, &path) {
                    stay = true;
                    break;
                }
                if !dest.exists() {
                    break;
                }
                if std::fs::read(&dest).ok() == std::fs::read(&path).ok() {
                    dup = true;
                    break;
                }
                dest = home.join(format!("{stem} ({n}){ext}"));
                n += 1;
            }
            if stay {
                continue;
            }
            let rel_dest = self.inputs.rel(&dest);
            if dup {
                dupes += 1;
                self.say(format!(
                    "  {:<58} exact duplicate of {rel_dest} - deleted",
                    cut(&rel, 58)
                ));
                std::fs::remove_file(&path)?;
                continue;
            }
            moved += 1;
            self.say(format!("  {:<58} -> {rel_dest}", cut(&rel, 58)));
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&path, &dest)?;
            self.inputs.found.insert(dest, found);
        }
        if moved > 0 || dupes > 0 {
            self.say(format!(
                "  {moved} file(s) moved / renamed, {dupes} exact duplicate(s) deleted\n"
            ));
        } else {
            self.say("  every file is already in its folder under its period name\n".into());
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- previous master

    /// engine `read_old_master`: the previous master and the data file's SJIT / FBM rows as the base.
    fn read_old_master(&self) -> Result<BTreeMap<String, Ordered<Key, Rec>>> {
        let mut base: BTreeMap<String, Ordered<Key, Rec>> =
            SHEETS.iter().map(|s| (s.to_string(), Ordered::new())).collect();
        for path in [self.master(), self.data()] {
            if path.exists() {
                read_old_rows(&path, &mut base)?;
            }
        }
        Ok(base)
    }

    // -------------------------------------------------------------------------------------------- readers

    fn read_manual(&mut self) -> Result<(HashSet<String>, HashSet<String>)> {
        let (mut ids, mut awbs) = (HashSet::new(), HashSet::new());
        let mut files = 0;
        let mut cols: Vec<&str> = vec!["RECD"];
        cols.extend_from_slice(&MANUAL_ID_COLS);
        cols.extend_from_slice(&MANUAL_AWB_COLS);
        for path in self.inputs.files_of(Kind::Manual) {
            let mut marked = 0;
            for r in self.inputs.read(&path, Some(&cols))? {
                let v = clean(r.get("RECD").and_then(Option::as_ref));
                if v.is_none() || matches!(v, Some(V::Dt(_))) {
                    continue;
                }
                marked += 1;
                for c in MANUAL_ID_COLS {
                    let n = norm(r.get(c).and_then(Option::as_ref));
                    if !n.is_empty() {
                        ids.insert(n);
                    }
                }
                for c in MANUAL_AWB_COLS {
                    let n = norm(r.get(c).and_then(Option::as_ref));
                    if !n.is_empty() {
                        awbs.insert(n);
                    }
                }
            }
            files += 1;
            let rel = self.inputs.rel(&path);
            self.say(format!("  {:<58} MANUAL   {marked:6} RECD rows", cut(&rel, 58)));
        }
        if files > 0 {
            self.say(format!(
                "  match keys from manual sheet: {} id, {} awb\n",
                ids.len(),
                awbs.len()
            ));
        }
        Ok((ids, awbs))
    }

    fn read_payments(&mut self) -> Result<Payments> {
        let mut p = Payments {
            by_oli: HashMap::new(),
            by_soi: HashMap::new(),
            chg_rid: HashMap::new(),
            chg_oli: HashMap::new(),
            settled: HashMap::new(),
            deb_rid: HashMap::new(),
            deb_oli: HashMap::new(),
        };
        let mut rev_lines: HashMap<String, i64> = HashMap::new();
        let mut unmarked_all = 0;
        let cols = [
            "Order_Type",
            "NOD_Comment",
            "order_line_id",
            "seller_order_id",
            "return_id",
            "Settled_Amount",
            "utrNumber",
            "Logistics_Commission",
            "total_convenience_commission",
        ];
        for path in self.inputs.files_of(Kind::Payment) {
            let mut f_pay: HashMap<String, (Option<f64>, Option<V>)> = HashMap::new();
            let mut f_soi = HashMap::new();
            let (mut f_rid, mut f_oli, mut f_rev, mut f_set, mut f_drid, mut f_doli) = (
                HashMap::<String, f64>::new(),
                HashMap::<String, f64>::new(),
                HashMap::<String, i64>::new(),
                HashMap::<String, f64>::new(),
                HashMap::<String, f64>::new(),
                HashMap::<String, f64>::new(),
            );
            let (mut nod, mut hits, mut charged, mut unmarked) = (0, 0, 0, 0);
            for r in self.inputs.read(&path, Some(&cols))? {
                let g = |k: &str| r.get(k).and_then(Option::as_ref);
                let kind = norm(g("Order_Type"));
                let oli = norm(g("order_line_id"));
                if kind == "FORWARD" {
                    if let Some(amt) = to_money(g("Settled_Amount"))
                        && !oli.is_empty()
                    {
                        let e = f_set.entry(oli).or_insert(0.0);
                        *e = py_round(*e + amt, 2);
                    }
                    continue;
                }
                if kind == "REVERSE" {
                    let rid = norm(g("return_id"));
                    *f_rev.entry(oli.clone()).or_insert(0) += 1;
                    if let Some(deb) = to_money(g("Settled_Amount")) {
                        if !rid.is_empty() {
                            let e = f_drid.entry(rid.clone()).or_insert(0.0);
                            *e = py_round(*e + deb, 2);
                        }
                        if !oli.is_empty() {
                            let e = f_doli.entry(oli.clone()).or_insert(0.0);
                            *e = py_round(*e + deb, 2);
                        }
                    }
                    let fee = [
                        to_money(g("Logistics_Commission")),
                        to_money(g("total_convenience_commission")),
                    ]
                    .into_iter()
                    .flatten()
                    .find(|f| *f != 0.0)
                    .unwrap_or(0.0);
                    if fee != 0.0 {
                        charged += 1;
                        if !rid.is_empty() {
                            let e = f_rid.entry(rid).or_insert(0.0);
                            *e = py_round(*e + fee, 2);
                        }
                        if !oli.is_empty() {
                            let e = f_oli.entry(oli).or_insert(0.0);
                            *e = py_round(*e + fee, 2);
                        }
                    }
                    continue;
                }
                if kind != "NOD" {
                    continue;
                }
                nod += 1;
                if oli.is_empty() {
                    continue;
                }
                if !norm(g("NOD_Comment")).contains("SPF") {
                    unmarked += 1;
                    continue;
                }
                let mut amt = to_money(g("Settled_Amount"));
                let mut utr = clean(g("utrNumber"));
                if let Some(prev) = f_pay.get(&oli)
                    && prev_truthy(prev)
                {
                    amt = Some(py_round(prev.0.unwrap_or(0.0) + amt.unwrap_or(0.0), 2));
                    let mut seen: Vec<String> = Vec::new();
                    for u in [prev.1.clone(), utr.clone()].into_iter().flatten() {
                        if truthy(Some(&u)) && !seen.contains(&u.text()) {
                            seen.push(u.text());
                        }
                    }
                    utr = (!seen.is_empty()).then(|| V::s(seen.join(" / ")));
                }
                f_pay.insert(oli.clone(), (amt, utr));
                let soi = norm(g("seller_order_id"));
                if !soi.is_empty() {
                    f_soi.insert(soi, f_pay[&oli].clone());
                }
                hits += 1;
            }
            unmarked_all += unmarked;
            let n_set = f_set.len();
            p.by_oli.extend(f_pay);
            p.by_soi.extend(f_soi);
            p.chg_rid.extend(f_rid);
            p.chg_oli.extend(f_oli);
            rev_lines.extend(f_rev);
            p.settled.extend(f_set);
            p.deb_rid.extend(f_drid);
            p.deb_oli.extend(f_doli);
            let rel = self.inputs.rel(&path);
            self.say(format!(
                "  {:<58} PAYMENT  {hits:6} SPF payouts (of {nod} NOD lines), {charged} charged returns, {n_set} settled orders",
                cut(&rel, 58)
            ));
        }
        if unmarked_all > 0 {
            self.say(format!(
                "  {unmarked_all} NOD lines had an order line but no SPF marker - not counted as a claim payout"
            ));
        }
        p.chg_oli.retain(|k, _| rev_lines.get(k) == Some(&1));
        p.deb_oli.retain(|k, _| rev_lines.get(k) == Some(&1));
        Ok(p)
    }

    fn read_orders(&mut self) -> Result<(HashMap<String, f64>, HashMap<String, String>)> {
        let (mut amounts, mut store_ids) = (HashMap::new(), HashMap::new());
        let mut files = 0;
        for path in self.inputs.files_of(Kind::Order) {
            let mut n = 0;
            for r in self
                .inputs
                .read(&path, Some(&["order line id", "final amount", "store order id"]))?
            {
                let g = |k: &str| r.get(k).and_then(Option::as_ref);
                let k = norm(g("order line id"));
                if k.is_empty() {
                    continue;
                }
                let v = match clean(g("final amount")) {
                    Some(V::Int(i)) => Some(py_round(i as f64, 2)),
                    Some(V::Float(f)) => Some(py_round(f, 2)),
                    Some(V::Bool(b)) => Some(if b { 1.0 } else { 0.0 }),
                    Some(V::Str(s)) => py_float_parse(&s).map(|f| py_round(f, 2)),
                    _ => None,
                };
                if let Some(v) = v {
                    amounts.insert(k.clone(), v);
                    n += 1;
                }
                if let Some(sid) = clean(g("store order id")) {
                    store_ids.insert(k, sid.text().trim_start_matches('\'').trim().to_string());
                }
            }
            files += 1;
            let rel = self.inputs.rel(&path);
            self.say(format!("  {:<58} ORDER    {n:6} order lines", cut(&rel, 58)));
        }
        if files > 0 {
            self.say(format!(
                "  {files} order report files, {} order lines with a value",
                amounts.len()
            ));
        }
        Ok((amounts, store_ids))
    }

    fn read_grn(&mut self) -> Result<(HashSet<String>, HashSet<String>)> {
        let (mut seen, mut stores) = (HashSet::new(), HashSet::new());
        for path in self.inputs.files_of(Kind::Grn) {
            let (mut n, mut f_sid) = (0, HashSet::new());
            for r in self.inputs.read(&path, Some(&["Order Tracking Id", "Order Item Id"]))? {
                let v = norm(clean(r.get("Order Tracking Id").and_then(Option::as_ref)).as_ref());
                if !v.is_empty() && v != "-" {
                    seen.insert(v);
                    n += 1;
                }
                let item = clean(r.get("Order Item Id").and_then(Option::as_ref))
                    .map(|v| v.text())
                    .unwrap_or_default();
                if let Some(m) = GRN_ITEM_RE.captures(item.trim()) {
                    f_sid.insert(format!("{}{}{}", &m[1], &m[2], &m[3]));
                }
            }
            let rel = self.inputs.rel(&path);
            self.say(format!(
                "  {:<58} GRN      {n:6} tracking ids, {} store order ids",
                cut(&rel, 58),
                f_sid.len()
            ));
            stores.extend(f_sid);
        }
        Ok((seen, stores))
    }

    fn read_dispatch(&mut self) -> Result<HashMap<String, (Option<NaiveDateTime>, Option<V>)>> {
        let mut seen: HashMap<String, (Option<NaiveDateTime>, Option<V>)> = HashMap::new();
        for path in self.inputs.files_of(Kind::Dispatch) {
            let mut f_seen: HashMap<String, (Option<NaiveDateTime>, Option<V>)> = HashMap::new();
            let mut n = 0;
            for r in self
                .inputs
                .read(&path, Some(&["Order ID", "Voucher Date", "Voucher No."]))?
            {
                let oid = norm(clean(r.get("Order ID").and_then(Option::as_ref)).as_ref());
                if oid.is_empty() || oid == "-" {
                    continue;
                }
                let when = clean(r.get("Voucher Date").and_then(Option::as_ref)).and_then(|v| v.dt());
                let newer = f_seen
                    .get(&oid)
                    .is_none_or(|prev| when.unwrap_or_else(dt_min) >= prev.0.unwrap_or_else(dt_min));
                if newer {
                    f_seen.insert(oid, (when, clean(r.get("Voucher No.").and_then(Option::as_ref))));
                }
                n += 1;
            }
            for (oid, val) in f_seen {
                let newer = seen
                    .get(&oid)
                    .is_none_or(|prev| val.0.unwrap_or_else(dt_min) >= prev.0.unwrap_or_else(dt_min));
                if newer {
                    seen.insert(oid, val);
                }
            }
            let rel = self.inputs.rel(&path);
            self.say(format!("  {:<58} DISPATCH {n:6} dispatched ids", cut(&rel, 58)));
        }
        Ok(seen)
    }

    fn read_pod(&mut self) -> Result<(HashMap<String, PodTypes>, bool)> {
        let mut seen: HashMap<String, PodTypes> = HashMap::new();
        let mut files = 0;
        for path in self.inputs.files_of(Kind::Pod) {
            let mut f_seen: Ordered<String, PodTypes> = Ordered::new();
            let mut n = 0;
            for sheet in book::sheet_names(&path) {
                let rows = book::rows(&path, Some(&sheet), false)?;
                let Some(first) = rows.first() else { continue };
                let hdr = book::header_of(first);
                let pos = |h: &str| hdr.iter().position(|x| x == h);
                let (Some(i_id), Some(i_type)) = (pos("Tracking ID"), pos("TYPE")) else {
                    continue;
                };
                if pos("DATE").is_none() {
                    continue;
                }
                let i_date = pos("DATE");
                for row in &rows[1..] {
                    let tid = norm(clean(row.get(i_id).and_then(Option::as_ref)).as_ref());
                    if tid.is_empty() || tid == "-" {
                        continue;
                    }
                    let typ = clean(row.get(i_type).and_then(Option::as_ref));
                    let when = i_date
                        .and_then(|i| clean(row.get(i).and_then(Option::as_ref)))
                        .and_then(|v| v.dt());
                    let label = match &typ {
                        Some(t) if truthy(Some(t)) => t.text(),
                        _ => sheet.clone(),
                    };
                    if !f_seen.contains(&tid) {
                        f_seen.insert(tid.clone(), Ordered::new());
                    }
                    if let Some(types) = f_seen.get_mut(&tid) {
                        pod_merge(types, label.trim().to_uppercase().as_str(), when);
                    }
                    n += 1;
                }
            }
            for (tid, types) in f_seen.iter() {
                let mine = seen.entry(tid.clone()).or_default();
                for (typ, when) in types.iter() {
                    pod_merge(mine, typ, *when);
                }
            }
            files += 1;
            let rel = self.inputs.rel(&path);
            self.say(format!("  {:<58} POD      {n:6} tracking ids", cut(&rel, 58)));
        }
        Ok((seen, files > 0))
    }

    fn read_legacy(&mut self) -> Result<HashMap<Key, HashMap<String, V>>> {
        let mut notes: HashMap<Key, HashMap<String, V>> = HashMap::new();
        for path in self.inputs.files_of(Kind::Legacy) {
            let mut found: HashMap<Key, HashMap<String, V>> = HashMap::new();
            for sheet in book::sheet_names(&path) {
                let rows = book::rows(&path, Some(&sheet), false)?;
                let mut hdr = None;
                let mut start = 0;
                for (i, probe) in rows.iter().take(2).enumerate() {
                    let cand = book::header_of(probe);
                    if cand.iter().any(|h| h == "order_line_id") {
                        hdr = Some(cand);
                        start = i + 1;
                        break;
                    }
                }
                let Some(hdr) = hdr else { continue };
                for row in &rows[start..] {
                    let r: HashMap<&str, Option<&V>> = hdr
                        .iter()
                        .enumerate()
                        .map(|(i, h)| (h.as_str(), row.get(i).and_then(Option::as_ref)))
                        .collect();
                    let g = |k: &str| r.get(k).copied().flatten();
                    let k = (norm(g("order_line_id")), norm(g("return_id")));
                    if k.0.is_empty() {
                        continue;
                    }
                    let keep: HashMap<String, V> = MANUAL_COLS
                        .iter()
                        .filter_map(|c| clean(g(c)).map(|v| (c.to_string(), v)))
                        .collect();
                    if !keep.is_empty() {
                        found.entry(k).or_default().extend(keep);
                    }
                }
            }
            let n = found.len();
            for (k, v) in found {
                notes.entry(k).or_default().extend(v);
            }
            let rel = self.inputs.rel(&path);
            self.say(format!("  {:<58} LEGACY   {n:6} filled rows", cut(&rel, 58)));
        }
        Ok(notes)
    }

    // -------------------------------------------------------------------------------------------- one account

    #[allow(clippy::type_complexity)]
    fn collect(
        &mut self,
        account: &str,
    ) -> Result<(
        Ordered<Key, Rec>,
        HashMap<String, Ticket>,
        HashMap<Key, HashMap<String, V>>,
        BTreeMap<String, Vec<String>>,
        HashMap<&'static str, i64>,
    )> {
        let mut merged: Ordered<Key, Rec> = Ordered::new();
        let mut tickets: HashMap<String, Ticket> = HashMap::new();
        let mut only_transit: HashMap<Key, HashMap<String, V>> = HashMap::new();
        let mut wh_model: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut portal_oids: HashSet<String> = HashSet::new();
        let mut st: HashMap<&'static str, i64> = HashMap::new();
        for path in Inputs::walk(&self.inputs.root.join(account)) {
            let rel = self.inputs.rel(&path);
            let kind = self.inputs.kind(&path);
            match kind {
                Some(
                    Kind::Manual | Kind::Legacy | Kind::Payment | Kind::Order | Kind::Grn | Kind::Dispatch | Kind::Pod,
                ) => continue,
                None => {
                    self.say(format!("  {:<58} SKIP (report type not recognised)", cut(&rel, 58)));
                    continue;
                }
                Some(Kind::Ticket) => {
                    let (found, n) = self.parse_ticket(&path)?;
                    merge_tickets(
                        &mut tickets,
                        &mut portal_oids,
                        found,
                        PORTAL_TICKET_FILES.contains(&base_name(&path).as_str()),
                    );
                    *st.entry("TICKET").or_insert(0) += n;
                    self.say(format!("  {:<58} TICKET   {n:6}", cut(&rel, 58)));
                    continue;
                }
                Some(k) => {
                    let parsed = self.parse_returns(&path, k)?;
                    for (key, v) in parsed.only_transit {
                        only_transit.entry(key).or_default().extend(v);
                    }
                    for (wh, models) in parsed.wh_model {
                        let e = wh_model.entry(wh).or_default();
                        for m in models {
                            if !e.contains(&m) {
                                e.push(m);
                            }
                        }
                    }
                    *st.entry("too_old").or_insert(0) += parsed.too_old;
                    *st.entry("dropped_delivered").or_insert(0) += parsed.dropped;
                    let mut kept = 0;
                    for rec in parsed.recs {
                        let key = rec.key();
                        if let Some(old) = merged.get_mut(&key) {
                            *st.entry("dupes").or_insert(0) += 1;
                            merge_into(old, &rec);
                        } else {
                            merged.insert(key, rec);
                        }
                        kept += 1;
                    }
                    *st.entry(k.name()).or_insert(0) += kept;
                    self.say(format!("  {:<58} {:<8} {kept:6}", cut(&rel, 58), k.name()));
                }
            }
        }
        Ok((merged, tickets, only_transit, wh_model, st))
    }

    fn parse_ticket(&mut self, path: &Path) -> Result<(Vec<(String, Ticket)>, i64)> {
        let names: &[(&str, &[&str])] = &[
            ("orderLineId", &["orderLineId", "order_line_id"]),
            ("ticketId", &["ticketId", "ticket_id"]),
            ("status", &["status", "statusLabel"]),
            (
                "reason",
                &["rejectionReason", "rejectReason", "rejectReasonDescription"],
            ),
            ("reject_reason", &["validationReason"]),
            ("createdOn", &["createdOn", "created_on"]),
        ];
        let cols: Vec<&str> = names.iter().flat_map(|(_, n)| n.iter().copied()).collect();
        let src = |k: &str| names.iter().find(|(n, _)| *n == k).map_or(&[][..], |(_, v)| *v);
        let mut tickets: Ordered<String, Ticket> = Ordered::new();
        let mut n = 0;
        for r in self.inputs.read(path, Some(&cols))? {
            let oid = norm(pick(&r, src("orderLineId")).as_ref());
            if oid.is_empty() {
                continue;
            }
            let created = pick(&r, src("createdOn"))
                .map_or_else(|| to_dt(&V::s(""), &dtime_date()), |v| to_dt(&v, &dtime_date()));
            let status = pick(&r, src("status"));
            let mut reason = pick(&r, src("reason"));
            if reason.is_none() && norm(status.as_ref()).contains("REJECT") {
                reason = pick(&r, src("reject_reason"));
            }
            let newer = tickets
                .get(&oid)
                .is_none_or(|prev| created.unwrap_or_else(dt_min) >= prev.created);
            if newer {
                tickets.insert(
                    oid,
                    Ticket {
                        created: created.unwrap_or_else(dt_min),
                        id: pick(&r, src("ticketId")),
                        status,
                        reason,
                    },
                );
            }
            n += 1;
        }
        Ok((tickets.iter().map(|(k, v)| (k.clone(), v.clone())).collect(), n))
    }

    fn parse_returns(&mut self, path: &Path, kind: Kind) -> Result<Parsed> {
        let mut out = Parsed::default();
        for r in self.inputs.read(path, None)? {
            let g = |k: &str| r.get(k).and_then(Option::as_ref);
            if kind == Kind::Transit {
                let mdl = clean(g("model"));
                let wh = norm(g("warehouse_id"));
                if let Some(m) = mdl
                    && truthy(Some(&m))
                    && !wh.is_empty()
                {
                    let e = out.wh_model.entry(wh).or_default();
                    if !e.contains(&m.text()) {
                        e.push(m.text());
                    }
                }
                if is_delivered_status(g("status")) {
                    out.dropped += 1;
                    let mut look: HashMap<String, V> = HashMap::new();
                    for col in TRANSIT_ONLY {
                        for s in src_of(col) {
                            if r.contains_key(*s)
                                && let Some(v) = typed(col, g(s))
                            {
                                look.insert(col.into(), v);
                                break;
                            }
                        }
                    }
                    let k = (norm(g("order_line_id")), norm(g("return_id")));
                    if !k.0.is_empty() && !look.is_empty() {
                        out.only_transit.entry(k).or_default().extend(look);
                    }
                    continue;
                }
            }
            let mut rec = Rec {
                kind: kind.name().into(),
                ..Rec::default()
            };
            for col in RAW {
                for s in src_of(col) {
                    if r.contains_key(*s)
                        && let Some(v) = typed(col, g(s))
                    {
                        rec.set(col, Some(v));
                        break;
                    }
                }
            }
            if norm(rec.get("order_line_id")).is_empty() {
                continue;
            }
            if too_old(&rec) {
                out.too_old += 1;
                continue;
            }
            out.recs.push(rec);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------------------------- main

    /// engine `main()` with `--in-transit n`: the whole build, the master and data file written, the used reports
    /// deleted.
    pub fn build(&mut self) -> Result<Built> {
        let today = self.opts.today;
        self.say(format!("MYNTRA SPF MASTER  -  {today}"));
        self.say("INPUT FILES".into());
        self.organize()?;
        let mut base = self.read_old_master()?;
        let carried: usize = base.values().map(Ordered::len).sum();
        if carried > 0 {
            self.say(format!(
                "previous master found - {carried} rows carried as the base (new data updates them in place, no duplicates)\n"
            ));
        }
        self.say("MANUAL RETURN".into());
        let (man_ids, man_awbs) = self.read_manual()?;
        let pay = self.read_payments()?;
        let (order_amt, store_ids) = self.read_orders()?;
        let (grn_awbs, grn_orders) = self.read_grn()?;
        let dispatched = self.read_dispatch()?;
        let (pod, have_pod) = self.read_pod()?;
        let legacy = self.read_legacy()?;
        let mut data: BTreeMap<String, Vec<Rec>> = BTreeMap::new();
        for name in SHEETS {
            self.say(name.to_string());
            let (merged, tickets, only_transit, mut wh_model, _st) = self.collect(name)?;
            let mut out = base.remove(name).unwrap_or_default();
            for (k, rec) in merged.into_values().into_iter().map(|r| (r.key(), r)) {
                if let Some(old) = out.get_mut(&k) {
                    merge_into(old, &rec);
                } else {
                    out.insert(k, rec);
                }
            }
            for rec in out.values() {
                let wh = norm(rec.get("warehouse_id"));
                if let Some(m) = rec.get("model")
                    && truthy(Some(m))
                    && !wh.is_empty()
                {
                    let e = wh_model.entry(wh).or_default();
                    if !e.contains(&m.text()) {
                        e.push(m.text());
                    }
                }
            }
            let own_wh: HashSet<&String> = wh_model
                .iter()
                .filter(|(_, m)| m.iter().any(|x| x == "PPMP"))
                .map(|(w, _)| w)
                .collect();
            let mut per_oli: HashMap<String, i64> = HashMap::new();
            for rec in out.values() {
                *per_oli.entry(norm(rec.get("order_line_id"))).or_insert(0) += 1;
            }
            let paid_directly: HashSet<String> = out
                .values()
                .filter(|r| pay.by_oli.contains_key(&norm(r.get("order_line_id"))))
                .map(|r| norm(r.get("seller_order_id")))
                .collect();
            let own_wh: HashSet<String> = own_wh.into_iter().cloned().collect();
            let mut rows: Vec<Rec> = Vec::new();
            for (k, rec) in out.iter() {
                let mut rec = rec.clone();
                if let Some(look) = only_transit.get(k) {
                    for (col, v) in look {
                        if rec.get(col).is_none() {
                            rec.set(col, Some(v.clone()));
                        }
                    }
                }
                if rec.get("model").is_none() {
                    let wh = norm(rec.get("warehouse_id"));
                    match wh_model.get(&wh) {
                        Some(seen) if seen.len() == 1 => rec.set("model", Some(V::s(seen[0].clone()))),
                        _ => {
                            if rec.get("warehouse_id").is_some() && !own_wh.contains(&wh) {
                                rec.set("model", Some(V::s("FBM")));
                            }
                        }
                    }
                }
                if let Some(old) = legacy.get(k) {
                    for (col, v) in old {
                        if rec.get(col).is_none() {
                            rec.set(col, Some(v.clone()));
                        }
                    }
                }
                if rec.get("MANUAL RETURN STATUS").is_none() && manual_received(&rec, &man_ids, &man_awbs) {
                    rec.set("MANUAL RETURN STATUS", Some(V::s("Return Received")));
                }
                if let Some(t) = tickets.get(&norm(rec.get("order_line_id")))
                    && let Some(id) = &t.id
                {
                    let same = super::text(rec.get("TICKET ID")) == id.text();
                    rec.set("TICKET ID", Some(id.clone()));
                    rec.set("STATUS", t.status.clone());
                    if t.reason.is_some() || !same {
                        rec.set("REJECTION REASON", t.reason.clone());
                    }
                    rec.ticket_created = Some(t.created);
                    let tat = claim_tat(&rec);
                    if !tat.is_empty() {
                        rec.set("CLAIM TAT", Some(V::s(format!("{tat} TAT"))));
                    }
                }
                let tid_blank = match rec.get("TICKET ID") {
                    None => true,
                    Some(V::Str(s)) => s.is_empty(),
                    _ => false,
                };
                if tid_blank && rec.get("STATUS").is_some() {
                    rec.set("STATUS", None);
                }
                let oli = norm(rec.get("order_line_id"));
                let soi = norm(rec.get("seller_order_id"));
                let paid = pay.by_oli.get(&oli).or_else(|| {
                    if paid_directly.contains(&soi) {
                        None
                    } else {
                        pay.by_soi.get(&soi)
                    }
                });
                if let Some((amt, utr)) = paid {
                    rec.set("SPF PAID", amt.map(V::Float));
                    rec.set("UTR NO", utr.clone());
                }
                let rid = norm(rec.get("return_id"));
                let one = per_oli.get(&oli) == Some(&1);
                let mut fee = if rid.is_empty() {
                    None
                } else {
                    pay.chg_rid.get(&rid).copied()
                };
                if fee.is_none() && one {
                    fee = pay.chg_oli.get(&oli).copied();
                }
                if let Some(f) = fee {
                    rec.set("RETURN CHARGE", Some(V::Float(f)));
                }
                let mut deb = if rid.is_empty() {
                    None
                } else {
                    pay.deb_rid.get(&rid).copied()
                };
                if deb.is_none() && one {
                    deb = pay.deb_oli.get(&oli).copied();
                }
                if let Some(d) = deb {
                    rec.set("RETURN DEBIT", Some(V::Float(d)));
                }
                if let Some(a) = order_amt.get(&oli) {
                    rec.set("ORDER AMOUNT", Some(V::Float(*a)));
                }
                if let Some(s) = store_ids.get(&oli) {
                    rec.set("STORE ORDER ID", Some(V::s(s.clone())));
                }
                let mut cols: Vec<&str> = MASTER_AWB_COLS.to_vec();
                cols.extend(["STORE ORDER ID", "order_line_id"]);
                for col in cols {
                    if !truthy(rec.get(col)) {
                        continue;
                    }
                    if let Some((when, voucher)) = dispatched.get(&norm(rec.get(col))) {
                        rec.set("DISPATCH STATUS", Some(V::s("Dispatched")));
                        rec.set("DISPATCH DATE", when.map(V::Dt));
                        rec.set("DISPATCH VOUCHER", voucher.clone());
                        break;
                    }
                }
                let grn_hit = MASTER_AWB_COLS.iter().any(|col| {
                    let n = norm(rec.get(col));
                    !n.is_empty() && grn_awbs.contains(&n)
                }) || (truthy(rec.get("STORE ORDER ID"))
                    && grn_orders.contains(&super::text(rec.get("STORE ORDER ID"))));
                if grn_hit {
                    rec.set("OMSGURU STATUS", Some(V::s(GRN_STATUS)));
                }
                if have_pod {
                    let mut types: PodTypes = Ordered::new();
                    for col in MASTER_AWB_COLS {
                        if !truthy(rec.get(col)) {
                            continue;
                        }
                        let n = norm(rec.get(col));
                        if n.is_empty() {
                            continue;
                        }
                        if let Some(p) = pod.get(&n) {
                            for (typ, when) in p.iter() {
                                pod_merge(&mut types, typ, *when);
                            }
                        }
                    }
                    for col in POD_TYPES {
                        let yes = types.contains(&col.to_string());
                        rec.set(col, Some(V::s(if yes { "YES" } else { "NO" })));
                    }
                    rec.set(
                        RETURN_POD_DATE,
                        types.get(&"RETURN POD".to_string()).copied().flatten().map(V::Dt),
                    );
                }
                if let Some(o) = self.opts.oms.get(&rec.key())
                    && !o.is_empty()
                    && !or_text(rec.get("OMSGURU STATUS")).to_uppercase().contains("RECEIVED")
                {
                    rec.set("OMSGURU STATUS", Some(V::s(o.clone())));
                }
                if let Some(s) = pay.settled.get(&oli) {
                    rec.set("ORDER SETTLEMENT", Some(V::Float(*s)));
                }
                rows.push(rec);
            }
            rows.sort_by_key(|r| r.get("return_created_date").and_then(V::dt).unwrap_or_else(dt_min));
            self.say(format!("  FINAL unique rows        : {:6}\n", rows.len()));
            data.insert(name.into(), rows);
        }
        // the returns the portal has not delivered: on the RETURN IN TRANSIT sheet (the bot's --in-transit n)
        let mut parked: BTreeMap<String, Vec<Rec>> = BTreeMap::new();
        let total: usize = data
            .values()
            .map(|r| r.iter().filter(|x| is_in_transit(x)).count())
            .sum();
        if total > 0 {
            for name in SHEETS {
                let rows = data.remove(name).unwrap_or_default();
                let (young, keep): (Vec<Rec>, Vec<Rec>) = rows.into_iter().partition(is_in_transit);
                data.insert(name.into(), keep);
                parked.insert(name.into(), young);
            }
        }
        let built = self.write_master(data, parked)?;
        self.cleanup(&built.data)?;
        Ok(built)
    }

    // -------------------------------------------------------------------------------------------- writing

    fn input_log(&mut self) -> Result<Vec<LogEntry>> {
        let mut seen: Ordered<(String, String, String), LogEntry> = Ordered::new();
        if let Some(path) = self.data_book(INPUT_LOG_SHEET) {
            for row in book::rows(&path, Some(INPUT_LOG_SHEET), false)?.into_iter().skip(1) {
                let mut row = row;
                row.resize(6, None);
                let (Some(V::Dt(a)), Some(V::Dt(b))) = (row[2].clone(), row[3].clone()) else {
                    continue;
                };
                if !truthy(row[0].as_ref()) {
                    continue;
                }
                let e = LogEntry {
                    account: row[0].clone(),
                    report: row[1].clone(),
                    from: a,
                    to: b,
                    file: row[4].clone(),
                    processed: row[5].clone(),
                };
                seen.insert(
                    (
                        e.account_text(),
                        super::text(e.report.as_ref()),
                        super::text(e.file.as_ref()),
                    ),
                    e,
                );
            }
        }
        let today = midnight(self.opts.today);
        for name in SHEETS {
            for path in Inputs::walk(&self.inputs.root.join(name)) {
                let label = match self.inputs.kind(&path) {
                    Some(Kind::Transit) => "RETURN IN TRANSIT",
                    Some(Kind::Delivered) => "RETURN DELIVERED",
                    Some(Kind::Order) => "ORDER REPORT",
                    _ => continue,
                };
                let fname = base_name(&path);
                let Some(m) = PERIOD_RE.captures(&fname) else { continue };
                let (Ok(a), Ok(b)) = (
                    NaiveDate::parse_from_str(&m[1], "%Y-%m-%d"),
                    NaiveDate::parse_from_str(&m[2], "%Y-%m-%d"),
                ) else {
                    continue;
                };
                let k = (name.to_string(), label.to_string(), fname.clone());
                if !seen.contains(&k) {
                    seen.insert(
                        k,
                        LogEntry {
                            account: Some(V::s(name)),
                            report: Some(V::s(label)),
                            from: midnight(a),
                            to: midnight(b),
                            file: Some(V::s(fname)),
                            processed: Some(V::Dt(today)),
                        },
                    );
                }
            }
        }
        let mut out = seen.into_values();
        out.sort_by(|x, y| {
            let o = |e: &LogEntry| SHEETS.iter().position(|s| *s == e.account_text()).unwrap_or(9);
            o(x).cmp(&o(y))
                .then_with(|| super::text(x.report.as_ref()).cmp(&super::text(y.report.as_ref())))
                .then_with(|| x.from.cmp(&y.from))
                .then_with(|| x.to.cmp(&y.to))
        });
        Ok(out)
    }

    fn read_old_tickets(&self) -> Result<Vec<Detail>> {
        let Some(path) = self.data_book(DETAIL_SHEET) else {
            return Ok(Vec::new());
        };
        let rows = book::rows(&path, Some(DETAIL_SHEET), false)?;
        let Some(head) = rows.first() else {
            return Ok(Vec::new());
        };
        let head: Vec<String> = head.iter().map(|h| or_text(h.as_ref()).trim().to_string()).collect();
        let filled = |v: &Option<V>| v.is_some() && !matches!(v, Some(V::Str(s)) if s.is_empty());
        Ok(rows[1..]
            .iter()
            .filter(|r| r.iter().any(filled))
            .map(|r| {
                head.iter()
                    .zip(r.iter())
                    .filter(|(h, v)| !h.is_empty() && filled(v))
                    .filter_map(|(h, v)| v.clone().map(|v| (h.clone(), v)))
                    .collect()
            })
            .collect())
    }

    fn write_master(
        &mut self,
        mut data: BTreeMap<String, Vec<Rec>>,
        mut parked: BTreeMap<String, Vec<Rec>>,
    ) -> Result<Built> {
        let before = serde_json::Value::Array(
            [("account", &data), ("in transit", &parked)]
                .iter()
                .flat_map(|(sheet, of)| {
                    SHEETS.iter().map(move |name| {
                        serde_json::json!([
                            name,
                            sheet,
                            of.get(*name)
                                .map(|rows| rows
                                    .iter()
                                    .map(|r| r.get("order_line_id").map_or(serde_json::Value::Null, V::typed))
                                    .collect::<Vec<_>>())
                                .unwrap_or_default()
                        ])
                    })
                })
                .collect(),
        );
        drop_duplicates(&mut data, &mut parked);
        let log = self.input_log()?;
        let old_tickets = self.read_old_tickets()?;
        let details = dedupe_details(&self.opts.details);
        ticket_compensation(&mut data, &mut parked, &old_tickets, &details);
        ticket_not_picked(&mut data, &mut parked, &old_tickets, &details);
        let today = self.opts.today;
        for rows in data.values_mut().chain(parked.values_mut()) {
            for rec in rows.iter_mut() {
                rec.calc = Some(row_values(rec, today));
            }
        }
        let f = Formats::new();
        let mut wb = Workbook::new();
        let (summary, r) = {
            let ws = wb.add_worksheet().set_name("SUMMARY")?.set_formula_result_default("");
            write_summary(ws, &f, &data, &parked)?
        };
        {
            let ws = wb.worksheet_from_name("SUMMARY")?;
            let full: BTreeMap<String, Vec<&Rec>> = SHEETS
                .iter()
                .map(|n| {
                    let mut v: Vec<&Rec> = data.get(*n).map(|r| r.iter().collect()).unwrap_or_default();
                    v.extend(parked.get(*n).map(|r| r.iter().collect::<Vec<_>>()).unwrap_or_default());
                    (n.to_string(), v)
                })
                .collect();
            write_coverage(ws, &f, r + 3, &log, &full, &self.inputs)?;
        }
        let split = |of: &BTreeMap<String, Vec<Rec>>, worked: bool| -> BTreeMap<String, Vec<Rec>> {
            SHEETS
                .iter()
                .map(|n| {
                    (
                        n.to_string(),
                        of.get(*n)
                            .map(|r| r.iter().filter(|x| not_worked(x) != worked).cloned().collect())
                            .unwrap_or_default(),
                    )
                })
                .collect()
        };
        write_row_sheets(&mut wb, &f, &split(&data, true), &split(&parked, true))?;
        wb.save(self.master()).context("master not written")?;
        let mut dwb = Workbook::new();
        write_ticket_details(&mut dwb, &f, &old_tickets, &details)?;
        write_input_log(&mut dwb, &f, &log)?;
        write_row_sheets(&mut dwb, &f, &split(&data, false), &split(&parked, false))?;
        dwb.save(self.data()).context("data file not written")?;
        Ok(Built {
            data,
            parked,
            before,
            summary,
            log: self.log.clone(),
        })
    }

    /// engine `cleanup_inputs`: the returns reports whose returns are all on the master, and the order reports
    /// ORDER_KEEP_DAYS past their period, deleted.
    fn cleanup(&mut self, data: &BTreeMap<String, Vec<Rec>>) -> Result<()> {
        let today = self.opts.today;
        let (mut gone, mut kept) = (0, 0);
        for name in SHEETS {
            let keys: HashSet<Key> = data
                .get(name)
                .map(|r| r.iter().map(Rec::key).collect())
                .unwrap_or_default();
            for path in Inputs::walk(&self.inputs.root.join(name)) {
                let kind = self.inputs.kind(&path);
                let Some(kind) = kind.filter(|k| matches!(k, Kind::Transit | Kind::Delivered | Kind::Order)) else {
                    continue;
                };
                let rel = self.inputs.rel(&path);
                let why = if kind == Kind::Order {
                    match PERIOD_RE.captures(&base_name(&path)) {
                        None => Some("no period in the name".to_string()),
                        Some(m) => {
                            let end = NaiveDate::parse_from_str(&m[2], "%Y-%m-%d")?;
                            let left = ORDER_KEEP_DAYS - (today - end).num_days();
                            (left >= 0).then(|| format!("returns can still come for {left} days"))
                        }
                    }
                } else {
                    let recs = self.parse_returns(&path, kind)?.recs;
                    let n = recs.iter().filter(|r| !keys.contains(&r.key())).count();
                    (n > 0).then(|| format!("{n} returns not in the master yet"))
                };
                if let Some(why) = why {
                    kept += 1;
                    self.say(format!("  {:<58} kept - {why}", cut(&rel, 58)));
                    continue;
                }
                gone += 1;
                self.say(format!("  {:<58} used - deleted", cut(&rel, 58)));
                std::fs::remove_file(&path)?;
            }
        }
        self.say(format!("  {gone} report(s) deleted, {kept} still pending\n"));
        Ok(())
    }
}

fn prev_truthy(p: &(Option<f64>, Option<V>)) -> bool {
    // a tuple is always truthy in Python
    let _ = p;
    true
}

fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    n(a) == n(b)
}

fn src_of(col: &str) -> &'static [&'static str] {
    match col {
        "return_created_date" => &["return_created_date", "order_rto_date", "rto_cancel_date"],
        "forward_tracking_number" => &["forward_tracking_number", "forward_tracking_number_1"],
        "SPF PAID" => &["SPF PAID", "PAYMENT AMOUNT"],
        other => leak(other),
    }
}

/// A column name as a one-item source list (the columns are a fixed, small set).
fn leak(col: &str) -> &'static [&'static str] {
    static CACHE: LazyLock<std::sync::Mutex<HashMap<String, &'static [&'static str]>>> =
        LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
    let mut c = CACHE.lock().expect("cache");
    if let Some(v) = c.get(col) {
        return v;
    }
    let s: &'static str = Box::leak(col.to_string().into_boxed_str());
    let v: &'static [&'static str] = Box::leak(vec![s].into_boxed_slice());
    c.insert(col.to_string(), v);
    v
}

#[derive(Debug, Clone)]
struct Ticket {
    created: NaiveDateTime,
    id: Option<V>,
    status: Option<V>,
    reason: Option<V>,
}

#[derive(Default)]
struct Parsed {
    recs: Vec<Rec>,
    only_transit: HashMap<Key, HashMap<String, V>>,
    wh_model: BTreeMap<String, Vec<String>>,
    too_old: i64,
    dropped: i64,
}

#[derive(Debug, Clone)]
struct LogEntry {
    account: Option<V>,
    report: Option<V>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    file: Option<V>,
    processed: Option<V>,
}

impl LogEntry {
    fn account_text(&self) -> String {
        super::text(self.account.as_ref())
    }
    fn cells(&self) -> [Option<V>; 6] {
        [
            self.account.clone(),
            self.report.clone(),
            Some(V::Dt(self.from)),
            Some(V::Dt(self.to)),
            self.file.clone(),
            self.processed.clone(),
        ]
    }
}

/// engine `merge_tickets`.
fn merge_tickets(
    tickets: &mut HashMap<String, Ticket>,
    portal_oids: &mut HashSet<String>,
    found: Vec<(String, Ticket)>,
    from_portal: bool,
) {
    for (oid, mut val) in found {
        let prev = tickets.get(&oid).cloned();
        let same = prev
            .as_ref()
            .is_some_and(|p| super::text(p.id.as_ref()) == super::text(val.id.as_ref()));
        if same && portal_oids.contains(&oid) && !from_portal {
            continue;
        }
        if prev.is_none() || same || prev.as_ref().is_some_and(|p| val.created >= p.created) {
            if from_portal {
                portal_oids.insert(oid.clone());
            }
            if same && val.reason.is_none() {
                val.reason = prev.and_then(|p| p.reason);
            }
            tickets.insert(oid, val);
        }
    }
}

/// engine `merge_into`.
fn merge_into(old: &mut Rec, new: &Rec) {
    let new_wins = new.kind == "DELIVERED" && old.kind != "DELIVERED";
    for col in RAW {
        let Some(nv) = new.get(col) else { continue };
        match old.get(col) {
            None => old.set(col, Some(nv.clone())),
            Some(ov) => {
                if col == "type" {
                    if norm(Some(ov)) == "RTO_OR_CANCEL" && norm(Some(nv)) != "RTO_OR_CANCEL" {
                        old.set(col, Some(nv.clone()));
                    }
                } else if new_wins || new.kind == old.kind {
                    old.set(col, Some(nv.clone()));
                }
            }
        }
    }
    if new.kind == "DELIVERED" {
        old.kind = "DELIVERED".into();
    }
}

fn manual_received(rec: &Rec, ids: &HashSet<String>, awbs: &HashSet<String>) -> bool {
    MASTER_ID_COLS.iter().any(|c| {
        let n = norm(rec.get(c));
        !n.is_empty() && ids.contains(&n)
    }) || MASTER_AWB_COLS.iter().any(|c| {
        let n = norm(rec.get(c));
        !n.is_empty() && awbs.contains(&n)
    })
}

/// engine `claim_tat`.
fn claim_tat(rec: &Rec) -> String {
    let Some(raised) = rec.ticket_created.filter(|t| *t != dt_min()) else {
        return String::new();
    };
    if let Some(d) = rec.get("deliver_to_seller_date").and_then(V::dt)
        && d.date() <= raised.date()
    {
        return if (raised.date() - d.date()).num_days() <= 7 {
            "WITHIN"
        } else {
            "OUTSIDE"
        }
        .into();
    }
    let Some(created) = rec.get("return_created_date").and_then(V::dt) else {
        return String::new();
    };
    let age = (raised.date() - created.date()).num_days();
    if (60..=120).contains(&age) { "WITHIN" } else { "OUTSIDE" }.into()
}

pub fn is_in_transit(rec: &Rec) -> bool {
    !(truthy(rec.get("deliver_to_seller_date")) || is_delivered_status(rec.get("status")))
}

pub fn not_worked(rec: &Rec) -> bool {
    NOT_WORKED_MODELS.contains(&or_text(rec.get("model")).to_uppercase().as_str())
}

/// engine `_read_old_rows`.
fn read_old_rows(path: &Path, base: &mut BTreeMap<String, Ordered<Key, Rec>>) -> Result<()> {
    let names = book::sheet_names(path);
    let mut sheets: Vec<&str> = SHEETS.to_vec();
    sheets.push(PARKED_SHEET);
    sheets.extend(OLD_PARKED_SHEETS);
    let mut cols: Vec<&str> = RAW.to_vec();
    for set in [
        &MANUAL_COLS[..],
        &TICKET_COLS[..],
        &PAYMENT_COLS[..],
        &ORDER_COLS[..],
        &POD_TYPES[..],
        &[RETURN_POD_DATE][..],
    ] {
        cols.extend_from_slice(set);
    }
    for sheet in sheets {
        if !names.iter().any(|n| n == sheet) {
            continue;
        }
        let rows = book::rows(path, Some(sheet), true)?;
        let mut it = rows.into_iter();
        let mut hdr: Vec<String> = Vec::new();
        for probe in it.by_ref() {
            hdr = probe
                .iter()
                .map(|h| h.as_ref().map(|v| v.text().trim().to_string()).unwrap_or_default())
                .collect();
            if hdr.iter().any(|h| h == "order_line_id") {
                break;
            }
        }
        let idx: HashMap<&str, usize> = hdr.iter().enumerate().map(|(i, h)| (h.as_str(), i)).collect();
        if !idx.contains_key("order_line_id") {
            continue;
        }
        for r in it {
            let raw = |h: &str| idx.get(h).and_then(|i| r.get(*i)).and_then(Option::as_ref);
            let mut rec = Rec::default();
            for col in &cols {
                if FORMULA_COLS.contains(col) {
                    continue;
                }
                for s in src_of(col) {
                    if !idx.contains_key(*s) {
                        continue;
                    }
                    let v = if RAW.contains(col) {
                        typed(col, raw(s))
                    } else {
                        clean(raw(s))
                    };
                    if v.is_some() {
                        rec.set(col, v);
                        break;
                    }
                }
            }
            for col in FORMULA_COLS {
                if !idx.contains_key(col) {
                    continue;
                }
                let v = raw(col);
                if let Some(V::Str(s)) = v
                    && s.trim_start().starts_with('=')
                {
                    continue;
                }
                if let Some(v) = clean(v) {
                    rec.set(col, Some(v));
                    rec.locked.insert(col.to_string());
                }
            }
            let name = if base.contains_key(sheet) {
                sheet.to_string()
            } else {
                match raw(PARKED_ACCOUNT) {
                    Some(V::Str(s)) => s.clone(),
                    _ => continue,
                }
            };
            let k = rec.key();
            if !base.contains_key(&name) || k.0.is_empty() || too_old(&rec) {
                continue;
            }
            rec.kind = if truthy(rec.get("deliver_to_seller_date")) {
                "DELIVERED"
            } else {
                "TRANSIT"
            }
            .into();
            if let Some(b) = base.get_mut(&name) {
                b.insert(k, rec);
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ formulas

/// engine `build_formulas` for sheet row n (1-based).
pub fn build_formulas(n: usize) -> HashMap<&'static str, String> {
    let at = |h: &str| format!("{}{n}", c(h));
    let (rcd, dlv, st, ty, trk) = (
        at("return_created_date"),
        at("deliver_to_seller_date"),
        at("status"),
        at("type"),
        at("return_tracking_number"),
    );
    let (age, fin, tkt, oms, man) = (
        at("AGE (DAYS)"),
        at("FINAL RETURN STATUS"),
        at("TICKET ID"),
        at("OMSGURU STATUS"),
        at("MANUAL RETURN STATUS"),
    );
    let start = format!("IF({dlv}<>\"\",{dlv},{rcd})");
    let f_age = format!("=IF({start}=\"\",\"\",MAX(0,TODAY()-INT({start})))");
    let f_month = format!("=IF({dlv}<>\"\",TEXT({dlv},\"yyyy-mm\"),IF({rcd}=\"\",\"\",TEXT({rcd},\"yyyy-mm\")))");
    let (spf, settle, debit, fee, tks) = (
        at("SPF PAID"),
        at("ORDER SETTLEMENT"),
        at("RETURN DEBIT"),
        at("RETURN CHARGE"),
        at("STATUS"),
    );
    let f_final = format!(
        "=IF({spf}<>\"\",\"SPF Paid\",IF(AND({tkt}<>\"\",OR({tks}=\"ACCEPT\",{tks}=\"INVOICE_INITIATED\",{tks}=\"PAYMENT_COMPLETED\")),\"SPF Accepted\",IF(OR(ISNUMBER(SEARCH(\"RECEIVED\",{oms})),ISNUMBER(SEARCH(\"RECEIVED\",{man})),ISNUMBER(SEARCH(\"PICKUP NOT DONE\",{man}))),\"Return Received\",IF(AND(ISNUMBER({settle}),{debit}=\"\",{fee}=\"\"),\"Payment Received\",\"\"))))"
    );
    let f_type = format!(
        "=IF({fin}=\"Return Received\",\"RECEIVED\",IF(OR({dlv}<>\"\",{st}=\"Ret Delivered\",{st}=\"Delivered\"),\"RETURN NOT RECEIVED\",IF(OR({st}=\"Ret Created\",{st}=\"Ret Dispatched\",{st}=\"RTO Created\",{st}=\"Dispatched\"),\"RETURN IN TRANSIT\",IF(AND({ty}=\"Return\",{trk}=\"\"),\"NO RETURN TRACKING\",\"RETURN IN TRANSIT\"))))"
    );
    let mdl = at("model");
    let nw = format!(
        "OR({})",
        NOT_WORKED_MODELS
            .iter()
            .map(|x| format!("{mdl}=\"{x}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    let f_status = format!(
        "=IF({tkt}<>\"\",\"CLAIM DONE\",IF({nw},\"NON ELIGIBLE\",IF(NOT(ISNUMBER({age})),\"NON ELIGIBLE\",IF(AND({fin}<>\"\",{fin}<>\"Payment Received\"),\"NON ELIGIBLE\",IF({dlv}<>\"\",IF({age}<=7,\"ELIGIBLE\",\"EXPIRED\"),IF({age}<60,\"UPCOMING CLAIM\",IF({age}<=120,\"ELIGIBLE\",\"EXPIRED\")))))))"
    );
    let legs = [settle.clone(), debit.clone(), spf.clone()].join(",");
    let f_net = format!("=IF(COUNT({legs})=0,\"\",SUM({legs}))");
    HashMap::from([
        ("RETURN MONTH", f_month),
        ("AGE (DAYS)", f_age),
        ("CLAIM STATUS", f_status),
        ("CLAIM TYPE", f_type),
        ("FINAL RETURN STATUS", f_final),
        ("NET", f_net),
    ])
}

fn is_num(v: Option<&V>) -> bool {
    matches!(v, Some(V::Int(_) | V::Float(_)))
}

/// Python `sum()` of numbers: an int while every one is an int.
fn py_sum<'a>(vals: impl Iterator<Item = &'a V>) -> V {
    let mut total = V::Int(0);
    for v in vals {
        total = match (&total, v) {
            (V::Int(a), V::Int(b)) => V::Int(a + b),
            (a, b) => V::Float(a.num().unwrap_or(0.0) + b.num().unwrap_or(0.0)),
        };
    }
    total
}

/// engine `row_values`: what the formulas give for this row (a cell typed over by hand keeps its value).
pub fn row_values(rec: &Rec, today: NaiveDate) -> HashMap<String, V> {
    let mut out: HashMap<String, V> = HashMap::new();
    let day = |v: Option<&V>| v.and_then(V::dt).map(|t| t.date());
    let mut get = |h: &str, calc: &dyn Fn() -> V| -> V {
        let v = if rec.locked.contains(h) {
            rec.get(h).cloned().unwrap_or(V::s(""))
        } else {
            calc()
        };
        out.insert(h.into(), v.clone());
        v
    };
    let (rcd, dlv) = (rec.get("return_created_date"), rec.get("deliver_to_seller_date"));
    let month_day = (if blank(dlv) { None } else { day(dlv) }).or_else(|| day(rcd));
    get("RETURN MONTH", &|| {
        V::s(month_day.map(|d| d.format("%Y-%m").to_string()).unwrap_or_default())
    });
    let start = if blank(dlv) { day(rcd) } else { day(dlv) };
    let age = get("AGE (DAYS)", &|| {
        start.map_or(V::s(""), |s| V::Int((today - s).num_days().max(0)))
    });
    let fin = get("FINAL RETURN STATUS", &|| {
        if !blank(rec.get("SPF PAID")) {
            return V::s("SPF Paid");
        }
        if !blank(rec.get("TICKET ID")) && SPF_ACCEPTED.contains(&or_text(rec.get("STATUS")).to_uppercase().as_str()) {
            return V::s("SPF Accepted");
        }
        let (oms, man) = (
            or_text(rec.get("OMSGURU STATUS")).to_uppercase(),
            or_text(rec.get("MANUAL RETURN STATUS")).to_uppercase(),
        );
        if oms.contains("RECEIVED") || man.contains("RECEIVED") || man.contains("PICKUP NOT DONE") {
            return V::s("Return Received");
        }
        if is_num(rec.get("ORDER SETTLEMENT")) && blank(rec.get("RETURN DEBIT")) && blank(rec.get("RETURN CHARGE")) {
            return V::s("Payment Received");
        }
        V::s("")
    });
    let fin_text = fin.text();
    get("CLAIM TYPE", &|| {
        let st = or_text(rec.get("status")).to_lowercase();
        if fin_text == "Return Received" {
            return V::s("RECEIVED");
        }
        if !blank(dlv) || st == "ret delivered" || st == "delivered" {
            return V::s("RETURN NOT RECEIVED");
        }
        if ["ret created", "ret dispatched", "rto created", "dispatched"].contains(&st.as_str()) {
            return V::s("RETURN IN TRANSIT");
        }
        if or_text(rec.get("type")).to_lowercase() == "return" && blank(rec.get("return_tracking_number")) {
            return V::s("NO RETURN TRACKING");
        }
        V::s("RETURN IN TRANSIT")
    });
    let age_n = age.num();
    let fin_trim = or_text(Some(&fin)).trim().to_string();
    get("CLAIM STATUS", &|| {
        if !blank(rec.get("TICKET ID")) {
            return V::s("CLAIM DONE");
        }
        let model = or_text(rec.get("model")).to_uppercase();
        if NOT_WORKED_MODELS.contains(&model.as_str())
            || !matches!(age, V::Int(_) | V::Float(_))
            || !(fin_trim.is_empty() || fin_trim == "Payment Received")
        {
            return V::s("NON ELIGIBLE");
        }
        let a = age_n.unwrap_or(0.0);
        if !blank(dlv) {
            return V::s(if a <= 7.0 { "ELIGIBLE" } else { "EXPIRED" });
        }
        V::s(if a < 60.0 {
            "UPCOMING CLAIM"
        } else if a <= 120.0 {
            "ELIGIBLE"
        } else {
            "EXPIRED"
        })
    });
    let legs: Vec<&V> = ["ORDER SETTLEMENT", "RETURN DEBIT", "SPF PAID"]
        .iter()
        .filter_map(|h| rec.get(h))
        .filter(|v| matches!(v, V::Int(_) | V::Float(_)))
        .collect();
    get("NET", &|| {
        if legs.is_empty() {
            V::s("")
        } else {
            py_sum(legs.iter().copied())
        }
    });
    out
}

// ------------------------------------------------------------------------------------------------ write helpers

fn dedupe_details(details: &[Detail]) -> Vec<Detail> {
    let mut by: Ordered<String, Detail> = Ordered::new();
    for d in details {
        by.insert(super::text(d.get("TICKET ID")), d.clone());
    }
    by.into_values()
}

fn line_text(v: Option<&V>) -> String {
    let s = or_text(v).trim().to_string();
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

fn ticket_compensation(
    data: &mut BTreeMap<String, Vec<Rec>>,
    parked: &mut BTreeMap<String, Vec<Rec>>,
    old: &[Detail],
    details: &[Detail],
) {
    let mut paid: HashMap<String, f64> = HashMap::new();
    for d in old.iter().chain(details) {
        let raw = or_text(d.get("COMPENSATION")).replace(',', "");
        let Some(amt) = py_float_parse(&raw) else { continue };
        let oli = line_text(d.get("ORDER LINE ID"));
        if amt > 0.0 && !oli.is_empty() {
            paid.insert(oli, amt);
        }
    }
    for name in SHEETS {
        for rec in data.get_mut(name).into_iter().chain(parked.get_mut(name)).flatten() {
            let oli = line_text(rec.get("order_line_id"));
            if let Some(a) = paid.get(&oli)
                && blank(rec.get("SPF PAID"))
            {
                rec.set("SPF PAID", Some(V::Float(*a)));
            }
        }
    }
}

fn ticket_not_picked(
    data: &mut BTreeMap<String, Vec<Rec>>,
    parked: &mut BTreeMap<String, Vec<Rec>>,
    old: &[Detail],
    details: &[Detail],
) {
    let olis: HashSet<String> = old
        .iter()
        .chain(details)
        .filter(|d| or_text(d.get(PICKUP_CHECK)).starts_with(NOT_PICKED_MARK))
        .map(|d| line_text(d.get("ORDER LINE ID")))
        .collect();
    for name in SHEETS {
        for rec in data.get_mut(name).into_iter().chain(parked.get_mut(name)).flatten() {
            if olis.contains(&line_text(rec.get("order_line_id"))) && blank(rec.get("MANUAL RETURN STATUS")) {
                rec.set("MANUAL RETURN STATUS", Some(V::s(NOT_PICKED_STATUS)));
            }
        }
    }
}

/// engine `drop_duplicates`: one row per order line in the whole master.
pub fn drop_duplicates(data: &mut BTreeMap<String, Vec<Rec>>, parked: &mut BTreeMap<String, Vec<Rec>>) {
    let key = |r: &Rec| -> Option<String> {
        match r.get("order_line_id") {
            None => None,
            Some(V::Str(s)) if s.is_empty() => None,
            Some(v) => Some(v.text().trim().to_string()),
        }
    };
    let mut on_accounts: HashSet<String> = HashSet::new();
    for name in SHEETS {
        let mut seen = HashSet::new();
        let rows = data.remove(name).unwrap_or_default();
        let keep: Vec<Rec> = rows
            .into_iter()
            .filter(|r| match key(r) {
                None => true,
                Some(k) => seen.insert(k),
            })
            .collect();
        on_accounts.extend(seen);
        data.insert(name.into(), keep);
    }
    for rows in parked.values_mut() {
        let mut seen = HashSet::new();
        rows.retain(|r| match key(r) {
            None => true,
            Some(k) => !on_accounts.contains(&k) && seen.insert(k),
        });
    }
}

// ------------------------------------------------------------------------------------------------ SUMMARY

struct SumCol {
    label: &'static str,
    kind: &'static str,
    val: Option<&'static str>,
    crit: Vec<(&'static str, Vec<&'static str>, bool)>,
}

fn summary_cols() -> Vec<SumCol> {
    let pending = || ("FINAL RETURN STATUS", vec![""], false);
    let one = |c: &'static str, v: &'static str| (c, vec![v], false);
    vec![
        SumCol {
            label: "TOTAL RETURNS",
            kind: "count",
            val: None,
            crit: vec![],
        },
        SumCol {
            label: "RETURN RECEIVED",
            kind: "count",
            val: None,
            crit: vec![one("FINAL RETURN STATUS", "Return Received")],
        },
        SumCol {
            label: "SPF / PAYMENT SETTLED",
            kind: "count",
            val: None,
            crit: vec![(
                "FINAL RETURN STATUS",
                vec!["SPF Paid", "SPF Accepted", "Payment Received"],
                true,
            )],
        },
        SumCol {
            label: "IN TRANSIT",
            kind: "t_count",
            val: None,
            crit: vec![pending()],
        },
        SumCol {
            label: "IN TRANSIT AMT",
            kind: "t_sum",
            val: Some("ORDER AMOUNT"),
            crit: vec![pending()],
        },
        SumCol {
            label: "DELIVERED PENDING",
            kind: "a_count",
            val: None,
            crit: vec![pending()],
        },
        SumCol {
            label: "DELIVERED PENDING AMT",
            kind: "a_sum",
            val: Some("ORDER AMOUNT"),
            crit: vec![pending()],
        },
        SumCol {
            label: "ELIGIBLE CLAIMS",
            kind: "count",
            val: None,
            crit: vec![one("CLAIM STATUS", "ELIGIBLE")],
        },
        SumCol {
            label: "ELIGIBLE CLAIM AMT",
            kind: "sum",
            val: Some("ORDER AMOUNT"),
            crit: vec![one("CLAIM STATUS", "ELIGIBLE")],
        },
        SumCol {
            label: "UPCOMING CLAIM AMT",
            kind: "sum",
            val: Some("ORDER AMOUNT"),
            crit: vec![one("CLAIM STATUS", "UPCOMING CLAIM")],
        },
        SumCol {
            label: "CLAIM DONE",
            kind: "count",
            val: None,
            crit: vec![one("CLAIM STATUS", "CLAIM DONE")],
        },
        SumCol {
            label: "SPF PAID AMT",
            kind: "sum",
            val: Some("SPF PAID"),
            crit: vec![],
        },
    ]
}

fn split_kind(kind: &str) -> (&str, &str) {
    match kind.rsplit_once('_') {
        Some((w, b)) => (w, b),
        None => ("", kind),
    }
}

fn same_ci(a: Option<&V>, b: &str) -> bool {
    let a = a.map_or(String::new(), V::text);
    a.trim().to_uppercase() == b.trim().to_uppercase()
}

fn summary_value(recs: &[&Rec], bk: &str, base: &str, val: Option<&str>, crit: &[(&str, Vec<&str>, bool)]) -> V {
    let mut total = V::Int(0);
    for rec in recs {
        if NOT_WORKED_MODELS.contains(&or_text(rec.get("model")).to_uppercase().as_str()) {
            continue;
        }
        if !same_ci(rec.value("RETURN MONTH"), bk) {
            continue;
        }
        if !crit
            .iter()
            .all(|(ch, cv, _)| cv.iter().any(|x| same_ci(rec.value(ch), x)))
        {
            continue;
        }
        if base == "sum" {
            if let Some(v) = rec.value(val.unwrap_or_default())
                && is_num(Some(v))
            {
                total = py_sum([total.clone(), v.clone()].iter());
            }
        } else {
            total = py_sum([total.clone(), V::Int(1)].iter());
        }
    }
    total
}

fn add_v(a: &V, b: &V) -> V {
    py_sum([a.clone(), b.clone()].iter())
}

/// engine `write_summary` (by month): the SUMMARY sheet's cells; the next free row. Also its cells as the shadow
/// records them ([row, col, value]).
fn write_summary(
    ws: &mut Worksheet,
    f: &Formats,
    data: &BTreeMap<String, Vec<Rec>>,
    parked: &BTreeMap<String, Vec<Rec>>,
) -> Result<(serde_json::Value, usize)> {
    let cols = summary_cols();
    let mut cells: Vec<serde_json::Value> = Vec::new();
    let mut put = |ws: &mut Worksheet,
                   row: usize,
                   col: usize,
                   v: &V,
                   fmt: Option<&rust_xlsxwriter::Format>,
                   value: &V|
     -> Result<()> {
        let (r, cl) = (row as u32, col as u16);
        match v {
            V::Str(s) if s.starts_with('=') => {
                cells.push(serde_json::json!([row, col, value.json()]));
                book::formula(ws, r, cl, s, fmt, value)?;
            }
            other => {
                cells.push(serde_json::json!([row, col, other.typed()]));
                book::write(ws, r, cl, other, fmt, &f.date)?;
            }
        }
        Ok(())
    };
    let zero = V::Int(0);
    let mut head: Vec<&str> = vec!["ACCOUNT", "RETURN MONTH"];
    head.extend(cols.iter().map(|c| c.label));
    for (i, h) in head.iter().enumerate() {
        put(ws, 0, i, &V::s(*h), Some(&f.head_work), &zero)?;
        ws.set_column_width(i as u16, if i < 2 { 12 } else { 19 })?;
    }
    ws.set_freeze_panes(1, 2)?;
    let mut values: HashMap<(usize, usize), V> = HashMap::new();
    let n_transit: usize = SHEETS.iter().map(|n| parked.get(*n).map_or(0, Vec::len)).sum();
    let ranges = |sheet: &str, n: usize| -> HashMap<String, String> {
        let last = n + FIRST_DATA_ROW - 1;
        let mut out: HashMap<String, String> = HEADERS
            .iter()
            .map(|h| {
                (
                    h.to_string(),
                    format!("'{sheet}'!${0}${FIRST_DATA_ROW}:${0}${last}", c(h)),
                )
            })
            .collect();
        let acc = col_name(HEADERS.len());
        out.insert(
            PARKED_ACCOUNT.into(),
            format!("'{sheet}'!${acc}${FIRST_DATA_ROW}:${acc}${last}"),
        );
        out
    };
    let mut r = 2usize;
    let mut totals: Vec<usize> = Vec::new();
    let empty: Vec<Rec> = Vec::new();
    for name in SHEETS {
        let acc_rows = data.get(name).unwrap_or(&empty);
        let park_rows = parked.get(name).unwrap_or(&empty);
        let recs: Vec<&Rec> = acc_rows
            .iter()
            .chain(park_rows.iter())
            .filter(|r| !NOT_WORKED_MODELS.contains(&or_text(r.get("model")).to_uppercase().as_str()))
            .collect();
        let buckets: BTreeSet<String> = recs
            .iter()
            .filter_map(|r| r.value("RETURN MONTH"))
            .map(|m| or_text(Some(m)).trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        if buckets.is_empty() {
            continue;
        }
        let transit_rows: &Vec<Rec> = if n_transit > 0 { park_rows } else { &empty };
        let mut parts_of: Vec<(HashMap<String, String>, Vec<String>)> = vec![(ranges(name, acc_rows.len()), vec![])];
        if n_transit > 0 {
            let t = ranges(PARKED_SHEET, n_transit);
            let acc = t[PARKED_ACCOUNT].clone();
            parts_of.push((t, vec![acc, format!("\"{name}\"")]));
        }
        let first = r;
        for bk in &buckets {
            put(ws, r - 1, 0, &V::s(name), None, &zero)?;
            put(ws, r - 1, 1, &V::s(bk.clone()), None, &zero)?;
            for (j, col) in cols.iter().enumerate() {
                let j = j + 3;
                let (where_, base) = split_kind(col.kind);
                let mut terms: Vec<String> = Vec::new();
                for (k, (rg, extra)) in parts_of.iter().enumerate() {
                    if (where_ == "t" && k == 0) || (where_ == "a" && k > 0) {
                        continue;
                    }
                    let mut parts = vec![rg["RETURN MONTH"].clone(), format!("\"{bk}\"")];
                    for mdl in NOT_WORKED_MODELS {
                        parts.push(rg["model"].clone());
                        parts.push(format!("\"<>{mdl}\""));
                    }
                    parts.extend(extra.iter().cloned());
                    let multi = col.crit.iter().find(|(_, _, m)| *m);
                    let values_list: Vec<Option<&str>> = match multi {
                        Some((_, vs, _)) => vs.iter().map(|v| Some(*v)).collect(),
                        None => vec![None],
                    };
                    for value in values_list {
                        let mut p = parts.clone();
                        for (ch, cv, m) in &col.crit {
                            p.push(rg[*ch].clone());
                            p.push(format!("\"{}\"", if *m { value.unwrap_or_default() } else { cv[0] }));
                        }
                        terms.push(if base == "sum" {
                            format!("SUMIFS({},{})", rg[col.val.unwrap_or_default()], p.join(","))
                        } else {
                            format!("COUNTIFS({})", p.join(","))
                        });
                    }
                }
                let pool: Vec<&Rec> = [acc_rows, transit_rows]
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| !((where_ == "t" && *k == 0) || (where_ == "a" && *k > 0)))
                    .flat_map(|(_, rs)| rs.iter())
                    .collect();
                let v = summary_value(&pool, bk, base, col.val, &col.crit);
                values.insert((r, j), v.clone());
                let text = format!(
                    "={}",
                    if terms.is_empty() {
                        "0".to_string()
                    } else {
                        terms.join("+")
                    }
                );
                put(
                    ws,
                    r - 1,
                    j - 1,
                    &V::s(text),
                    Some(if base == "sum" { &f.amount } else { &f.count }),
                    &v,
                )?;
            }
            r += 1;
        }
        // the account's TOTAL row
        put(ws, r - 1, 0, &V::s(name), Some(&f.tot_mid), &zero)?;
        put(ws, r - 1, 1, &V::s("TOTAL"), Some(&f.tot_mid), &zero)?;
        for (j, col) in cols.iter().enumerate() {
            let j = j + 3;
            let letter = col_name(j - 1);
            let total = (first..r).fold(V::Int(0), |acc, x| add_v(&acc, values.get(&(x, j)).unwrap_or(&zero)));
            values.insert((r, j), total.clone());
            let fmt = if split_kind(col.kind).1 == "sum" {
                &f.tot_mid_amount
            } else {
                &f.tot_mid_count
            };
            put(
                ws,
                r - 1,
                j - 1,
                &V::s(format!("=SUM({letter}{first}:{letter}{})", r - 1)),
                Some(fmt),
                &total,
            )?;
        }
        totals.push(r);
        r += 2;
    }
    if !totals.is_empty() {
        put(ws, r - 1, 0, &V::s("ALL"), Some(&f.tot_grand), &zero)?;
        put(ws, r - 1, 1, &V::s("GRAND TOTAL"), Some(&f.tot_grand), &zero)?;
        for (j, col) in cols.iter().enumerate() {
            let j = j + 3;
            let letter = col_name(j - 1);
            let total = totals
                .iter()
                .fold(V::Int(0), |acc, x| add_v(&acc, values.get(&(*x, j)).unwrap_or(&zero)));
            let text = format!(
                "={}",
                totals
                    .iter()
                    .map(|x| format!("{letter}{x}"))
                    .collect::<Vec<_>>()
                    .join("+")
            );
            let fmt = if split_kind(col.kind).1 == "sum" {
                &f.tot_grand_amount
            } else {
                &f.tot_grand_count
            };
            put(ws, r - 1, j - 1, &V::s(text), Some(fmt), &total)?;
        }
    }
    let summary = serde_json::json!({"title": "SUMMARY", "by_day": false,
        "columns": cols.iter().map(|c| c.label).collect::<Vec<_>>(), "cells": cells});
    Ok((summary, r))
}

fn gaps(periods: &[(NaiveDateTime, NaiveDateTime)]) -> String {
    let mut out = Vec::new();
    let mut reach = periods[0].1;
    for (start, end) in &periods[1..] {
        if *start > reach + TimeDelta::days(1) {
            let (a, b) = (reach + TimeDelta::days(1), *start - TimeDelta::days(1));
            out.push(if a == b {
                a.format("%d-%m-%Y").to_string()
            } else {
                format!("{} to {}", a.format("%d-%m-%Y"), b.format("%d-%m-%Y"))
            });
        }
        reach = reach.max(*end);
    }
    out.join(", ")
}

fn write_coverage(
    ws: &mut Worksheet,
    f: &Formats,
    mut r: usize,
    log: &[LogEntry],
    data: &BTreeMap<String, Vec<&Rec>>,
    inputs: &Inputs,
) -> Result<()> {
    let w = |ws: &mut Worksheet,
             row: usize,
             col: usize,
             v: Option<V>,
             fmt: Option<&rust_xlsxwriter::Format>|
     -> Result<()> {
        match v {
            Some(v) => book::write(ws, row as u32, col as u16, &v, fmt, &f.date),
            None => {
                if let Some(x) = fmt {
                    ws.write_blank(row as u32, col as u16, x)?;
                }
                Ok(())
            }
        }
    };
    w(
        ws,
        r - 1,
        0,
        Some(V::s(format!(
            "INPUT DATA COVERAGE (every report processed - see INPUT LOG in {DATA_NAME})"
        ))),
        Some(&f.tot_grand),
    )?;
    r += 1;
    for (i, h) in ["ACCOUNT", "REPORT", "FROM", "TO", "FILES", "MISSING DATES", "NOTE"]
        .iter()
        .enumerate()
    {
        w(ws, r - 1, i, Some(V::s(*h)), Some(&f.head_work))?;
    }
    // files in input/ with no period in their name
    let mut undated: HashMap<(String, &str), usize> = HashMap::new();
    for name in SHEETS {
        for path in Inputs::walk(&inputs.root.join(name)) {
            let kind = inputs
                .found
                .get(&path)
                .and_then(|x| x.kind)
                .or_else(|| Inputs::find(&path).kind);
            let k = match kind {
                Some(Kind::Transit) => "TRANSIT",
                Some(Kind::Delivered) => "DELIVERED",
                Some(Kind::Order) => "ORDER",
                _ => continue,
            };
            if !PERIOD_RE.is_match(&base_name(&path)) {
                *undated.entry((name.to_string(), k)).or_insert(0) += 1;
            }
        }
    }
    for name in SHEETS {
        for (kind, label) in [
            ("TRANSIT", "RETURN IN TRANSIT"),
            ("DELIVERED", "RETURN DELIVERED"),
            ("ORDER", "ORDER REPORT"),
        ] {
            let mut periods: Vec<(NaiveDateTime, NaiveDateTime)> = log
                .iter()
                .filter(|e| e.account_text() == name && super::text(e.report.as_ref()) == label)
                .map(|e| (e.from, e.to))
                .collect();
            periods.sort();
            let u = undated.get(&(name.to_string(), kind)).copied().unwrap_or(0);
            let (n, first, last, gap) = if periods.is_empty() {
                (u, None, None, String::new())
            } else {
                let g = gaps(&periods);
                (
                    periods.len() + u,
                    Some(periods[0].0),
                    periods.iter().map(|p| p.1).max(),
                    if g.is_empty() { "NONE".to_string() } else { g },
                )
            };
            if label == "ORDER REPORT" {
                let rows = data.get(name).cloned().unwrap_or_default();
                let days: Vec<Option<&V>> = rows
                    .iter()
                    .filter(|r| r.get("ORDER AMOUNT").is_none())
                    .map(|r| r.get("return_created_date"))
                    .collect();
                let dated: Vec<NaiveDateTime> = days.iter().filter_map(|d| d.and_then(V::dt)).collect();
                if !days.is_empty() {
                    let fmt =
                        |d: Option<&NaiveDateTime>| d.map_or("?".to_string(), |d| d.format("%d-%m-%Y").to_string());
                    w(
                        ws,
                        r,
                        6,
                        Some(V::s(format!(
                            "{} returns have no order amount (returned {} to {}) - download the order report for the weeks before them",
                            days.len(),
                            fmt(dated.iter().min()),
                            fmt(dated.iter().max())
                        ))),
                        None,
                    )?;
                }
            }
            r += 1;
            w(ws, r - 1, 0, Some(V::s(name)), None)?;
            w(ws, r - 1, 1, Some(V::s(label)), None)?;
            w(ws, r - 1, 2, first.map(V::Dt), Some(&f.date))?;
            w(ws, r - 1, 3, last.map(V::Dt), Some(&f.date))?;
            w(ws, r - 1, 4, Some(V::Int(n as i64)), Some(&f.count))?;
            let mut note = if first.is_some() { gap } else { "NO FILES".into() };
            if u > 0 {
                note += &format!("  ({u} file(s) with no period in the name)");
            }
            w(ws, r - 1, 5, Some(V::s(note)), None)?;
        }
    }
    Ok(())
}

fn write_input_log(wb: &mut Workbook, f: &Formats, log: &[LogEntry]) -> Result<()> {
    let ws = wb.add_worksheet().set_name(INPUT_LOG_SHEET)?;
    let widths = [12, 20, 12, 12, 42, 14];
    for (i, h) in INPUT_LOG_COLS.iter().enumerate() {
        book::write(ws, 0, i as u16, &V::s(*h), Some(&f.head_work), &f.date)?;
        ws.set_column_width(i as u16, widths[i])?;
    }
    ws.set_freeze_panes(1, 0)?;
    for (r, e) in log.iter().enumerate() {
        for (i, v) in e.cells().iter().enumerate() {
            let fmt = [2, 3, 5].contains(&i).then_some(&f.date);
            match v {
                Some(v) => book::write(ws, (r + 1) as u32, i as u16, v, fmt, &f.date)?,
                None => {
                    if let Some(x) = fmt {
                        ws.write_blank((r + 1) as u32, i as u16, x)?;
                    }
                }
            }
        }
    }
    Ok(())
}

pub const DETAIL_COLS: [&str; 22] = [
    "ACCOUNT",
    "TICKET ID",
    "ORDER LINE ID",
    "RETURN ID",
    "ORDER ID",
    "CATEGORY",
    "STATUS",
    "NEEDS OUR REPLY",
    "CREATED",
    "LAST UPDATED",
    "STATUS HISTORY",
    "REASON",
    "COMPENSATION",
    "UTR",
    "PAYMENT INITIATED",
    "DESCRIPTION",
    "SUPPORT TICKET",
    "REPLIES",
    "LAST REPLY BY",
    "LAST REPLY AT",
    "LAST REPLY",
    "PICKUP CHECK",
];

fn write_ticket_details(wb: &mut Workbook, f: &Formats, old: &[Detail], details: &[Detail]) -> Result<()> {
    let mut merged: Ordered<String, Detail> = Ordered::new();
    for d in old {
        let id = d.get("TICKET ID");
        if id.is_some() && !matches!(id, Some(V::Str(s)) if s.is_empty()) {
            merged.insert(super::text(id), d.clone());
        }
    }
    for d in details {
        merged.insert(super::text(d.get("TICKET ID")), d.clone());
    }
    if merged.is_empty() {
        return Ok(());
    }
    let tid = |d: &Detail| -> i64 {
        let t = match d.get("TICKET ID") {
            None => "0".to_string(),
            Some(v) if !truthy(Some(v)) => "0".to_string(),
            Some(v) => v.text(),
        };
        py_float_parse(&t).map_or(0, |x| -(x.trunc() as i64))
    };
    let mut rows = merged.into_values();
    rows.sort_by(|a, b| {
        let k = |d: &Detail| {
            (
                or_text(d.get("NEEDS OUR REPLY")) != "YES",
                super::text(d.get("ACCOUNT")),
                tid(d),
            )
        };
        k(a).cmp(&k(b))
    });
    let widths: HashMap<&str, f64> = HashMap::from([
        ("ACCOUNT", 8.0),
        ("TICKET ID", 11.0),
        ("ORDER LINE ID", 14.0),
        ("RETURN ID", 14.0),
        ("ORDER ID", 14.0),
        ("CATEGORY", 18.0),
        ("STATUS", 18.0),
        ("NEEDS OUR REPLY", 9.0),
        ("CREATED", 17.0),
        ("LAST UPDATED", 17.0),
        ("STATUS HISTORY", 40.0),
        ("REASON", 40.0),
        ("COMPENSATION", 12.0),
        ("UTR", 18.0),
        ("PAYMENT INITIATED", 17.0),
        ("DESCRIPTION", 30.0),
        ("SUPPORT TICKET", 12.0),
        ("REPLIES", 8.0),
        ("LAST REPLY BY", 16.0),
        ("LAST REPLY AT", 17.0),
        ("LAST REPLY", 70.0),
    ]);
    let ws = wb.add_worksheet().set_name(DETAIL_SHEET)?;
    for (i, h) in DETAIL_COLS.iter().enumerate() {
        book::write(ws, 0, i as u16, &V::s(*h), Some(&f.head_work), &f.date)?;
        ws.set_column_width(i as u16, widths.get(h).copied().unwrap_or(14.0))?;
    }
    ws.set_row_height(0, 18)?;
    for (r, d) in rows.iter().enumerate() {
        let r = (r + 1) as u32;
        for (i, h) in DETAIL_COLS.iter().enumerate() {
            let Some(v) = d.get(*h) else { continue };
            if matches!(v, V::Str(s) if s.is_empty()) {
                continue;
            }
            let v = match v {
                V::Float(x) if x.fract() == 0.0 => V::Int(*x as i64),
                other => other.clone(),
            };
            match &v {
                V::Dt(_) => book::write(ws, r, i as u16, &v, Some(&f.date), &f.date)?,
                V::Str(s) => {
                    let fmt = (*h == "NEEDS OUR REPLY" && s == "YES").then_some(&f.alert);
                    book::write_text(ws, r, i as u16, s, fmt)?;
                }
                other => book::write(ws, r, i as u16, other, None, &f.date)?,
            }
        }
    }
    ws.set_freeze_panes(1, 2)?;
    ws.autofilter(0, 0, rows.len() as u32, (DETAIL_COLS.len() - 1) as u16)?;
    Ok(())
}

fn widths(h: &str) -> f64 {
    match h {
        "seller_id" => 10.0,
        "warehouse_id" => 12.0,
        "model" => 9.0,
        "seller_order_id" => 24.0,
        "order_group_id" | "order_line_id" | "return_id" => 14.0,
        "return_created_date" => 16.0,
        "RETURN MONTH" => 12.0,
        "deliver_to_seller_date" => 17.0,
        "type" => 10.0,
        "status" => 14.0,
        "return_status" => 12.0,
        "forward_tracking_number" | "forward_tracking_number_2" | "return_tracking_number" => 17.0,
        "AGE (DAYS)" => 10.0,
        "CLAIM STATUS" => 16.0,
        "CLAIM TYPE" => 21.0,
        "OMSGURU STATUS" => 20.0,
        "MANUAL RETURN STATUS" => 21.0,
        "FINAL RETURN STATUS" => 19.0,
        "TICKET ID" | "CLAIM TAT" | "STATUS" => 12.0,
        "REJECTION REASON" => 46.0,
        "SPF PAID" => 15.0,
        "UTR NO" => 30.0,
        "RETURN CHARGE" | "ORDER AMOUNT" | "RETURN DEBIT" => 14.0,
        "ORDER SETTLEMENT" => 16.0,
        "NET" => 12.0,
        "STORE ORDER ID" => 22.0,
        "DISPATCH STATUS" => 15.0,
        "DISPATCH DATE" => 14.0,
        "DISPATCH VOUCHER" => 18.0,
        "PICKUP POD" | "RETURN POD" => 12.0,
        RETURN_POD_DATE => 16.0,
        _ => 14.0,
    }
}

fn note_of(h: &str) -> Option<&'static str> {
    Some(match h {
        "return_created_date" => {
            "Fallback clock start. For type=Return this is the return\ncreation date, for type=RTO the RTO creation date. The\nsource reports keep these in two separate columns but never\nfill both (verified across 84,901 rows), so they are one."
        }
        "RETURN MONTH" => {
            "yyyy-mm, so sorting or filtering this column A to Z gives\nchronological order. Delivered back to us (account sheets):\nthe deliver_to_seller_date month. Not delivered (RETURN IN\nTRANSIT sheet): the return_created_date month."
        }
        "deliver_to_seller_date" => {
            "From the Return Delivery Report - when the portal handed\nthe shipment back to the seller. When this is filled, it\nis where AGE starts counting from."
        }
        "forward_tracking_number" => {
            "Forward AWB. The Return Delivery Report calls this\nforward_tracking_number_1 - on the 34,580 overlapping\nrows both values were identical, so it is one column."
        }
        "AGE (DAYS)" => {
            "Days from the clock start until TODAY.\nClock start = deliver_to_seller_date when there is one,\notherwise return_created_date."
        }
        "CLAIM STATUS" => {
            "Per SPF POLICY.pdf Annexure 1.\n\nCLAIM DONE - a ticket has already been raised\n\nSJIT / FBM order -> NON ELIGIBLE, these are not worked\n\nyou confirmed you have it (FINAL RETURN STATUS =\nReturn Received), or SPF paid / accepted\n-> NON ELIGIBLE, nothing to claim. Payment Received\n(the order paid out) is still claimed.\n\ndelivery date present - return not received claim,\n7 days from the delivery date:\n  AGE <= 7  -> ELIGIBLE\n  AGE > 7   -> EXPIRED\n\nno delivery date (clause 8):\n  AGE < 60      -> UPCOMING CLAIM\n  AGE 60 to 120 -> ELIGIBLE\n  AGE > 120     -> EXPIRED"
        }
        "CLAIM TYPE" => {
            "RECEIVED            - you confirmed you have it\nRETURN NOT RECEIVED - portal handed it back, you never got it\nRETURN IN TRANSIT   - still on the way\nNO RETURN TRACKING  - the return has no tracking number at all"
        }
        "OMSGURU STATUS" => {
            "Yours to fill in. The script leaves it alone, with one\nexception: when the GR/GRN report has booked this\nparcel in, it is set to \"Return Received ERP\". A goods\nreceipt is physical proof the return is back, so it\noutranks whatever in-flight status was there."
        }
        "MANUAL RETURN STATUS" => {
            "Yours to fill in. The script only writes here when the\nmanual return sheet has a RECD row whose order id,\nreturn id or AWB matches this row."
        }
        "TICKET ID" => "From the ticket report. Your previous value stays if none is found.",
        "CLAIM TAT" => {
            "Was the claim raised inside the SPF window?\nWITHIN TAT: within 7 days of the return delivered to us, or from\nday 60 to day 120 after return_created_date if it never came back.\nOUTSIDE TAT: any other day. Blank: the ticket date is not known."
        }
        "STATUS" => "The SPF ticket portal status (ACCEPT / REJECT / OPEN).",
        "REJECTION REASON" => {
            "From the ticket report - why Myntra rejected the claim.\nOnly filled when STATUS is REJECT."
        }
        "SPF PAID" => {
            "What Myntra actually paid for this claim, taken from the\npayment report (Settled_Amount on the NOD payout line).\n\nNOT the paymentAmount column - that one is the total of the\nwhole NEFT batch and is identical on every line sharing a UTR.\n\nBlank means the payment report has no payout for this order\nline yet."
        }
        "NET" => {
            "What this order line actually left in the bank:\nORDER SETTLEMENT + RETURN DEBIT + SPF PAID.\n\nRETURN CHARGE is not added - it already sits inside RETURN DEBIT.\n\nNegative means the return cost you more than the sale and the\nSPF claim brought back."
        }
        "UTR NO" => {
            "Bank reference of the payout that carried this claim - use it to\nfind the credit in the bank statement. Several claims normally\nshare one UTR because they were paid in the same batch."
        }
        "STORE ORDER ID" => {
            "The portal store order id, from the Seller Orders Report,\nmatched on order line id.\n\nMyntra exports it with a leading apostrophe because it is 21\ndigits - too long to survive as a number - so it is kept as\ntext here and the apostrophe stripped."
        }
        "ORDER AMOUNT" => {
            "What the customer paid for this line, from the Seller Orders\nReport: `final amount` = `total mrp` - `discount`.\n\nNot `total mrp`, which is the list price nobody paid, and not\n`seller price`, the smaller ex-charges figure the payment\nreport calls customer_paid_amt - that is the wrong number this\ncolumn held before 2026-09-09.\n\nBlank means this order line is not in the order report yet."
        }
        "ORDER SETTLEMENT" => {
            "What Myntra actually paid out for the order, from the\npayment report (Settled_Amount on the Forward lines). This\nis ORDER AMOUNT less commission, logistics and tax\ndeductions - the money that reached the bank for the sale.\n\nMyntra sometimes splits one order across two payouts;\nthose lines are added together here.\n\nIt is the SALE leg only. What the return took back is\nnot netted off - see RETURN CHARGE and SPF PAID."
        }
        "RETURN DEBIT" => {
            "The whole return reversal, from the payment report\n(Settled_Amount on the Reverse line). Negative: Myntra takes\nback the refund it gave the customer AND charges the return\n\nRETURN CHARGE is one PART of this figure, not an extra\ndeduction on top of it. Do not subtract it again."
        }
        "RETURN CHARGE" => {
            "What Myntra charged you for handling this return, from the\npayment report (Logistics_Commission on the Reverse line).\nGST included - it works out to exactly 1.18 x the fee base.\n\nThis is the fee only. The refund of what the customer paid is\na separate figure and is NOT counted here.\n\nBlank means no fee was charged on this return, or the payment\nreport has no Reverse line that can be matched to it."
        }
        _ => return None,
    })
}

/// engine `write_row_sheets`: the account sheets, then RETURN IN TRANSIT (ACCOUNT last) when it has rows.
fn write_row_sheets(
    wb: &mut Workbook,
    f: &Formats,
    data: &BTreeMap<String, Vec<Rec>>,
    parked: &BTreeMap<String, Vec<Rec>>,
) -> Result<()> {
    let col_fmt: Vec<Option<&rust_xlsxwriter::Format>> = HEADERS
        .iter()
        .map(|h| {
            if DATE_COLS.contains(h) || DTIME_COLS.contains(h) {
                Some(&f.date)
            } else if MONEY_COLS.contains(h) {
                Some(&f.money)
            } else if NUM_COLS.contains(h) {
                Some(&f.num)
            } else {
                None
            }
        })
        .collect();
    let transit: Vec<(Option<&str>, &Rec)> = SHEETS
        .iter()
        .flat_map(|n| parked.get(*n).into_iter().flatten().map(move |r| (Some(*n), r)))
        .collect();
    let mut sheets: Vec<(&str, Vec<(Option<&str>, &Rec)>)> = SHEETS
        .iter()
        .map(|n| (*n, data.get(*n).into_iter().flatten().map(|r| (None, r)).collect()))
        .collect();
    if !transit.is_empty() {
        sheets.push((PARKED_SHEET, transit));
    }
    let acc_col = HEADERS.len() as u16;
    for (name, rows) in sheets {
        let ws = wb.add_worksheet().set_name(name)?.set_formula_result_default("");
        let last = rows.len() + FIRST_DATA_ROW - 1;
        // the SUBTOTAL band
        for (i, h) in HEADERS.iter().enumerate() {
            if [
                "ORDER AMOUNT",
                "ORDER SETTLEMENT",
                "RETURN DEBIT",
                "RETURN CHARGE",
                "SPF PAID",
                "NET",
            ]
            .contains(h)
            {
                let total = rows
                    .iter()
                    .filter_map(|(_, r)| r.value(h))
                    .filter(|v| is_num(Some(v)))
                    .fold(V::Int(0), |a, v| add_v(&a, v));
                let l = col_name(i);
                book::formula(
                    ws,
                    0,
                    i as u16,
                    &format!("=SUBTOTAL(9,{l}{FIRST_DATA_ROW}:{l}{last})"),
                    Some(&f.band_total),
                    &total,
                )?;
            } else {
                ws.write_blank(0, i as u16, &f.band)?;
            }
        }
        ws.set_row_height(0, 18)?;
        for (i, h) in HEADERS.iter().enumerate() {
            let fmt = if WORK.contains(h) { &f.head_work } else { &f.head };
            book::write(ws, 1, i as u16, &V::s(*h), Some(fmt), &f.date)?;
            ws.set_column_width(i as u16, widths(h))?;
            if let Some(cf) = col_fmt[i] {
                ws.set_column_format(i as u16, cf)?;
            }
            if let Some(n) = note_of(h) {
                book::note(ws, 1, i as u16, n)?;
            }
        }
        if name == PARKED_SHEET {
            book::write(ws, 1, acc_col, &V::s(PARKED_ACCOUNT), Some(&f.head), &f.date)?;
            ws.set_column_width(acc_col, 10)?;
        }
        ws.set_row_height(1, 18)?;
        ws.set_freeze_panes((FIRST_DATA_ROW - 1) as u32, 0)?;
        for (i, (account, rec)) in rows.iter().enumerate() {
            let r = i + FIRST_DATA_ROW;
            let row = (r - 1) as u32;
            if let Some(a) = account {
                book::write(ws, row, acc_col, &V::s(*a), None, &f.date)?;
            }
            let formulas = build_formulas(r);
            let calc = rec.calc.clone().unwrap_or_default();
            for (j, h) in HEADERS.iter().enumerate() {
                if FORMULA_COLS.contains(h) && !rec.locked.contains(*h) {
                    let v = calc.get(*h).cloned().unwrap_or(V::s(""));
                    book::formula(ws, row, j as u16, &formulas[h], None, &v)?;
                    continue;
                }
                let Some(v) = rec.get(h) else { continue };
                book::write(ws, row, j as u16, v, None, &f.date)?;
            }
        }
        if !rows.is_empty() {
            let last_col = HEADERS.len() - usize::from(name != PARKED_SHEET);
            ws.autofilter(1, 0, (last - 1) as u32, last_col as u16)?;
        }
    }
    Ok(())
}

/// The shadow's `rows` record of a build: per account and in-transit sheet, each row's fields, its formula
/// values as saved, its hand-typed cells and the worked-out values.
pub fn shadow_rows(built: &Built) -> serde_json::Value {
    const FIELDS: [&str; 16] = [
        "order_line_id",
        "return_created_date",
        "deliver_to_seller_date",
        "SPF PAID",
        "TICKET ID",
        "STATUS",
        "OMSGURU STATUS",
        "MANUAL RETURN STATUS",
        "ORDER SETTLEMENT",
        "RETURN DEBIT",
        "RETURN CHARGE",
        "status",
        "type",
        "return_tracking_number",
        "model",
        "ORDER AMOUNT",
    ];
    let typed = |v: Option<&V>| v.map_or(serde_json::Value::Null, V::typed);
    serde_json::Value::Array(
        [("account", &built.data), ("in transit", &built.parked)]
            .iter()
            .flat_map(|(sheet, of)| {
                SHEETS.iter().map(move |name| {
                    let rows: Vec<serde_json::Value> = of
                        .get(*name)
                        .map(|rows| {
                            rows.iter()
                                .map(|r| {
                                    let calc = r.calc.clone().unwrap_or_default();
                                    serde_json::json!([
                                        FIELDS.iter().map(|h| typed(r.get(h))).collect::<Vec<_>>(),
                                        FORMULA_COLS.iter().map(|h| typed(r.get(h))).collect::<Vec<_>>(),
                                        r.locked.iter().collect::<Vec<_>>(),
                                        FORMULA_COLS.iter().map(|h| typed(calc.get(*h))).collect::<Vec<_>>(),
                                    ])
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    serde_json::json!([name, sheet, rows])
                })
            })
            .collect(),
    )
}

/// `pipeline.master_rows` over a written master (and, with `data`, the bot's data file next to it): each row of an
/// account (its sheet, then its rows on the in-transit sheets) as header -> value.
pub fn master_rows(path: &Path, account: &str, with_data: bool) -> Result<Vec<HashMap<String, V>>> {
    let mut out = Vec::new();
    let mut paths = vec![path.to_path_buf()];
    if with_data {
        paths.push(path.with_file_name(DATA_NAME));
    }
    for p in paths {
        if !p.exists() {
            continue;
        }
        let names = book::sheet_names(&p);
        let mut sheets = vec![account, PARKED_SHEET];
        sheets.extend(OLD_PARKED_SHEETS);
        for sheet in sheets {
            if !names.iter().any(|n| n == sheet) {
                continue;
            }
            let rows = book::rows(&p, Some(sheet), false)?;
            let mut it = rows.into_iter();
            let mut head: Vec<String> = Vec::new();
            for probe in it.by_ref() {
                head = probe
                    .iter()
                    .map(|h| h.as_ref().map(|v| v.text().trim().to_string()).unwrap_or_default())
                    .collect();
                if head.iter().any(|h| h == "order_line_id") {
                    break;
                }
            }
            if !head.iter().any(|h| h == "order_line_id") {
                continue;
            }
            for values in it {
                let mut r: HashMap<String, V> = HashMap::new();
                for (h, v) in head.iter().zip(values) {
                    if let Some(v) = v {
                        r.insert(h.clone(), v);
                    } else {
                        r.remove(h);
                    }
                }
                if sheet != account && r.get(PARKED_ACCOUNT).map(V::text).as_deref() != Some(account) {
                    continue;
                }
                match r.get("order_line_id") {
                    None => continue,
                    Some(V::Str(s)) if s.is_empty() => continue,
                    _ => {}
                }
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// A TICKETS row from JSON (a null left out, a whole number as an int).
pub fn detail_of(v: &serde_json::Value) -> Detail {
    let mut d = Detail::new();
    if let Some(o) = v.as_object() {
        for (k, x) in o {
            let v = match x {
                serde_json::Value::Null => continue,
                serde_json::Value::Bool(b) => V::Bool(*b),
                serde_json::Value::Number(n) => match n.as_i64() {
                    Some(i) if !n.is_f64() => V::Int(i),
                    _ => V::Float(n.as_f64().unwrap_or(0.0)),
                },
                serde_json::Value::String(s) => V::s(s.as_str()),
                other => V::s(other.to_string()),
            };
            d.insert(k.clone(), v);
        }
    }
    d
}

/// A TICKETS row as JSON.
pub fn detail_json(d: &Detail) -> serde_json::Value {
    serde_json::Value::Object(d.iter().map(|(k, v)| (k.clone(), v.json())).collect())
}

/// The engine's own `norm` on text (re-exported for the bot's rules).
pub fn norm_str(s: &str) -> String {
    norm_text(s)
}
