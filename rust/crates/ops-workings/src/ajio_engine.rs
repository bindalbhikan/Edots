//! The whole AJIO master build (`ajio_spf/master_engine.py`, `main()`), run on a copy of the SPF run's work folder:
//! files input/ (returns reports to input/RTV Report/ under their period, exact copies deleted), reads the master
//! (RETURN DELIVERED and RETURN IN TRANSIT), folds every returns report into it, numbers the measure columns, keeps
//! one row per invoice + SKU and per forward parcel + SKU, looks every return up in OMS Guru, the manual register,
//! the ERP GRN, the returns POD register, the ticket export, the dispatch register, the vendor ledger and the
//! Credit Note Report, and writes the master again: both row sheets in the master's own look (column order,
//! header style, number formats, widths, frozen pane), the four computed columns as formulas with their worked-out
//! values, SUMMARY with its formulas and values, the input coverage, and the INPUT LOG in the bot's data file; the
//! reports read are deleted. Prints the same log as Python.
//!
//! Row rules (text, dates, same value, the computed columns) are in `ajio_master`. The shadow (`shadow`) runs this
//! on a copy of the folder Python's build started from and compares the master, the data file, what is left in
//! input/ and the log with Python's. It never touches Drive, OMSGuru or AJIO.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, anyhow, bail};
use calamine::{Data, Reader, Sheets, open_workbook_auto_from_rs};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use regex::Regex;
use serde_json::{Value, json};

use crate::ajio_master::{self, MANUAL_CLAIM, PAYMENT_DONE, RECEIVED};
use crate::master_files::{day_value, dt_of, dt_text, dt_value};
use crate::shadow_kit::{Bundle, Report, py_float, py_float_of, py_repr, py_round};
use crate::xlsx_look::{self, Font as LookFont, Kind, Look, Xf};
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatPattern, Formula, Workbook, Worksheet};

// ------------------------------------------------------------------ constants (master_engine.py)

const SHARED: &str = r"Z:\Serein\SereinData\serein\return sheet_W\OMSGURU RETURN SHEETS_08-12-2023";
pub const MASTER: &str = "AJIO MASTER.xlsx";
pub const DATA: &str = "AJIO SPF BOT DATA.xlsx";
const OMS_NAME: &str = "AJIO RETURN SHEET OMS GURU.xlsx";
const MANUAL_NAME: &str = "AJIO RETURN SHEET MANUAL.xlsx";
const MANUAL_SHEET_DIR: &str = "input/Manual Sheet";
const OMS_HINT: &str = "OMS GURU";
const MANUAL_HINT: &str = "MANUAL";
const BACKUP_DIR: &str = "tmp/spreadsheets/backup";
const INPUT_DIR: &str = "input";
const REPORT_DIR: &str = "input/RTV Report";
const IMPORTED: &str = "IMPORTED ON";
const HAND_KEPT: [&str; 10] = [
    "TICKET ID",
    "STATUS",
    "SUBISSUETYPE",
    "SELLER LAST COMMENT",
    "SELLER COMMENT DATE",
    "SUPPORT LAST REPLY",
    "SUPPORT REPLY BY",
    "SUPPORT REPLY DATE",
    "G4 PAYMENT",
    "IC REVERSE",
];
const HAND_EMPTY: [&str; 2] = ["", "#N/A"];
const NUMERIC: [&str; 24] = [
    "Return QTY",
    "Return Value",
    "Credit Note Value",
    "Credit Note Pre Tax Value",
    "Credit Note Tax Value",
    "CGST AMOUNT",
    "CGST PERCENTAGE",
    "IGST AMOUNT",
    "IGST PERCENTAGE",
    "SGST AMOUNT",
    "SGST PERCENTAGE",
    "FWD B2B Invoice Amt",
    "MRP",
    "JioCode",
    "HSN",
    "Return Shipment ID",
    "Credit Note Number",
    "FWD Seller Order ID",
    "FWD PO No",
    "Delivery Challan No",
    "Ret Doc No",
    "Return AWB No",
    "FWD AWB",
    "EAN",
];
const BLANK_ON_IMPORT: [&str; 3] = ["OMSGURU STATUS", "OMS RECEIVED DATE", "MANUAL RETURN STATUS"];
pub const SHEET: &str = "RETURN DELIVERED";
const LEGACY_SHEET: &str = "Sheet1";
pub const SUMMARY_SHEET: &str = "SUMMARY";
pub const TRANSIT_SHEET: &str = "RETURN IN TRANSIT";
const MASTER_SHEETS: [&str; 2] = [SHEET, TRANSIT_SHEET];
const ACCOUNT: &str = "POB ID";
const AMOUNT: &str = "FWD B2B Invoice Amt";
const NO_TICKET: [&str; 2] = ["", "#N/A"];
const SUMMARY_HEADER_FILL: u32 = 0xFFFF00;
const SUMMARY_TOTAL_FILL: u32 = 0xD9E1F2;
const COUNT_FORMAT: &str = "0";
const AMOUNT_FORMAT: &str = "#,##0.00";
const DATE_FORMAT: &str = "dd-mm-yyyy";
const DATETIME_FORMAT: &str = "dd-mm-yyyy hh:mm";
const SOURCE_FILL: u32 = 0xC8F7C8;
const DERIVED_FILL: u32 = 0xFFFF00;
const DERIVED: [&str; 8] = [
    "RETURN MONTH",
    "AGE (DAYS)",
    "CLAIM STATUS",
    "CLAIM TYPE",
    "OMSGURU STATUS",
    "OMS RECEIVED DATE",
    "MANUAL RETURN STATUS",
    "FINAL RETURN STATUS",
];
const INVOICE: &str = "FWD B2B INVOICE No";
const RETURN_ORDER: &str = "RETURN ORDER NUMBER";
const EXPORT_GAPS: [&str; 2] = ["FWD AWB", "FWD Carrier Name"];
const IDENTIFIERS: [&str; 11] = [
    "RETURN ORDER NUMBER",
    "Return Shipment ID",
    "Return AWB No",
    "Delivery Challan No",
    "Ret Doc No",
    "Credit Note Number",
    "FWD Seller Order ID",
    "Cust Order No",
    "FWD PO No",
    "FWD B2B INVOICE No",
    "FWD AWB",
];
const OMS_STRONG: [(&str, &str); 1] = [("Return AWB No", "Return Tracker")];
const OMS_WEAK: [(&str, &str); 4] = [
    ("Return AWB No", "FWD Tracker"),
    ("FWD AWB", "FWD Tracker"),
    ("FWD B2B INVOICE No", "Invoice Number"),
    ("FWD Seller Order ID", "Order Number"),
];
const OMS_RECEIVED: [&str; 4] = [
    "RETURN RECEIVED",
    "CANCELLED RETURN RECEIVED",
    "PARTIAL RETURN RECEIVED",
    "PARTIAL CANCELLED RETURN RECEIVED",
];
const PROGRESS_DATES: [&str; 6] = [
    "Credit Note Acceptance date",
    "Credit Note Generation Date",
    "QC completion date",
    "Delivery Challan Date",
    "Return Delivered Date",
    "Return Created Date",
];
const GRN_HINT: &str = "GRN";
const GRN_RECEIVED: &str = "Return Received ERP";
const GRN_TRACKING: [&str; 2] = ["FWD AWB", "Return AWB No"];
const GRN_ORDER: &str = "Cust Order No";
const GRN_PREFIX: &str = "NAN-";
const GRN_ORDER_COLUMNS: [&str; 2] = ["Order Item Id", "Portal"];
const POD_HINT: &str = "RETURN PODS";
pub const POD_RECEIVED: &str = "Return Received POD";
const POD_DELIVERED: [&str; 2] = ["DELIVERED", "ACCEPTED"];
const POD_TRACKING: &str = "Return AWB No";
const TICKET_HINT: &str = "TICKET";
const TICKET_FIELDS: [(&str, &str); 4] = [
    ("TICKET ID", "ticketId"),
    ("STATUS", "status"),
    ("SUBISSUETYPE", "subIssueType"),
    ("TICKET DATE", "createdDate"),
];
const SELLER_COMMENT: [&str; 2] = ["SELLER LAST COMMENT", "SELLER COMMENT DATE"];
const SUPPORT_REPLY: [&str; 3] = ["SUPPORT LAST REPLY", "SUPPORT REPLY BY", "SUPPORT REPLY DATE"];
const COMMENTS: [&str; 5] = [
    "SELLER LAST COMMENT",
    "SELLER COMMENT DATE",
    "SUPPORT LAST REPLY",
    "SUPPORT REPLY BY",
    "SUPPORT REPLY DATE",
];
const TICKET_HEADERS: [&str; 9] = [
    "TICKET ID",
    "STATUS",
    "SUBISSUETYPE",
    "TICKET DATE",
    "SELLER LAST COMMENT",
    "SELLER COMMENT DATE",
    "SUPPORT LAST REPLY",
    "SUPPORT REPLY BY",
    "SUPPORT REPLY DATE",
];
const RETIRED: [&str; 2] = ["lastCommentText", "lastCommentBy"];
const LAST_COMMENT_FIELDS: [&str; 4] = ["lastCommentType", "lastCommentBy", "lastCommentAt", "lastCommentText"];
const DISPATCH_HINT: &str = "DISPATCH";
const DISPATCH_FIELDS: [&str; 5] = [
    "Order Portal Name",
    "Order ID",
    "SKU Code",
    "Voucher Date",
    "Voucher No.",
];
const DISPATCH_TRACKING: &str = "FWD AWB";
const DISPATCH_DATE: &str = "DISPATCH DATE";
const DISPATCH_VOUCHER: &str = "DISPATCH VOUCHER NO";
const DISPATCH_HEADERS: [&str; 2] = [DISPATCH_DATE, DISPATCH_VOUCHER];
const CREDIT_NOTE_HINT: &str = "CREDITNOTE";
const CN_INVOICE: &str = "FWD B2B INVOICE No";
const CN_STATUS: &str = "Credit Note Posting Status";
const CN_ACCEPTED: &str = "Credit Note Acceptance date";
const CN_POSTED: &str = "POSTING_COMPLETED";
const PAYMENT_HINT: &str = "PAYMENT";
/// (master column, document type, ledger field, master field it matches, weight fields)
const PAYMENT_LINKS: [(&str, &str, &str, &str, &[&str]); 2] = [
    (
        "G4 PAYMENT",
        "G4",
        "REFERENCE",
        "FWD B2B INVOICE No",
        &["FWD B2B Invoice Amt"],
    ),
    (
        "IC REVERSE",
        "IC",
        "PONO",
        "Delivery Challan No",
        &["Credit Note Value", "FWD B2B Invoice Amt"],
    ),
];
const REQUIRED: [&str; 20] = [
    "RETURN ORDER NUMBER",
    "Return Created Date",
    "3PL Delivery Status",
    "Delivery Challan Date",
    "Credit Note Value",
    "FWD B2B Invoice Amt",
    "POB ID",
    "RETURN MONTH",
    "AGE (DAYS)",
    "CLAIM STATUS",
    "CLAIM TYPE",
    "OMSGURU STATUS",
    "MANUAL RETURN STATUS",
    "FINAL RETURN STATUS",
    "G4 PAYMENT",
    "IC REVERSE",
    "TICKET ID",
    "STATUS",
    "SUBISSUETYPE",
    "TICKET DATE",
];
const REPORT_MARKERS: [&str; 3] = ["RETURN ORDER NUMBER", "Return Created Date", "POB ID"];
pub const INPUT_LOG_SHEET: &str = "INPUT LOG";
const INPUT_LOG_HEADERS: [&str; 8] = [
    "ACCOUNT",
    "FROM",
    "TO",
    "ROWS",
    "FILE FROM",
    "FILE TO",
    "FILE",
    "PROCESSED ON",
];
const DELIVERED_STATUSES: [&str; 3] = ["RETURN_DELIVERED", "RETURN_PROCESSED", "CREDIT_NOTE_CREATED"];
const NO_PICKUP: [&str; 3] = ["NOT PICKED UP", "PICKUP CANCELLED", "PICKUP FAILED"];

static PERIOD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\d{4}-\d{2}-\d{2}) to (\d{4}-\d{2}-\d{2})(?:\s*\(\d+\))?\.xlsx$").expect("regex")
});
static PORTAL_MONTH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)_(\d{4})-(\d{2})\.xlsx$").expect("regex"));

fn return_status_rank(s: &str) -> i64 {
    match s {
        "RETURN_CREATED" => 1,
        "RETURN_DELIVERED" => 2,
        "RETURN_PROCESSED" => 3,
        "CREDIT_NOTE_CREATED" => 4,
        _ => 0,
    }
}

fn oms_status_rank(s: &str) -> i64 {
    match s {
        "CANCEL INIT" => 1,
        "RETURN INIT" => 2,
        "IN TRANSIT" => 3,
        "DELIVERED" => 4,
        "PARTIAL RETURN RECEIVED" | "PARTIAL CANCELLED RETURN RECEIVED" => 5,
        "CANCELLED RETURN RECEIVED" => 6,
        "RETURN RECEIVED" => 7,
        _ => 0,
    }
}

// ------------------------------------------------------------------ cells as Python holds them

/// Python's `date.min`.
fn dmin() -> NaiveDate {
    NaiveDate::from_ymd_opt(1, 1, 1).unwrap_or(NaiveDate::MIN)
}

fn is_dt(v: &Value) -> bool {
    v.get("dt").is_some()
}

/// Python's `str()` of a cell value.
fn pstr(v: &Value) -> String {
    if let Some(t) = dt_of(v) {
        if v.get("day").and_then(Value::as_bool) == Some(true) {
            return t.format("%Y-%m-%d").to_string();
        }
        return dt_text(&t);
    }
    crate::shadow_kit::py_str(v)
}

/// `text`: the comparable text form of a cell.
pub fn text(v: &Value) -> String {
    match dt_of(v) {
        Some(t) => t.format("%Y-%m-%d").to_string(),
        None => ajio_master::text(v),
    }
}

/// `parse_date`.
pub fn pdate(v: &Value) -> Option<NaiveDate> {
    match dt_of(v) {
        Some(t) => Some(t.date()),
        None => v.as_str().and_then(ajio_master::parse_date_text),
    }
}

/// `as_number`.
fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(_) => py_float_of(v),
        _ => None,
    }
}

/// `value in (None, "")`.
fn blank(v: &Value) -> bool {
    v.is_null() || v.as_str() == Some("")
}

/// Python truthiness of a cell value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `same_value`, dates read from cells too.
fn same(new: &Value, old: &Value, is_date: bool) -> bool {
    if is_date {
        let (a, b) = (pdate(new), pdate(old));
        if a.is_some() || b.is_some() {
            return a == b;
        }
    }
    if let (Some(a), Some(b)) = (num(new), num(old)) {
        return (a - b).abs() <= 1e-15 * a.abs().max(b.abs());
    }
    text(new).replace(' ', "") == text(old).replace(' ', "")
}

fn fnum(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// A header as a dict key (its value, type and all).
fn hkey(v: &Value) -> String {
    v.to_string()
}

/// openpyxl's value of a cell (data_only): a whole number as an int, a date-formatted cell as a datetime, an error
/// as its text, an empty cell as None.
fn cell_value(d: &Data) -> Value {
    match d {
        Data::Empty => Value::Null,
        Data::Error(e) => Value::String(e.to_string()),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => Value::String(s.clone()),
        Data::Bool(b) => Value::Bool(*b),
        Data::Int(i) => json!(i),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => json!(*f as i64),
        Data::Float(f) => fnum(*f),
        Data::DateTime(t) => serial_dt(t.as_f64()).map_or(Value::Null, |t| dt_value(&t)),
    }
}

fn excel_base() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(1899, 12, 30)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or_default()
}

fn serial_dt(serial: f64) -> Option<NaiveDateTime> {
    let millis = (serial * 86_400_000.0).round() as i64;
    excel_base().checked_add_signed(chrono::TimeDelta::milliseconds(millis))
}

/// openpyxl's `to_excel` of a datetime.
fn dt_serial(t: &NaiveDateTime) -> f64 {
    let d = *t - excel_base();
    let days = d.num_days();
    let rest = d - chrono::TimeDelta::days(days);
    days as f64 + rest.num_microseconds().unwrap_or(0) as f64 / 86_400_000_000.0
}

/// A workbook's sheets as openpyxl gives them, every row from A1.
struct Book {
    sheets: Sheets<Cursor<Vec<u8>>>,
    names: Vec<String>,
}

type Grid = Vec<Vec<Value>>;

impl Book {
    fn open(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let sheets =
            open_workbook_auto_from_rs(Cursor::new(bytes)).with_context(|| format!("opening {}", path.display()))?;
        let names = sheets.sheet_names().to_vec();
        Ok(Self { sheets, names })
    }

    fn grid(&mut self, name: &str) -> Result<Grid> {
        let range = self
            .sheets
            .worksheet_range(name)
            .map_err(|e| anyhow!("sheet {name}: {e}"))?;
        let Some((r0, c0)) = range.start() else {
            return Ok(vec![]);
        };
        let (r0, c0) = (r0 as usize, c0 as usize);
        let (h, w) = (r0 + range.height(), c0 + range.width());
        let mut g = vec![vec![Value::Null; w]; h];
        for (r, c, d) in range.cells() {
            g[r0 + r][c0 + c] = cell_value(d);
        }
        Ok(g)
    }

    fn first(&mut self) -> Result<Grid> {
        let name = self.names.first().cloned().ok_or_else(|| anyhow!("no sheets"))?;
        self.grid(&name)
    }
}

/// `field_name`: a header reduced to letters and digits, case folded.
fn field_name(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

type Rec = HashMap<String, Value>;

/// `sheet_records`: rows as {field_name(header): value}; None when the workbook has no such sheet.
fn sheet_records(book: &mut Book, name: &str) -> Result<Option<Vec<Rec>>> {
    let Some(sheet) = book
        .names
        .iter()
        .rev()
        .find(|s| field_name(s) == field_name(name))
        .cloned()
    else {
        return Ok(None);
    };
    let grid = book.grid(&sheet)?;
    let mut rows = grid.into_iter();
    let headers: Vec<Option<String>> = rows
        .next()
        .unwrap_or_default()
        .iter()
        .map(|h| (!blank(h)).then(|| field_name(&pstr(h))))
        .collect();
    let mut out = vec![];
    for values in rows {
        let mut rec = Rec::new();
        for (h, v) in headers.iter().zip(values) {
            if let Some(h) = h {
                rec.insert(h.clone(), if blank(&v) { Value::Null } else { v });
            }
        }
        if rec.values().any(|v| !v.is_null()) {
            out.push(rec);
        }
    }
    Ok(Some(out))
}

fn rget<'a>(r: &'a Rec, field: &str) -> &'a Value {
    r.get(&field_name(field)).unwrap_or(&Value::Null)
}

/// `as_timestamp`: a portal time such as "2026-09-02T20:05:34.447" as a datetime.
fn as_timestamp(v: &Value) -> Option<NaiveDateTime> {
    if is_dt(v) && v.get("day").is_none() {
        return dt_of(v);
    }
    let s = v.as_str()?;
    let s: String = s.trim().replace(' ', "T").chars().take(26).collect();
    if let Ok(d) = NaiveDate::parse_from_str(&s, "%Y-%m-%d") {
        return d.and_hms_opt(0, 0, 0);
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(&s, f) {
            return Some(t);
        }
    }
    None
}

/// Python's `int(text)` for a ticket id of digits.
fn ticket_id_value(id: &str) -> Value {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        id.parse::<i64>().map_or_else(|_| json!(id), |n| json!(n))
    } else {
        json!(id)
    }
}

// ------------------------------------------------------------------ the work folder

/// One run of the engine on a work folder: the folder, the day, the log it prints.
pub struct Engine {
    root: PathBuf,
    today: NaiveDate,
    pub log: String,
    file_stats: Vec<(PathBuf, Vec<AccountSpan>)>,
    reports: HashMap<PathBuf, bool>,
}

fn rel_text(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Python's sort of paths: part by part.
fn path_order(a: &Path, b: &Path) -> std::cmp::Ordering {
    let pa: Vec<String> = a
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let pb: Vec<String> = b
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    pa.cmp(&pb)
}

fn mtime_of(p: &Path) -> f64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9)
}

fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let name = e.file_name();
        let rel = rel.join(&name);
        if kind.is_dir() {
            walk(&e.path(), &rel, out);
        } else if kind.is_file() && name.to_string_lossy().ends_with(".xlsx") {
            out.push(rel);
        }
    }
}

fn upper(p: &Path) -> String {
    file_name(p).to_uppercase()
}

fn is_grn(p: &Path) -> bool {
    upper(p).contains(GRN_HINT)
}
fn is_ticket(p: &Path) -> bool {
    upper(p).contains(TICKET_HINT)
}
fn is_payment(p: &Path) -> bool {
    upper(p).contains(PAYMENT_HINT)
}
fn is_dispatch(p: &Path) -> bool {
    upper(p).contains(DISPATCH_HINT)
}
fn is_credit_note(p: &Path) -> bool {
    upper(p).replace(' ', "").contains(CREDIT_NOTE_HINT)
}
fn is_pod(p: &Path) -> bool {
    upper(p).contains(POD_HINT)
}
fn is_other_export(p: &Path) -> bool {
    is_grn(p) || is_ticket(p) || is_payment(p) || is_dispatch(p) || is_credit_note(p) || is_pod(p)
}

fn local_day(secs: f64) -> NaiveDate {
    let whole = secs.floor() as i64;
    chrono::Local
        .timestamp_opt(whole, 0)
        .single()
        .map_or(dmin(), |t| t.date_naive())
}

fn ymd(d: &NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn dmy(d: &NaiveDate) -> String {
    d.format("%d-%m-%Y").to_string()
}

impl Engine {
    pub fn new(root: &Path, today: NaiveDate) -> Self {
        Self {
            root: root.to_path_buf(),
            today,
            log: String::new(),
            file_stats: vec![],
            reports: HashMap::new(),
        }
    }

    fn at(&self, rel: &Path) -> PathBuf {
        self.root.join(rel)
    }

    fn say(&mut self, line: &str) {
        self.log.push_str(line);
        self.log.push('\n');
    }

    /// `waiting_files`: every workbook under input/ but archive/ and Manual Sheet/, sorted.
    fn waiting_files(&self) -> Vec<PathBuf> {
        let mut found = vec![];
        let input = self.at(Path::new(INPUT_DIR));
        if !input.is_dir() {
            return found;
        }
        walk(&input, Path::new(INPUT_DIR), &mut found);
        let skipped = ["archive".to_string(), "manual sheet".to_string()];
        found.retain(|p| {
            if file_name(p).starts_with("~$") {
                return false;
            }
            let parts: Vec<String> = p
                .parent()
                .map(|d| {
                    d.components()
                        .skip(1)
                        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            !parts.iter().any(|x| skipped.contains(x))
        });
        found.sort_by(|a, b| path_order(a, b));
        found
    }

    /// `is_report`: a workbook whose first row carries the returns report's headers.
    fn is_report(&mut self, p: &Path) -> Result<bool> {
        if let Some(&r) = self.reports.get(p) {
            return Ok(r);
        }
        let mut book = Book::open(&self.at(p))?;
        let grid = book.first()?;
        let heads: HashSet<String> = grid
            .first()
            .map(|r| {
                r.iter()
                    .filter(|h| truthy(h))
                    .map(|h| pstr(h).trim().to_string())
                    .collect()
            })
            .unwrap_or_default();
        let r = REPORT_MARKERS.iter().all(|m| heads.contains(*m));
        self.reports.insert(p.to_path_buf(), r);
        Ok(r)
    }

    fn input_files(&mut self) -> Result<Vec<PathBuf>> {
        let mut out = vec![];
        for p in self.waiting_files() {
            if !is_other_export(&p) && self.is_report(&p)? {
                out.push(p);
            }
        }
        Ok(out)
    }

    /// `created_dates`: {account: (first, last, rows)} of one report, by Return Created Date, in first-seen order.
    fn created_dates(&self, p: &Path) -> Result<Vec<AccountSpan>> {
        let mut book = Book::open(&self.at(p))?;
        let grid = book.first()?;
        let mut rows = grid.into_iter();
        let headers: Vec<String> = rows
            .next()
            .unwrap_or_default()
            .iter()
            .map(|h| {
                if h.is_null() {
                    String::new()
                } else {
                    pstr(h).trim().to_string()
                }
            })
            .collect();
        let created = headers
            .iter()
            .position(|h| h == "Return Created Date")
            .ok_or_else(|| anyhow!("'Return Created Date' is not in list"))?;
        let account = headers
            .iter()
            .position(|h| h == ACCOUNT)
            .ok_or_else(|| anyhow!("'POB ID' is not in list"))?;
        let mut found: Vec<AccountSpan> = vec![];
        for values in rows {
            if created >= values.len() {
                continue;
            }
            let Some(when) = pdate(&values[created]) else { continue };
            let acc = text(values.get(account).unwrap_or(&Value::Null));
            match found.iter_mut().find(|(a, _)| *a == acc) {
                Some((_, e)) => *e = (e.0.min(when), e.1.max(when), e.2 + 1),
                None => found.push((acc, (when, when, 1))),
            }
        }
        Ok(found)
    }

    /// `report_period`: the days a report covers.
    fn report_period(&self, p: &Path) -> Result<Option<(NaiveDate, NaiveDate)>> {
        let name = file_name(p);
        if let Some(m) = PERIOD_RE.captures(&name) {
            let a = NaiveDate::parse_from_str(&m[1], "%Y-%m-%d")?;
            let b = NaiveDate::parse_from_str(&m[2], "%Y-%m-%d")?;
            return Ok(Some((a, b)));
        }
        let found = self.created_dates(p)?;
        if found.is_empty() {
            return Ok(None);
        }
        let first = found.iter().map(|(_, e)| e.0).min().unwrap_or_default();
        let last = found.iter().map(|(_, e)| e.1).max().unwrap_or_default();
        if let Some(m) = PORTAL_MONTH_RE.captures(&name) {
            let (y, mo): (i32, u32) = (m[1].parse()?, m[2].parse()?);
            let start = NaiveDate::from_ymd_opt(y, mo, 1).ok_or_else(|| anyhow!("bad month {y}-{mo}"))?;
            let next = if mo == 12 {
                NaiveDate::from_ymd_opt(y + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(y, mo + 1, 1)
            }
            .ok_or_else(|| anyhow!("bad month"))?;
            let month_end = next.pred_opt().unwrap_or(next);
            let downloaded = local_day(mtime_of(&self.at(p)));
            return Ok(Some((start, if downloaded > month_end { month_end } else { last })));
        }
        Ok(Some((first, last)))
    }

    /// `organize_inputs`.
    fn organize_inputs(&mut self) -> Result<()> {
        let (mut moved, mut dupes) = (0, 0);
        for p in self.waiting_files() {
            let rel = rel_text(p.strip_prefix(INPUT_DIR).unwrap_or(&p));
            let (home, name) = if is_other_export(&p) {
                (PathBuf::from(INPUT_DIR), file_name(&p))
            } else if self.is_report(&p)? {
                let name = match self.report_period(&p)? {
                    Some((a, b)) => format!("{} to {}.xlsx", ymd(&a), ymd(&b)),
                    None => file_name(&p),
                };
                (PathBuf::from(REPORT_DIR), name)
            } else {
                self.say(&format!("  {rel}  not an AJIO report - left where it is"));
                continue;
            };
            let stem = Path::new(&name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut number = 2;
            let mut dest = Some(home.join(&name));
            let mut duplicate = false;
            loop {
                let d = dest.clone().unwrap_or_default();
                let (dp, sp) = (self.at(&d), self.at(&p));
                if dp.exists() && std::fs::canonicalize(&dp).ok() == std::fs::canonicalize(&sp).ok() {
                    dest = None;
                    break;
                }
                if !dp.exists() {
                    break;
                }
                if std::fs::read(&dp)? == std::fs::read(&sp)? {
                    duplicate = true;
                    break;
                }
                dest = Some(home.join(format!("{stem} ({number}).xlsx")));
                number += 1;
            }
            let Some(dest) = dest else { continue };
            let dest_rel = rel_text(dest.strip_prefix(INPUT_DIR).unwrap_or(&dest));
            if duplicate {
                dupes += 1;
                self.say(&format!("  {rel}  exact duplicate of {dest_rel} - deleted"));
                std::fs::remove_file(self.at(&p))?;
                continue;
            }
            moved += 1;
            self.say(&format!("  {rel}  ->  {dest_rel}"));
            std::fs::create_dir_all(self.at(&home))?;
            std::fs::rename(self.at(&p), self.at(&dest))?;
            if let Some(r) = self.reports.remove(&p) {
                self.reports.insert(dest.clone(), r);
            }
        }
        if moved > 0 || dupes > 0 {
            self.say(&format!(
                "  {moved} file(s) moved / renamed, {dupes} exact duplicate(s) deleted"
            ));
        } else {
            self.say("  every file is already in its folder under its period name");
        }
        Ok(())
    }

    /// `lookup_sources`: the shared / local sheet (if there) plus every copy in input/Manual Sheet/.
    fn lookup_sources(&self, name: &str, hint: &str, skip: Option<&str>) -> Vec<PathBuf> {
        let mut paths = vec![];
        let shared = PathBuf::from(format!("{SHARED}/{name}"));
        for c in [shared, PathBuf::from(name)] {
            if self.at(&c).exists() {
                paths.push(c);
                break;
            }
        }
        let dir = self.at(Path::new(MANUAL_SHEET_DIR));
        if dir.is_dir() {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|n| n.ends_with(".xlsx"))
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            for n in names {
                let up = n.to_uppercase();
                if n.starts_with("~$") || !up.contains(hint) || skip.is_some_and(|s| up.contains(s)) {
                    continue;
                }
                paths.push(Path::new(MANUAL_SHEET_DIR).join(n));
            }
        }
        paths
    }
}

// ------------------------------------------------------------------ lookups

/// A list that also finds its entries by key, in insertion order (a Python dict).
struct Ordered<K, V> {
    keys: Vec<K>,
    vals: Vec<V>,
    at: HashMap<K, usize>,
}

impl<K: std::hash::Hash + Eq + Clone, V> Ordered<K, V> {
    fn new() -> Self {
        Self {
            keys: vec![],
            vals: vec![],
            at: HashMap::new(),
        }
    }
    fn get(&self, k: &K) -> Option<&V> {
        self.at.get(k).map(|&i| &self.vals[i])
    }
    fn get_mut(&mut self, k: &K) -> Option<&mut V> {
        self.at.get(k).map(|&i| &mut self.vals[i])
    }
    fn put(&mut self, k: K, v: V) {
        match self.at.get(&k) {
            Some(&i) => self.vals[i] = v,
            None => {
                self.at.insert(k.clone(), self.keys.len());
                self.keys.push(k);
                self.vals.push(v);
            }
        }
    }
    fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.keys.iter().zip(self.vals.iter())
    }
}

/// Header positions, as Python's `{header: position}` (the last of two equal headers wins).
#[derive(Clone, Default)]
struct Cols(HashMap<String, usize>);

impl Cols {
    fn of(headers: &[Value]) -> Self {
        let mut m = HashMap::new();
        for (i, h) in headers.iter().enumerate() {
            m.insert(hkey(h), i);
        }
        Self(m)
    }
    fn get(&self, name: &str) -> Option<usize> {
        self.0.get(&hkey(&json!(name))).copied()
    }
    fn need(&self, name: &str) -> Result<usize> {
        self.get(name)
            .ok_or_else(|| anyhow!("KeyError: {}", py_repr(&json!(name))))
    }
    fn has(&self, h: &Value) -> bool {
        self.0.contains_key(&hkey(h))
    }
    fn of_value(&self, h: &Value) -> Option<usize> {
        self.0.get(&hkey(h)).copied()
    }
}

type Row = Vec<Value>;
type OmsEntry = (NaiveDate, String, String);
type Freshness = (NaiveDate, i64, NaiveDate);

fn cell(row: &Row, i: usize) -> &Value {
    row.get(i).unwrap_or(&Value::Null)
}

/// `progress_of`: lifecycle stage, then the latest milestone date.
fn progress_of(row: &Row, cols: &Cols) -> (i64, NaiveDate) {
    let stage = cols
        .get("Return Status")
        .map_or(0, |c| return_status_rank(&text(cell(row, c))));
    let latest = PROGRESS_DATES
        .iter()
        .filter_map(|h| cols.get(h))
        .filter_map(|c| {
            let v = cell(row, c);
            if is_dt(v) { dt_of(v).map(|t| t.date()) } else { None }
        })
        .max()
        .unwrap_or_else(dmin);
    (stage, latest)
}

fn freshness_of(row: &Row, cols: &Cols) -> Result<Freshness> {
    let created = pdate(cell(row, cols.need("Return Created Date")?)).unwrap_or_else(dmin);
    let (stage, latest) = progress_of(row, cols);
    Ok((created, stage, latest))
}

fn parcel_of(row: &Row, cols: &Cols) -> Result<((String, String), (NaiveDate, i64))> {
    let awb = cols.get("FWD AWB").map_or(String::new(), |c| text(cell(row, c)));
    let sku = text(cell(row, cols.need("SELLER SKU")?));
    let created = pdate(cell(row, cols.need("Return Created Date")?)).unwrap_or_else(dmin);
    Ok(((awb, sku), (created, progress_of(row, cols).0)))
}

/// `make_activity_key`: invoice + SKU, else the first identifier + SKU.
fn activity_key(row: &Row, cols: &Cols) -> Result<(String, String)> {
    let sku = text(cell(row, cols.need("SELLER SKU")?));
    if let Some(c) = cols.get(INVOICE)
        && c < row.len()
        && !text(&row[c]).is_empty()
    {
        return Ok((text(&row[c]), sku));
    }
    for h in IDENTIFIERS {
        let Some(c) = cols.get(h) else { continue };
        if c >= row.len() {
            continue;
        }
        let v = text(&row[c]);
        if !v.is_empty() {
            return Ok((v, sku));
        }
    }
    Ok((String::new(), sku))
}

/// `share_out`: an amount split across rows by weight, to the paisa, the leftover on the last.
fn share_out(amount: f64, weights: &[f64]) -> Vec<f64> {
    if weights.len() == 1 {
        return vec![amount];
    }
    let mut w = weights.to_vec();
    if w.iter().sum::<f64>() <= 0.0 {
        w = vec![1.0; w.len()];
    }
    let total: f64 = w.iter().sum();
    let mut parts: Vec<f64> = w[..w.len() - 1]
        .iter()
        .map(|x| py_round(amount * x / total, 2))
        .collect();
    let sum: f64 = parts.iter().sum();
    parts.push(py_round(amount - sum, 2));
    parts
}

fn grn_order_id(v: &str) -> String {
    let Some(trimmed) = v.strip_prefix(GRN_PREFIX) else {
        return v.to_string();
    };
    match trimmed.rsplit_once('-') {
        Some((head, tail)) if !head.is_empty() && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) => {
            head.to_string()
        }
        _ => trimmed.to_string(),
    }
}

/// The headers of a sheet's first row with their positions (`{header: position for ... if header}`).
fn named(row: &[Value]) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for (i, h) in row.iter().enumerate() {
        if truthy(h) {
            m.insert(pstr(h), i);
        }
    }
    m
}

fn missing_list(names: &[&str]) -> String {
    format!(
        "[{}]",
        names.iter().map(|n| py_repr(&json!(n))).collect::<Vec<_>>().join(", ")
    )
}

/// What the lookups found, keyed as the engine matches them.
#[derive(Default)]
struct Lookups {
    oms_strong: HashMap<String, Vec<OmsEntry>>,
    oms_weak: HashMap<String, Vec<OmsEntry>>,
    oms_paths: Vec<PathBuf>,
    manual_keys: HashSet<String>,
    manual_rows: usize,
    manual_paths: Vec<PathBuf>,
    grn_order: HashMap<String, NaiveDate>,
    grn_tracking: HashMap<String, NaiveDate>,
    grn_paths: Vec<PathBuf>,
    tickets: HashMap<(String, String), Vec<(String, Value)>>,
    ticket_paths: Vec<PathBuf>,
    payments: HashMap<(String, String), f64>,
    payment_paths: Vec<PathBuf>,
    dispatch: HashMap<String, (NaiveDate, Value, String)>,
    dispatch_paths: Vec<PathBuf>,
    credit_notes: HashMap<String, Vec<(Option<NaiveDate>, String)>>,
    credit_note_paths: Vec<PathBuf>,
    pods: HashMap<String, Vec<NaiveDate>>,
    pod_paths: Vec<PathBuf>,
}

impl Engine {
    fn read_oms(&self, l: &mut Lookups) -> Result<()> {
        let paths = self.lookup_sources(OMS_NAME, OMS_HINT, None);
        let mut seen: HashSet<(String, String, String)> = HashSet::new();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            if !book.names.iter().any(|n| n == "Sheet1") {
                bail!("KeyError: 'Worksheet Sheet1 does not exist.'");
            }
            let grid = book.grid("Sheet1")?;
            let mut rows = grid.into_iter();
            let head = rows.next().unwrap_or_default();
            let mut index = HashMap::new();
            for (i, h) in head.iter().enumerate() {
                if truthy(h) {
                    index.insert(pstr(h).trim().to_string(), i);
                }
            }
            let col = |n: &str| {
                index
                    .get(n)
                    .copied()
                    .ok_or_else(|| anyhow!("KeyError: {}", py_repr(&json!(n))))
            };
            for row in rows {
                if row.iter().all(blank) {
                    continue;
                }
                let status = cell(&row, col("Order Status")?).clone();
                if !OMS_RECEIVED.contains(&text(&status).as_str()) {
                    continue;
                }
                let received = pdate(cell(&row, col("Received On")?))
                    .or_else(|| col("DATE").ok().and_then(|c| pdate(cell(&row, c))))
                    .unwrap_or_else(dmin);
                if pdate(cell(&row, col("Received On")?)).is_none() {
                    col("DATE")?;
                }
                let entry: OmsEntry = (
                    received,
                    pstr(&status).trim().to_string(),
                    text(cell(&row, col("Item SkuCode")?)),
                );
                let line = (
                    text(cell(&row, col("Return Log ID")?)),
                    entry.2.clone(),
                    entry.1.clone(),
                );
                if !line.0.is_empty() && seen.contains(&line) {
                    continue;
                }
                seen.insert(line);
                for (_, c) in OMS_STRONG {
                    let key = text(cell(&row, col(c)?));
                    if !key.is_empty() && key != "#N/A" {
                        l.oms_strong.entry(key).or_default().push(entry.clone());
                    }
                }
                for (_, c) in OMS_WEAK {
                    let key = text(cell(&row, col(c)?));
                    if !key.is_empty() && key != "#N/A" {
                        l.oms_weak.entry(key).or_default().push(entry.clone());
                    }
                }
            }
        }
        l.oms_paths = paths;
        Ok(())
    }

    fn read_manual(&self, l: &mut Lookups) -> Result<()> {
        let paths = self.lookup_sources(MANUAL_NAME, MANUAL_HINT, Some(OMS_HINT));
        struct Entry {
            date: NaiveDate,
            refs: Vec<String>,
            key: (String, String),
            received: bool,
        }
        let mut entries = vec![];
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            if !book.names.iter().any(|n| n == "Sheet1") {
                bail!("KeyError: 'Worksheet Sheet1 does not exist.'");
            }
            let grid = book.grid("Sheet1")?;
            for row in grid.into_iter().skip(1) {
                let v: Vec<Value> = (0..7).map(|i| cell(&row, i).clone()).collect();
                let (received_on, ref_id, sku, status, wrong, ticket) = (&v[0], &v[1], &v[2], &v[4], &v[5], &v[6]);
                if [ref_id, sku, status].iter().all(|x| blank(x)) {
                    continue;
                }
                entries.push(Entry {
                    date: pdate(received_on).unwrap_or_else(dmin),
                    refs: [ref_id, wrong, ticket]
                        .iter()
                        .map(|x| text(x))
                        .filter(|t| !t.is_empty())
                        .collect(),
                    key: (text(ref_id), text(sku)),
                    received: ajio_master::is_received(&json!(text(status))),
                });
            }
        }
        let mut latest: Ordered<(String, String), usize> = Ordered::new();
        for (i, e) in entries.iter().enumerate() {
            let better = match latest.get(&e.key) {
                None => true,
                Some(&j) => (e.received, e.date) >= (entries[j].received, entries[j].date),
            };
            if better {
                latest.put(e.key.clone(), i);
            }
        }
        for (_, &i) in latest.iter() {
            if entries[i].received {
                l.manual_keys.extend(entries[i].refs.iter().cloned());
            }
        }
        l.manual_rows = entries.len();
        l.manual_paths = paths;
        Ok(())
    }

    fn read_grn(&self, l: &mut Lookups) -> Result<()> {
        let paths: Vec<PathBuf> = self.waiting_files().into_iter().filter(|p| is_grn(p)).collect();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            let grid = book.first()?;
            let mut rows = grid.into_iter();
            let index = named(&rows.next().unwrap_or_default());
            let order_columns: Vec<usize> = GRN_ORDER_COLUMNS
                .iter()
                .filter_map(|h| index.get(*h).copied())
                .collect();
            let mut missing: Vec<&str> = ["Order Tracking Id", "Voucher Date"]
                .into_iter()
                .filter(|h| !index.contains_key(*h))
                .collect();
            let either = GRN_ORDER_COLUMNS.join(" or ");
            if order_columns.is_empty() {
                missing.push(&either);
            }
            if !missing.is_empty() {
                bail!("{}: GRN columns missing: {}", file_name(p), missing_list(&missing));
            }
            for row in rows {
                if row.iter().all(blank) {
                    continue;
                }
                let mut tracking = text(cell(&row, index["Order Tracking Id"]));
                let mut order = String::new();
                for &c in &order_columns {
                    let cand = text(cell(&row, c));
                    if cand.starts_with(GRN_PREFIX) {
                        order = grn_order_id(&cand);
                        break;
                    }
                }
                if tracking == "-" {
                    tracking.clear();
                }
                if order.is_empty() && tracking.is_empty() {
                    continue;
                }
                let booked = pdate(cell(&row, index["Voucher Date"])).unwrap_or_else(dmin);
                if !order.is_empty() {
                    let e = l.grn_order.entry(order).or_insert(dmin());
                    *e = (*e).max(booked);
                }
                if !tracking.is_empty() {
                    let e = l.grn_tracking.entry(tracking).or_insert(dmin());
                    *e = (*e).max(booked);
                }
            }
        }
        l.grn_paths = paths;
        Ok(())
    }

    fn read_pods(&self, l: &mut Lookups) -> Result<()> {
        let paths: Vec<PathBuf> = self.waiting_files().into_iter().filter(|p| is_pod(p)).collect();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            let grid = book.first()?;
            let mut rows = grid.into_iter();
            let headers: Vec<String> = rows
                .next()
                .unwrap_or_default()
                .iter()
                .map(|h| {
                    if truthy(h) {
                        pstr(h).trim().to_uppercase()
                    } else {
                        String::new()
                    }
                })
                .collect();
            let missing: Vec<&str> = ["AWB", "DATE", "AWB STATUS"]
                .into_iter()
                .filter(|f| !headers.iter().any(|h| h == f))
                .collect();
            if !missing.is_empty() {
                bail!("{}: POD columns missing: {}", file_name(p), missing_list(&missing));
            }
            let pos = |f: &str| headers.iter().position(|h| h == f).unwrap_or(0);
            let (awb, day, status) = (pos("AWB"), pos("DATE"), pos("AWB STATUS"));
            for row in rows {
                if row.is_empty()
                    || !POD_DELIVERED.contains(&text(cell(&row, status)).as_str())
                    || text(cell(&row, awb)).is_empty()
                {
                    continue;
                }
                l.pods
                    .entry(text(cell(&row, awb)))
                    .or_default()
                    .push(pdate(cell(&row, day)).unwrap_or_else(dmin));
            }
        }
        l.pod_paths = paths;
        Ok(())
    }

    fn read_dispatch(&self, l: &mut Lookups) -> Result<()> {
        let paths: Vec<PathBuf> = self.waiting_files().into_iter().filter(|p| is_dispatch(p)).collect();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            let grid = book.first()?;
            let mut rows = grid.into_iter();
            let index = named(&rows.next().unwrap_or_default());
            let missing: Vec<&str> = DISPATCH_FIELDS
                .into_iter()
                .filter(|f| !index.contains_key(*f))
                .collect();
            if !missing.is_empty() {
                bail!("{}: dispatch columns missing: {}", file_name(p), missing_list(&missing));
            }
            for row in rows {
                if row.iter().all(blank) {
                    continue;
                }
                if !text(cell(&row, index["Order Portal Name"])).contains("AJIO") {
                    continue;
                }
                let tracking = text(cell(&row, index["Order ID"]));
                if tracking.is_empty() {
                    continue;
                }
                let entry = (
                    pdate(cell(&row, index["Voucher Date"])).unwrap_or_else(dmin),
                    cell(&row, index["Voucher No."]).clone(),
                    text(cell(&row, index["SKU Code"])),
                );
                if l.dispatch.get(&tracking).is_none_or(|c| entry.0 >= c.0) {
                    l.dispatch.insert(tracking, entry);
                }
            }
        }
        l.dispatch_paths = paths;
        Ok(())
    }

    fn read_payments(&self, l: &mut Lookups) -> Result<()> {
        let paths: Vec<PathBuf> = self.waiting_files().into_iter().filter(|p| is_payment(p)).collect();
        let mut seen: HashSet<(String, String, String)> = HashSet::new();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            let first = book.names.first().cloned().unwrap_or_default();
            let records = sheet_records(&mut book, &first)?.unwrap_or_default();
            if records.is_empty() {
                continue;
            }
            let wanted = ["DT", "AMOUNT", "DOCNO", "CLEARINGDOCUMENTDATE", "REFERENCE", "PONO"];
            let missing: Vec<&str> = wanted
                .into_iter()
                .filter(|f| !records[0].contains_key(&field_name(f)))
                .collect();
            if !missing.is_empty() {
                bail!("{}: payment columns missing: {}", file_name(p), missing_list(&missing));
            }
            for r in &records {
                let doc_type = text(rget(r, "DT"));
                let Some(amount) = num(rget(r, "AMOUNT")) else { continue };
                for (column, kind, field, _, _) in PAYMENT_LINKS {
                    let key = text(rget(r, field));
                    if doc_type != kind || key.is_empty() {
                        continue;
                    }
                    let slot = (column.to_string(), key.clone());
                    if column == "G4 PAYMENT" && text(rget(r, "CLEARINGDOCUMENTDATE")).is_empty() {
                        l.payments.entry(slot).or_insert(0.0);
                        continue;
                    }
                    let document = (doc_type.clone(), text(rget(r, "DOCNO")), key);
                    if seen.contains(&document) {
                        continue;
                    }
                    seen.insert(document);
                    let signed = if column == "G4 PAYMENT" { -amount } else { amount };
                    let now = l.payments.get(&slot).copied().unwrap_or(0.0);
                    l.payments.insert(slot, py_round(now + signed, 2));
                }
            }
        }
        l.payment_paths = paths;
        Ok(())
    }

    fn read_credit_notes(&self, l: &mut Lookups) -> Result<()> {
        let paths: Vec<PathBuf> = self.waiting_files().into_iter().filter(|p| is_credit_note(p)).collect();
        let mut seen: HashSet<(String, Option<NaiveDate>, String)> = HashSet::new();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            let first = book.names.first().cloned().unwrap_or_default();
            for r in sheet_records(&mut book, &first)?.unwrap_or_default() {
                let invoice = text(rget(&r, "INVOICE_NUMBER"));
                let remark = text(rget(&r, "REMARKS"));
                let received = pdate(rget(&r, "RECEIVING_DATE"));
                let k = (invoice.clone(), received, remark.clone());
                if invoice.is_empty() || seen.contains(&k) {
                    continue;
                }
                seen.insert(k);
                l.credit_notes.entry(invoice).or_default().push((received, remark));
            }
        }
        l.credit_note_paths = paths;
        Ok(())
    }

    fn read_tickets(&self, l: &mut Lookups) -> Result<()> {
        let paths: Vec<PathBuf> = self.waiting_files().into_iter().filter(|p| is_ticket(p)).collect();
        let mut latest: HashMap<(String, String), LatestTicket> = HashMap::new();
        for p in &paths {
            let mut book = Book::open(&self.at(p))?;
            let tickets = match sheet_records(&mut book, "Tickets")? {
                Some(t) => Some(t),
                None => {
                    let first = book.names.first().cloned().unwrap_or_default();
                    sheet_records(&mut book, &first)?
                }
            };
            let comments = sheet_records(&mut book, "Comments")?;
            let Some(tickets) = tickets.filter(|t| !t.is_empty()) else {
                continue;
            };
            let mut wanted: Vec<&str> = TICKET_FIELDS.iter().map(|(_, f)| *f).collect();
            wanted.extend(["forwardInvoiceNumber", "skuId", "createdDate"]);
            if comments.is_none() {
                wanted.extend(LAST_COMMENT_FIELDS);
            }
            let missing: Vec<&str> = wanted
                .into_iter()
                .filter(|f| !tickets[0].contains_key(&field_name(f)))
                .collect();
            if !missing.is_empty() {
                bail!("{}: ticket columns missing: {}", file_name(p), missing_list(&missing));
            }
            let conversation = comments.as_ref().map(|c| latest_comments(c)).unwrap_or_default();
            for r in &tickets {
                let ticket_id = text(rget(r, "ticketId"));
                let invoice = text(rget(r, "forwardInvoiceNumber"));
                let sku = text(rget(r, "skuId"));
                if ticket_id.is_empty() || invoice.is_empty() || sku.is_empty() {
                    continue;
                }
                let mut entry: Vec<(String, Value)> = TICKET_FIELDS
                    .iter()
                    .map(|(m, f)| ((*m).to_string(), rget(r, f).clone()))
                    .collect();
                entry[0].1 = ticket_id_value(&ticket_id);
                if let Some(t) = as_timestamp(&entry[3].1) {
                    entry[3].1 = dt_value(&t);
                }
                let mut comments_of: Vec<(String, Value)> =
                    COMMENTS.iter().map(|h| ((*h).to_string(), Value::Null)).collect();
                if comments.is_some() {
                    if let Some(c) = conversation.get(&ticket_id) {
                        comments_of = c.clone();
                    }
                } else {
                    let body = rget(r, "lastCommentText").clone();
                    if !body.is_null() {
                        let seller = text(rget(r, "lastCommentType")) == "SELLER";
                        let when = as_timestamp(rget(r, "lastCommentAt")).map_or(Value::Null, |t| dt_value(&t));
                        split_comment(&mut comments_of, seller, body, rget(r, "lastCommentBy").clone(), when);
                    }
                }
                entry.extend(comments_of);
                let created = rget(r, "createdDate");
                let rank = (
                    if truthy(created) { pstr(created) } else { String::new() },
                    ticket_id.clone(),
                );
                let key = (invoice, sku);
                if latest.get(&key).is_none_or(|c| rank >= c.0) {
                    latest.insert(key, (rank, entry));
                }
            }
        }
        l.tickets = latest.into_iter().map(|(k, (_, e))| (k, e)).collect();
        l.ticket_paths = paths;
        Ok(())
    }
}

fn split_comment(entry: &mut [(String, Value)], seller: bool, body: Value, author: Value, when: Value) {
    let set = |entry: &mut [(String, Value)], h: &str, v: Value| {
        if let Some(slot) = entry.iter_mut().find(|(k, _)| k == h) {
            slot.1 = v;
        }
    };
    if seller {
        set(entry, SELLER_COMMENT[0], body);
        set(entry, SELLER_COMMENT[1], when);
    } else {
        set(entry, SUPPORT_REPLY[0], body);
        set(entry, SUPPORT_REPLY[1], author);
        set(entry, SUPPORT_REPLY[2], when);
    }
}

/// `latest_comments`: {ticket id: comment columns}, the newest comment of each side.
fn latest_comments(comments: &[Rec]) -> HashMap<String, Vec<(String, Value)>> {
    type Rank = (NaiveDateTime, f64);
    let mut newest: Ordered<(String, bool), (Rank, Value, Value, Value)> = Ordered::new();
    for r in comments {
        let ticket = text(rget(r, "ticketId"));
        let body = rget(r, "content").clone();
        if ticket.is_empty() || body.is_null() {
            continue;
        }
        let seller = text(rget(r, "side")) == "SELLER";
        let when = as_timestamp(rget(r, "createdAt"));
        let rank: Rank = (when.unwrap_or(NaiveDateTime::MIN), num(rget(r, "seq")).unwrap_or(0.0));
        let slot = (ticket, seller);
        let better = newest
            .get(&slot)
            .is_none_or(|n| rank.0 > n.0.0 || (rank.0 == n.0.0 && rank.1 >= n.0.1));
        if better {
            let author = rget(r, "authorName").clone();
            newest.put(slot, (rank, body, author, when.map_or(Value::Null, |t| dt_value(&t))));
        }
    }
    let mut out: HashMap<String, Vec<(String, Value)>> = HashMap::new();
    for ((ticket, seller), (_, body, author, when)) in newest.iter() {
        let entry = out
            .entry(ticket.clone())
            .or_insert_with(|| COMMENTS.iter().map(|h| ((*h).to_string(), Value::Null)).collect());
        split_comment(entry, *seller, body.clone(), author.clone(), when.clone());
    }
    out
}

// ------------------------------------------------------------------ the master and the reports

/// `first_sheet`: RETURN DELIVERED, the old Sheet1, else the first.
fn first_sheet(names: &[String]) -> String {
    for n in [SHEET, LEGACY_SHEET] {
        if names.iter().any(|x| x == n) {
            return n.to_string();
        }
    }
    names.first().cloned().unwrap_or_default()
}

fn has_date_word(h: &Value) -> bool {
    pstr(h).to_lowercase().contains("date")
}

/// What `ingest_input` counted.
#[derive(Default)]
struct Ingested {
    added: i64,
    updated: i64,
    replaced: i64,
    unchanged: i64,
    older: i64,
    superseded: i64,
    files: Vec<PathBuf>,
}

impl Engine {
    /// `read_master`: the report rows, every date column's dates parsed.
    fn read_master(&self) -> Result<(Vec<Value>, Vec<Row>)> {
        let mut book = Book::open(&self.at(Path::new(MASTER)))?;
        let first = first_sheet(&book.names);
        let grid = book.grid(&first)?;
        let mut stream = grid.into_iter();
        let first_row = stream.next().ok_or_else(|| anyhow!("StopIteration"))?;
        let named_at: Vec<usize> = (0..first_row.len()).filter(|&i| !first_row[i].is_null()).collect();
        let headers: Vec<Value> = named_at.iter().map(|&i| first_row[i].clone()).collect();
        let date_columns: Vec<usize> = (0..headers.len()).filter(|&i| has_date_word(&headers[i])).collect();
        let mut rows = vec![];
        let take = |row: Row, rows: &mut Vec<Row>| {
            if row.iter().all(blank) {
                return;
            }
            let mut row = row;
            for &p in &date_columns {
                if let Some(d) = pdate(&row[p]) {
                    row[p] = day_value(&d);
                }
            }
            rows.push(row);
        };
        for values in stream {
            take(named_at.iter().map(|&i| cell(&values, i).clone()).collect(), &mut rows);
        }
        if book.names.iter().any(|n| n == TRANSIT_SHEET) && (first == SHEET || first == LEGACY_SHEET) {
            let grid = book.grid(TRANSIT_SHEET)?;
            let mut stream = grid.into_iter();
            let theirs = stream.next().unwrap_or_default();
            let mut at: HashMap<String, usize> = HashMap::new();
            for (i, h) in theirs.iter().enumerate() {
                if !h.is_null() {
                    at.insert(hkey(h), i);
                }
            }
            let order: Vec<Option<usize>> = headers.iter().map(|h| at.get(&hkey(h)).copied()).collect();
            for values in stream {
                let row: Row = if order.is_empty() {
                    vec![]
                } else {
                    order
                        .iter()
                        .map(|o| o.map_or(Value::Null, |i| cell(&values, i).clone()))
                        .collect()
                };
                take(row, &mut rows);
            }
        }
        Ok((headers, rows))
    }

    /// `ingest_input`: every report waiting in input/ folded into the master rows.
    fn ingest_input(&mut self, headers: &[Value], rows: &mut Vec<Row>) -> Result<Ingested> {
        let mut files = self.input_files()?;
        let mut out = Ingested::default();
        if files.is_empty() {
            return Ok(out);
        }
        let times: HashMap<PathBuf, f64> = files.iter().map(|p| (p.clone(), mtime_of(&self.at(p)))).collect();
        files.sort_by(|a, b| times[a].partial_cmp(&times[b]).unwrap_or(std::cmp::Ordering::Equal));

        let cols = Cols::of(headers);
        let mut seen: HashMap<(String, String), usize> = HashMap::new();
        let mut parcels: HashMap<(String, String), (NaiveDate, i64)> = HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            seen.entry(activity_key(row, &cols)?).or_insert(i);
            let (parcel, fresh) = parcel_of(row, &cols)?;
            if !parcel.0.is_empty() {
                let cur = parcels.get(&parcel).copied().unwrap_or(fresh);
                parcels.insert(parcel, cur.max(fresh));
            }
        }
        let stamp_row = |row: &mut Row, stamp: &Value, cols: &Cols| -> Result<()> {
            row[cols.need(IMPORTED)?] = stamp.clone();
            for h in BLANK_ON_IMPORT {
                if let Some(c) = cols.get(h) {
                    row[c] = Value::Null;
                }
            }
            Ok(())
        };

        // pass 1: the best line per activity across every file
        type Candidate = (Row, Vec<usize>, HashSet<usize>);
        let mut candidates: Ordered<(String, String), Candidate> = Ordered::new();
        for p in &files {
            let mut book = Book::open(&self.at(p))?;
            let grid = book.first()?;
            let mut stream = grid.into_iter();
            let source_row = stream.next().unwrap_or_default();
            let source_at: Vec<usize> = (0..source_row.len()).filter(|&i| !source_row[i].is_null()).collect();
            let source_headers: Vec<Value> = source_at.iter().map(|&i| source_row[i].clone()).collect();
            let unknown: Vec<Value> = source_headers.iter().filter(|h| !cols.has(h)).cloned().collect();
            if !unknown.is_empty() {
                bail!(
                    "{}: columns not in the master: [{}]",
                    file_name(p),
                    unknown.iter().map(py_repr).collect::<Vec<_>>().join(", ")
                );
            }
            let targets: Vec<usize> = source_headers.iter().filter_map(|h| cols.of_value(h)).collect();
            let date_targets: HashSet<usize> = source_headers
                .iter()
                .filter(|h| has_date_word(h))
                .filter_map(|h| cols.of_value(h))
                .collect();
            for values in stream {
                let values: Row = source_at.iter().map(|&i| cell(&values, i).clone()).collect();
                if values.iter().all(blank) {
                    continue;
                }
                let mut fresh: Row = vec![Value::Null; headers.len()];
                for (&t, v) in targets.iter().zip(values) {
                    fresh[t] = if date_targets.contains(&t) {
                        pdate(&v).map_or(v, |d| day_value(&d))
                    } else {
                        v
                    };
                }
                if let Some(when) = pdate(&fresh[cols.need("Return Created Date")?]) {
                    let account = text(&fresh[cols.need(ACCOUNT)?]);
                    let at = match self.file_stats.iter().position(|(q, _)| q == p) {
                        Some(i) => i,
                        None => {
                            self.file_stats.push((p.clone(), vec![]));
                            self.file_stats.len() - 1
                        }
                    };
                    let stats = &mut self.file_stats[at].1;
                    match stats.iter_mut().find(|(a, _)| *a == account) {
                        Some((_, e)) => *e = (e.0.min(when), e.1.max(when), e.2 + 1),
                        None => stats.push((account, (when, when, 1))),
                    }
                }
                let key = activity_key(&fresh, &cols)?;
                let better = match candidates.get(&key) {
                    None => true,
                    Some(best) => freshness_of(&fresh, &cols)? >= freshness_of(&best.0, &cols)?,
                };
                if better {
                    candidates.put(key, (fresh, targets.clone(), date_targets.clone()));
                }
            }
        }

        // pass 2: merge those lines into the master
        let stamp = day_value(&self.today);
        let order_column = cols.need(RETURN_ORDER);
        for (key, (fresh, targets, date_targets)) in candidates.iter() {
            let Some(&current) = seen.get(key) else {
                let (parcel, fresh_rank) = parcel_of(fresh, &cols)?;
                if !parcel.0.is_empty() && parcels.get(&parcel).is_some_and(|&p| p >= fresh_rank) {
                    out.superseded += 1;
                    continue;
                }
                let mut row = fresh.clone();
                stamp_row(&mut row, &stamp, &cols)?;
                rows.push(row);
                seen.insert(key.clone(), rows.len() - 1);
                if !parcel.0.is_empty() {
                    parcels.insert(parcel, fresh_rank);
                }
                out.added += 1;
                continue;
            };
            if freshness_of(fresh, &cols)? < freshness_of(&rows[current], &cols)? {
                out.older += 1;
                continue;
            }
            let order_column = *order_column.as_ref().map_err(|e| anyhow!("{e}"))?;
            if text(&fresh[order_column]) != text(&rows[current][order_column]) {
                let gaps: HashSet<usize> = EXPORT_GAPS.iter().filter_map(|h| cols.get(h)).collect();
                for &t in targets {
                    if gaps.contains(&t) && blank(&fresh[t]) {
                        continue;
                    }
                    rows[current][t] = fresh[t].clone();
                }
                stamp_row(&mut rows[current], &stamp, &cols)?;
                out.replaced += 1;
                continue;
            }
            let changes: Vec<usize> = targets
                .iter()
                .copied()
                .filter(|&t| !blank(&fresh[t]) && !same(&fresh[t], &rows[current][t], date_targets.contains(&t)))
                .collect();
            if changes.is_empty() {
                out.unchanged += 1;
                continue;
            }
            for t in changes {
                rows[current][t] = fresh[t].clone();
            }
            out.updated += 1;
        }
        out.files = files;
        Ok(out)
    }
}

/// `normalize_numbers`: the measure columns as real numbers.
fn normalize_numbers(headers: &[Value], rows: &mut [Row]) -> i64 {
    let columns: Vec<usize> = (0..headers.len())
        .filter(|&i| headers[i].as_str().is_some_and(|h| NUMERIC.contains(&h)))
        .collect();
    let mut fixed = 0;
    for row in rows.iter_mut() {
        for &c in &columns {
            if !row[c].is_string() {
                continue;
            }
            let Some(n) = num(&row[c]) else { continue };
            row[c] = if n.fract() == 0.0 && n.abs() < 9.2e18 {
                json!(n as i64)
            } else {
                fnum(n)
            };
            fixed += 1;
        }
    }
    fixed
}

/// `collapse_by_awb`: one forward parcel, one article, one row. (rows kept, dropped, notes rescued)
fn collapse_by_awb(rows: Vec<Row>, cols: &Cols) -> (Vec<Row>, i64, i64) {
    let (Some(awb), Some(sku)) = (cols.get("FWD AWB"), cols.get("SELLER SKU")) else {
        return (rows, 0, 0);
    };
    let created = cols.get("Return Created Date");
    let status = cols.get("Return Status");
    let hand: Vec<usize> = HAND_KEPT.iter().filter_map(|h| cols.get(h)).collect();
    let mut groups: Ordered<(String, String), Vec<usize>> = Ordered::new();
    for (i, row) in rows.iter().enumerate() {
        let a = text(cell(row, awb));
        let key = if a.is_empty() {
            (String::new(), format!("#{i}"))
        } else {
            (a, text(cell(row, sku)))
        };
        match groups.get_mut(&key) {
            Some(g) => g.push(i),
            None => groups.put(key, vec![i]),
        }
    }
    let ranks: Vec<(NaiveDate, i64, usize)> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let c = created.and_then(|c| pdate(cell(row, c))).unwrap_or_else(dmin);
            let s = status.map_or(0, |c| return_status_rank(&text(cell(row, c))));
            (c, s, i)
        })
        .collect();
    let fresh = |i: usize| ranks[i];
    let mut kept = vec![];
    let (mut removed, mut rescued) = (0, 0);
    let mut rows = rows;
    let groups: Vec<Vec<usize>> = groups.iter().map(|(_, g)| g.clone()).collect();
    for g in groups {
        let winner = g.iter().copied().max_by_key(|&i| fresh(i)).unwrap_or(g[0]);
        if g.len() > 1 {
            for &c in &hand {
                if !HAND_EMPTY.contains(&text(cell(&rows[winner], c)).as_str()) {
                    continue;
                }
                for &i in &g {
                    if i != winner && !HAND_EMPTY.contains(&text(cell(&rows[i], c)).as_str()) {
                        rows[winner][c] = rows[i][c].clone();
                        rescued += 1;
                        break;
                    }
                }
            }
        }
        kept.push(winner);
        removed += g.len() as i64 - 1;
    }
    let out = kept.into_iter().map(|i| std::mem::take(&mut rows[i])).collect();
    (out, removed, rescued)
}

// ------------------------------------------------------------------ main()

/// One line of the INPUT LOG: account, first, last, rows, period from, period to, file, read on.
/// One account's span in a returns report: (account, (first created, last created, rows)).
type AccountSpan = (String, (NaiveDate, NaiveDate, i64));
/// A ticket line kept as the newest of its (invoice, SKU): (its created and id, its fields).
type LatestTicket = ((String, String), Vec<(String, Value)>);
#[derive(Clone, Debug)]

struct LogEntry {
    account: Value,
    first: NaiveDate,
    last: NaiveDate,
    rows: Value,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    file: Value,
    read: Option<NaiveDate>,
}

/// Python's order of two cell values of one kind (text by text, numbers by number).
fn value_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x.as_f64().partial_cmp(&y.as_f64()).unwrap_or(std::cmp::Ordering::Equal)
        }
        _ => pstr(a).cmp(&pstr(b)),
    }
}

/// Everything `main` worked out, ready to write.
struct Built {
    final_headers: Vec<Value>,
    records: Vec<Row>,
    out: Cols,
    log: Vec<LogEntry>,
    files: Vec<PathBuf>,
    lines: Vec<String>,
}

fn opt_day(d: NaiveDate) -> Value {
    if d == dmin() { Value::Null } else { day_value(&d) }
}

impl Engine {
    /// `main`: the whole build. The printed log is in `self.log`.
    pub fn run(&mut self) -> Result<()> {
        self.say("INPUT FILES");
        self.organize_inputs()?;
        let built = self.build()?;
        self.write(&built.final_headers, &built.records, &built.out, &built.log)?;
        self.say("INPUT CLEANUP");
        for p in &built.files {
            let at = self.at(p);
            if at.exists() {
                std::fs::remove_file(&at)?;
                let rel = rel_text(p.strip_prefix(INPUT_DIR).unwrap_or(p));
                self.say(&format!("  {rel}  used - deleted"));
            }
        }
        self.say(&format!(
            "  {} report(s) deleted; tickets, payment, GRN and dispatch stay",
            built.files.len()
        ));
        for line in built.lines {
            self.say(&line);
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn build(&mut self) -> Result<Built> {
        let (mut headers, mut master_rows) = self.read_master()?;
        if !headers.iter().any(|h| h.as_str() == Some(IMPORTED)) {
            headers.push(json!(IMPORTED));
        }
        let width = headers.len();
        for row in &mut master_rows {
            if row.len() < width {
                row.resize(width, Value::Null);
            }
        }
        let ing = self.ingest_input(&headers, &mut master_rows)?;
        let numbers_fixed = normalize_numbers(&headers, &mut master_rows);

        let index = Cols::of(&headers);
        let identifier_columns: Vec<usize> = IDENTIFIERS.iter().filter_map(|h| index.get(h)).collect();
        let imported_column = index.get(IMPORTED);
        let is_imported = |row: &Row| imported_column.is_some_and(|c| c < row.len() && !blank(&row[c]));

        let mut l = Lookups::default();
        self.read_oms(&mut l)?;
        let shared = PathBuf::from(format!("{SHARED}/{OMS_NAME}"));
        if !l.oms_paths.contains(&shared) {
            self.say("WARNING: shared drive unreachable, OMS Guru read from input copies only");
        }
        self.read_manual(&mut l)?;
        self.read_grn(&mut l)?;
        self.read_tickets(&mut l)?;
        self.read_payments(&mut l)?;
        self.read_dispatch(&mut l)?;
        self.read_credit_notes(&mut l)?;
        self.read_pods(&mut l)?;

        let oms_lookup = |row: &Row, since: Option<NaiveDate>| -> Result<Option<(String, Option<NaiveDate>, String)>> {
            let usable = |entries: &[OmsEntry]| -> Vec<OmsEntry> {
                entries
                    .iter()
                    .filter(|e| since.is_none_or(|s| e.0 == dmin() || e.0 >= s))
                    .cloned()
                    .collect()
            };
            let mut candidates: Vec<OmsEntry> = vec![];
            let mut tier = "AWB";
            for (h, _) in OMS_STRONG {
                let key = text(cell(row, index.need(h)?));
                if !key.is_empty() {
                    candidates.extend(usable(l.oms_strong.get(&key).map_or(&[][..], |v| &v[..])));
                }
            }
            if candidates.is_empty() {
                tier = "ORDER/INVOICE";
                for (h, _) in OMS_WEAK {
                    let key = text(cell(row, index.need(h)?));
                    if !key.is_empty() {
                        candidates.extend(usable(l.oms_weak.get(&key).map_or(&[][..], |v| &v[..])));
                    }
                }
            }
            if candidates.is_empty() {
                return Ok(None);
            }
            let wanted = text(cell(row, index.need("SELLER SKU")?));
            let confirmed: Vec<OmsEntry> = candidates
                .iter()
                .filter(|e| ajio_master::same_sku(&wanted, &e.2))
                .cloned()
                .collect();
            let tier = if confirmed.is_empty() {
                tier.to_string()
            } else {
                format!("{tier} + SKU")
            };
            let pool = if confirmed.is_empty() { &candidates } else { &confirmed };
            let mut best = &pool[0];
            for e in pool {
                if e.0 > best.0 {
                    best = e;
                }
            }
            let when = (best.0 != dmin()).then_some(best.0);
            Ok(Some((best.1.clone(), when, tier)))
        };

        // one row per activity: the latest return, hand-typed columns kept
        type Rank = (NaiveDate, i64, i64, NaiveDate, usize, usize);
        let mut ranks: Vec<Rank> = Vec::with_capacity(master_rows.len());
        for (position, row) in master_rows.iter().enumerate() {
            let stage = return_status_rank(&text(cell(row, index.need("Return Status")?)));
            let oms = if is_imported(row) {
                0
            } else {
                let status = match oms_lookup(row, None)? {
                    Some((s, _, _)) => json!(s),
                    None => index
                        .get("OMSGURU STATUS")
                        .map_or(Value::Null, |c| cell(row, c).clone()),
                };
                oms_status_rank(&text(&status))
            };
            let (_, latest) = progress_of(row, &index);
            let filled = row.iter().filter(|v| !blank(v)).count();
            let created = pdate(cell(row, index.need("Return Created Date")?)).unwrap_or_else(dmin);
            ranks.push((created, stage, oms, latest, filled, position));
        }
        let mut groups: Ordered<(String, String), Vec<usize>> = Ordered::new();
        for (i, row) in master_rows.iter().enumerate() {
            let key = activity_key(row, &index)?;
            match groups.get_mut(&key) {
                Some(g) => g.push(i),
                None => groups.put(key, vec![i]),
            }
        }
        let hand: Vec<usize> = HAND_KEPT.iter().filter_map(|h| index.get(h)).collect();
        let mut kept_at = vec![];
        let mut duplicates_removed = 0i64;
        let group_list: Vec<Vec<usize>> = groups.iter().map(|(_, g)| g.clone()).collect();
        for g in group_list {
            let mut entries = g.clone();
            entries.sort_by_key(|&i| ranks[i]);
            let winner = entries[entries.len() - 1];
            for &c in &hand {
                if !HAND_EMPTY.contains(&text(cell(&master_rows[winner], c)).as_str()) {
                    continue;
                }
                for &i in entries[..entries.len() - 1].iter().rev() {
                    if !HAND_EMPTY.contains(&text(cell(&master_rows[i], c)).as_str()) {
                        master_rows[winner][c] = master_rows[i][c].clone();
                        break;
                    }
                }
            }
            kept_at.push(winner);
            duplicates_removed += entries.len() as i64 - 1;
        }
        let rows_in = master_rows.len();
        let kept: Vec<Row> = kept_at.iter().map(|&i| master_rows[i].clone()).collect();
        let (kept, awb_removed, notes_rescued) = collapse_by_awb(kept, &index);

        let mut final_headers = headers.clone();
        for h in DERIVED
            .iter()
            .chain(TICKET_HEADERS.iter())
            .chain(DISPATCH_HEADERS.iter())
        {
            if !headers.iter().any(|x| x.as_str() == Some(h)) {
                final_headers.push(json!(h));
            }
        }
        let out = Cols::of(&final_headers);
        let at = |h: &str| out.need(h);

        let order_column = index.get(GRN_ORDER);
        let tracking_columns: Vec<usize> = GRN_TRACKING.iter().filter_map(|h| index.get(h)).collect();
        let order_of = |row: &Row| order_column.map_or(String::new(), |c| text(cell(row, c)));
        let group_key = |row: &Row, position: usize| {
            let o = order_of(row);
            if o.is_empty() {
                format!("#{position}")
            } else {
                format!("O{o}")
            }
        };
        let mut grn_confirmed: HashMap<String, NaiveDate> = HashMap::new();
        for (position, row) in kept.iter().enumerate() {
            let order = order_of(row);
            let mut hits = vec![];
            if let Some(&d) = l.grn_order.get(&order) {
                hits.push(d);
            }
            for &c in &tracking_columns {
                if let Some(&d) = l.grn_tracking.get(&text(cell(row, c))) {
                    hits.push(d);
                }
            }
            let Some(&when) = hits.iter().max() else { continue };
            let e = grn_confirmed.entry(group_key(row, position)).or_insert(dmin());
            *e = (*e).max(when);
        }

        let (mut oms_matched, mut confirmed_by_sku, mut oms_carried, mut manual_matched) = (0i64, 0i64, 0i64, 0i64);
        let (mut imported_checked, mut grn_matched, mut pod_matched) = (0i64, 0i64, 0i64);
        let pod_column = index.get(POD_TRACKING);
        let mut records: Vec<Row> = vec![];
        for (position, row) in kept.iter().enumerate() {
            let mut record = row.clone();
            record.resize(final_headers.len().max(row.len()), Value::Null);
            if let Some(&when) = grn_confirmed.get(&group_key(row, position)) {
                grn_matched += 1;
                record[at("OMSGURU STATUS")?] = json!(GRN_RECEIVED);
                record[at("OMS RECEIVED DATE")?] = opt_day(when);
                record[at("MANUAL RETURN STATUS")?] = Value::Null;
                records.push(record);
                continue;
            }
            let mut since = None;
            if is_imported(row) {
                imported_checked += 1;
                since = pdate(cell(row, index.need("Return Created Date")?));
            }
            match oms_lookup(row, since)? {
                Some((status, received, tier)) => {
                    oms_matched += 1;
                    confirmed_by_sku += i64::from(tier.contains("SKU"));
                    record[at("OMSGURU STATUS")?] = json!(status);
                    record[at("OMS RECEIVED DATE")?] = received.map_or(Value::Null, |d| day_value(&d));
                }
                None => {
                    if !blank(&record[at("OMSGURU STATUS")?]) {
                        oms_carried += 1;
                    }
                }
            }
            if identifier_columns.iter().any(|&c| {
                let t = text(cell(row, c));
                !t.is_empty() && l.manual_keys.contains(&t)
            }) {
                manual_matched += 1;
                record[at("MANUAL RETURN STATUS")?] = json!(RECEIVED);
            }
            let oms_now = text(&record[at("OMSGURU STATUS")?]);
            if let Some(pc) = pod_column
                && !oms_now.contains("RECEIVED")
                && text(&record[at("MANUAL RETURN STATUS")?]) != RECEIVED.to_uppercase()
            {
                let created = pdate(cell(row, index.need("Return Created Date")?)).unwrap_or_else(dmin);
                let days: Vec<NaiveDate> = l
                    .pods
                    .get(&text(cell(row, pc)))
                    .map(|v| v.iter().copied().filter(|&d| d == dmin() || d >= created).collect())
                    .unwrap_or_default();
                if let Some(&last) = days.iter().max() {
                    pod_matched += 1;
                    record[at("OMSGURU STATUS")?] = json!(POD_RECEIVED);
                    record[at("OMS RECEIVED DATE")?] = opt_day(last);
                }
            }
            records.push(record);
        }

        // the ticket export overwrites the lines it knows
        let mut tickets_matched = 0i64;
        for record in &mut records {
            let key = (text(&record[at(INVOICE)?]), text(&record[at("SELLER SKU")?]));
            let Some(ticket) = l.tickets.get(&key) else { continue };
            tickets_matched += 1;
            for h in TICKET_HEADERS {
                let v = ticket
                    .iter()
                    .find(|(k, _)| k == h)
                    .map_or(Value::Null, |(_, v)| v.clone());
                record[at(h)?] = v;
            }
        }

        // the dispatch register, on the forward AWB
        let (mut dispatch_matched, mut dispatch_other_sku) = (0i64, 0i64);
        if let Some(fwd) = out.get(DISPATCH_TRACKING) {
            for record in &mut records {
                let Some((day, voucher, sku)) = l.dispatch.get(&text(&record[fwd])) else {
                    continue;
                };
                dispatch_matched += 1;
                dispatch_other_sku += i64::from(!ajio_master::same_sku(&text(&record[at("SELLER SKU")?]), sku));
                record[at(DISPATCH_DATE)?] = opt_day(*day);
                record[at(DISPATCH_VOUCHER)?] = voucher.clone();
            }
        }

        // G4 and IC from the ledger, shared across the rows one document covers
        let mut filled: HashMap<&str, i64> = HashMap::new();
        let mut shared_keys: HashMap<&str, i64> = HashMap::new();
        for (column, _, _, master_header, weight_headers) in PAYMENT_LINKS {
            let mc = at(master_header)?;
            let target = at(column)?;
            let mut groups: Ordered<String, Vec<usize>> = Ordered::new();
            for (i, record) in records.iter().enumerate() {
                let key = text(&record[mc]);
                if l.payments.contains_key(&(column.to_string(), key.clone())) {
                    match groups.get_mut(&key) {
                        Some(g) => g.push(i),
                        None => groups.put(key, vec![i]),
                    }
                }
            }
            let weight_cols: Vec<usize> = weight_headers.iter().map(|h| at(h)).collect::<Result<_>>()?;
            for (key, group) in groups.iter() {
                let amount = l.payments[&(column.to_string(), key.clone())];
                if column == "G4 PAYMENT" && amount == 0.0 {
                    for &i in group {
                        records[i][target] = Value::Null;
                    }
                    continue;
                }
                let weights: Vec<f64> = group
                    .iter()
                    .map(|&i| {
                        weight_cols
                            .iter()
                            .find_map(|&c| num(&records[i][c]).filter(|v| *v != 0.0).map(f64::abs))
                            .unwrap_or(0.0)
                    })
                    .collect();
                for (&i, share) in group.iter().zip(share_out(amount, &weights)) {
                    records[i][target] = fnum(share);
                }
                *filled.entry(column).or_default() += group.len() as i64;
                *shared_keys.entry(column).or_default() += i64::from(group.len() > 1);
            }
        }

        // the Credit Note Report, where the returns report has no credit note status yet
        let (mut credit_accepted, mut credit_pending) = (0i64, 0i64);
        if !l.credit_notes.is_empty()
            && [CN_INVOICE, CN_STATUS, CN_ACCEPTED]
                .iter()
                .all(|h| out.get(h).is_some())
        {
            let (inv, st, acc) = (at(CN_INVOICE)?, at(CN_STATUS)?, at(CN_ACCEPTED)?);
            let mut returns_of: HashMap<String, usize> = HashMap::new();
            for record in &records {
                *returns_of.entry(text(&record[inv])).or_default() += 1;
            }
            for record in &mut records {
                let invoice = text(&record[inv]);
                let Some(notes) = l.credit_notes.get(&invoice).filter(|n| !n.is_empty()) else {
                    continue;
                };
                if !text(&record[st]).is_empty() || !blank(&record[acc]) {
                    continue;
                }
                let posted = notes.iter().all(|(_, r)| r == CN_POSTED);
                if posted && notes.len() >= returns_of.get(&invoice).copied().unwrap_or(0) {
                    record[st] = json!(CN_POSTED);
                    record[acc] = notes
                        .iter()
                        .filter_map(|(d, _)| *d)
                        .max()
                        .map_or(Value::Null, |d| day_value(&d));
                    credit_accepted += 1;
                } else if !posted {
                    let remark = notes
                        .iter()
                        .find(|(_, r)| r != CN_POSTED)
                        .map(|(_, r)| r.clone())
                        .unwrap_or_default();
                    record[st] = json!(remark);
                    credit_pending += 1;
                }
            }
        }

        let log = self.input_log(&ing.files)?;

        let mut lines = vec![format!("INPUT_FILES_READ={}", ing.files.len())];
        lines.extend(ing.files.iter().map(|p| format!("  {}", file_name(p))));
        lines.push(format!("ROWS_IMPORTED={}", ing.added));
        lines.push(format!("ROWS_UPDATED={}", ing.updated));
        lines.push(format!("ROWS_REPLACED_BY_LATER_RETURN={}", ing.replaced));
        lines.push(format!("ROWS_UNCHANGED={}", ing.unchanged));
        lines.push(format!("ROWS_OLDER_THAN_MASTER_SKIPPED={}", ing.older));
        lines.push(format!("ROWS_SUPERSEDED_BY_SAME_PARCEL={}", ing.superseded));
        lines.push(format!("TEXT_VALUES_MADE_NUMERIC={numbers_fixed}"));
        lines.push(format!("IMPORTED_ROWS_CHECKED={imported_checked}"));
        lines.push(format!("MASTER={}", self.at(Path::new(MASTER)).display()));
        lines.push(format!("OMS_SOURCES={}", l.oms_paths.len()));
        lines.extend(l.oms_paths.iter().map(|p| format!("  {}", rel_text(p))));
        lines.push(format!("MANUAL_SOURCES={}", l.manual_paths.len()));
        lines.extend(l.manual_paths.iter().map(|p| format!("  {}", rel_text(p))));
        lines.push(format!("REPORT_ROWS_IN={rows_in}"));
        lines.push(format!("DUPLICATE_ACTIVITIES_REMOVED={duplicates_removed}"));
        lines.push(format!("AWB_SKU_DUPLICATES_REMOVED={awb_removed}"));
        lines.push(format!("HAND_NOTES_CARRIED_TO_SURVIVOR={notes_rescued}"));
        lines.push(format!("OMS_MATCHED={oms_matched}"));
        lines.push(format!("OMS_MATCHED_SKU_CONFIRMED={confirmed_by_sku}"));
        lines.push(format!("OMS_CARRIED_FORWARD={oms_carried}"));
        lines.push(format!(
            "OMS_NOT_FOUND={}",
            kept.len() as i64 - oms_matched - oms_carried
        ));
        lines.push(format!("MANUAL_ROWS_CHECKED={}", l.manual_rows));
        lines.push(format!("MANUAL_MATCHED={manual_matched}"));
        lines.push(format!("GRN_FILES={}", l.grn_paths.len()));
        lines.extend(l.grn_paths.iter().map(|p| format!("  {}", file_name(p))));
        lines.push(format!(
            "GRN_KEYS={} order / {} tracking",
            l.grn_order.len(),
            l.grn_tracking.len()
        ));
        lines.push(format!("GRN_ORDERS_CONFIRMED={}", grn_confirmed.len()));
        lines.push(format!("GRN_ROWS_MARKED={grn_matched}"));
        lines.push(format!("POD_FILES={}", l.pod_paths.len()));
        lines.push(format!("POD_AWBS={}", l.pods.len()));
        lines.push(format!("POD_ROWS_MARKED={pod_matched}"));
        lines.push(format!("TICKET_FILES={}", l.ticket_paths.len()));
        lines.extend(l.ticket_paths.iter().map(|p| format!("  {}", file_name(p))));
        lines.push(format!("TICKET_LINES={}", l.tickets.len()));
        lines.push(format!("TICKET_ROWS_MATCHED={tickets_matched}"));
        lines.push(format!("DISPATCH_FILES={}", l.dispatch_paths.len()));
        lines.extend(l.dispatch_paths.iter().map(|p| format!("  {}", file_name(p))));
        lines.push(format!("DISPATCH_KEYS={}", l.dispatch.len()));
        lines.push(format!("DISPATCH_ROWS_MATCHED={dispatch_matched}"));
        lines.push(format!("DISPATCH_MATCHED_OTHER_SKU={dispatch_other_sku}"));
        lines.push(format!("CREDIT_NOTE_FILES={}", l.credit_note_paths.len()));
        lines.push(format!("CREDIT_NOTE_INVOICES={}", l.credit_notes.len()));
        lines.push(format!("CREDIT_NOTE_ACCEPTED_FILLED={credit_accepted}"));
        lines.push(format!("CREDIT_NOTE_PENDING_FILLED={credit_pending}"));
        lines.push(format!("PAYMENT_FILES={}", l.payment_paths.len()));
        lines.extend(l.payment_paths.iter().map(|p| format!("  {}", file_name(p))));
        for (column, ..) in PAYMENT_LINKS {
            let label = column.replace(' ', "_");
            lines.push(format!(
                "PAYMENT_ROWS_{label}={}",
                filled.get(column).copied().unwrap_or(0)
            ));
            lines.push(format!(
                "PAYMENT_SPLIT_KEYS_{label}={}",
                shared_keys.get(column).copied().unwrap_or(0)
            ));
        }
        lines.push(format!("TOTAL_ROWS={}", records.len()));
        Ok(Built {
            final_headers,
            records,
            out,
            log,
            files: ing.files,
            lines,
        })
    }

    // -------------------------------------------------------------- the INPUT LOG

    /// `data_book`: the workbook holding a sheet: the bot's data file, else the master.
    fn data_book(&self, sheet: &str) -> Result<Option<PathBuf>> {
        for name in [DATA, MASTER] {
            let p = self.at(Path::new(name));
            if p.exists() && Book::open(&p)?.names.iter().any(|n| n == sheet) {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }

    fn read_input_log(&self) -> Result<Vec<LogEntry>> {
        let Some(p) = self.data_book(INPUT_LOG_SHEET)? else {
            return Ok(vec![]);
        };
        let mut book = Book::open(&p)?;
        let grid = book.grid(INPUT_LOG_SHEET)?;
        let mut log = vec![];
        for values in grid.into_iter().skip(1) {
            let v: Vec<Value> = (0..INPUT_LOG_HEADERS.len()).map(|i| cell(&values, i).clone()).collect();
            let (first, last) = (pdate(&v[1]), pdate(&v[2]));
            let (Some(first), Some(last)) = (first, last) else {
                continue;
            };
            if !truthy(&v[0]) {
                continue;
            }
            log.push(LogEntry {
                account: v[0].clone(),
                first,
                last,
                rows: v[3].clone(),
                from: pdate(&v[4]),
                to: pdate(&v[5]),
                file: v[6].clone(),
                read: pdate(&v[7]),
            });
        }
        Ok(log)
    }

    /// `input_log`: the previous log plus one line per account of every report read now.
    fn input_log(&self, files: &[PathBuf]) -> Result<Vec<LogEntry>> {
        let mut seen: Ordered<(String, String), LogEntry> = Ordered::new();
        for e in self.read_input_log()? {
            seen.put((hkey(&e.account), hkey(&e.file)), e);
        }
        for p in files {
            let period = self.report_period(p)?;
            let name = file_name(p);
            let stats = self
                .file_stats
                .iter()
                .find(|(q, _)| q == p)
                .map(|(_, s)| s.clone())
                .unwrap_or_default();
            for (account, (first, last, rows)) in stats {
                seen.put(
                    (hkey(&json!(account)), hkey(&json!(name))),
                    LogEntry {
                        account: json!(account),
                        first,
                        last,
                        rows: json!(rows),
                        from: period.map(|x| x.0),
                        to: period.map(|x| x.1),
                        file: json!(name),
                        read: Some(self.today),
                    },
                );
            }
        }
        let mut log: Vec<LogEntry> = seen.iter().map(|(_, e)| e.clone()).collect();
        log.sort_by(|a, b| {
            value_order(&a.account, &b.account)
                .then(a.first.cmp(&b.first))
                .then_with(|| value_order(&a.file, &b.file))
        });
        Ok(log)
    }
}

/// `gaps`: the day ranges sorted (from, to) pairs do not cover, as text.
fn gaps(periods: &[(NaiveDate, NaiveDate)]) -> String {
    let mut out = vec![];
    let mut reach = periods[0].1;
    for &(start, end) in &periods[1..] {
        let next = reach.succ_opt().unwrap_or(reach);
        if start > next {
            let (a, b) = (next, start.pred_opt().unwrap_or(start));
            out.push(if a == b {
                dmy(&a)
            } else {
                format!("{} to {}", dmy(&a), dmy(&b))
            });
        }
        reach = reach.max(end);
    }
    out.join(", ")
}

/// `input_coverage`: per account (first, last, files, missing days).
fn input_coverage(log: &[LogEntry]) -> Vec<(Value, NaiveDate, NaiveDate, usize, String)> {
    let periods: BTreeSet<(NaiveDate, NaiveDate)> = log.iter().filter_map(|e| Some((e.from?, e.to?))).collect();
    let mut accounts: Vec<Value> = vec![];
    for e in log {
        if !accounts.iter().any(|a| hkey(a) == hkey(&e.account)) {
            accounts.push(e.account.clone());
        }
    }
    accounts.sort_by(value_order);
    let mut cov = vec![];
    for account in accounts {
        let mine: Vec<&LogEntry> = log.iter().filter(|e| hkey(&e.account) == hkey(&account)).collect();
        let first = mine.iter().map(|e| e.first).min().unwrap_or_else(dmin);
        let last = mine.iter().map(|e| e.last).max().unwrap_or_else(dmin);
        let inside: Vec<(NaiveDate, NaiveDate)> = periods
            .iter()
            .filter(|(a, b)| *b >= first && *a <= last)
            .map(|&(a, b)| (a.max(first), b.min(last)))
            .collect();
        let missing = if inside.is_empty() {
            String::new()
        } else {
            gaps(&inside)
        };
        let files: HashSet<String> = mine.iter().map(|e| hkey(&e.file)).collect();
        let missing = if missing.is_empty() {
            "NONE".to_string()
        } else {
            missing
        };
        cov.push((account, first, last, files.len(), missing));
    }
    cov
}

// ------------------------------------------------------------------ writing the workbook

const DISPUTE_AFTER_DAYS: i64 = 6;
const INPUT_LOG_WIDTHS: [f64; 8] = [16.0, 12.0, 12.0, 8.0, 12.0, 12.0, 40.0, 14.0];

/// `read_layout`: the look RETURN DELIVERED has been given in Excel.
struct Layout {
    order: Vec<Value>,
    header: HashMap<String, Xf>,
    body: HashMap<String, (LookFont, String)>,
    width: HashMap<String, f64>,
    /// (rows, columns) frozen.
    freeze: Option<(u32, u16)>,
}

fn kind_value(k: &Kind) -> Value {
    match k {
        Kind::Empty => Value::Null,
        Kind::Str(s) => json!(s),
        Kind::Num(n) if n.fract() == 0.0 && n.abs() < 9e15 => json!(*n as i64),
        Kind::Num(n) => fnum(*n),
        Kind::Bool(b) => json!(b),
        Kind::Err(e) => json!(e),
    }
}

fn is_named(h: &Value, names: &[&str]) -> bool {
    h.as_str().is_some_and(|s| names.contains(&s))
}

fn has_value(list: &[Value], h: &Value) -> bool {
    list.iter().any(|x| hkey(x) == hkey(h))
}

/// Python's `len(str(header))`.
fn header_len(h: &Value) -> usize {
    pstr(h).chars().count()
}

fn width_px(w: f64) -> u32 {
    xlsx_look::pixels(w)
}

/// One value into a cell, the way openpyxl saves it (a date as its serial number, "=..." text as a formula).
fn put(ws: &mut Worksheet, row: u32, col: u16, v: &Value, f: Option<&Format>) -> Result<()> {
    let plain = Format::new();
    let f = f.unwrap_or(&plain);
    if let Some(t) = dt_of(v) {
        ws.write_number_with_format(row, col, dt_serial(&t), f)?;
        return Ok(());
    }
    match v {
        Value::Null => {}
        Value::Bool(b) => {
            ws.write_boolean_with_format(row, col, *b, f)?;
        }
        Value::Number(n) => {
            ws.write_number_with_format(row, col, n.as_f64().unwrap_or(0.0), f)?;
        }
        Value::String(s) if s.len() > 1 && s.starts_with('=') => {
            ws.write_formula_with_format(row, col, Formula::new(s).set_result(""), f)?;
        }
        Value::String(s) => {
            ws.write_string_with_format(row, col, s, f)?;
        }
        other => {
            ws.write_string_with_format(row, col, pstr(other), f)?;
        }
    }
    Ok(())
}

/// A worked-out value as `store_values` saves it.
fn stored(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Value::Number(n) if n.is_f64() => py_float(n.as_f64().unwrap_or(0.0)),
        other => pstr(other),
    }
}

fn fill_format(f: Format, rgb: u32) -> Format {
    f.set_pattern(FormatPattern::Solid)
        .set_background_color(Color::RGB(rgb))
}

fn bold_black_10() -> Format {
    Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(0x000000))
}

/// `computed_formulas`: the four Excel-computed columns of one sheet row (1-based).
fn computed_formulas(col_of: &HashMap<String, usize>, row: u32) -> Result<Vec<(&'static str, String)>> {
    let letter = |h: &str| -> Result<String> {
        col_of
            .get(&hkey(&json!(h)))
            .map(|&c| xlsx_look::letter(c as u32 + 1))
            .ok_or_else(|| anyhow!("KeyError: '{h}'"))
    };
    let age = letter("AGE (DAYS)")?;
    let carrier = letter("3PL Delivery Status")?;
    let status = letter("Return Status")?;
    let created = letter("Return Created Date")?;
    let delivered = letter("Return Delivered Date")?;
    let challan = letter("Delivery Challan Date")?;
    let oms = letter("OMSGURU STATUS")?;
    let manual = letter("MANUAL RETURN STATUS")?;
    let final_ = letter("FINAL RETURN STATUS")?;
    let g4 = letter("G4 PAYMENT")?;
    let ic = letter("IC REVERSE")?;
    let paid = format!("IFERROR(N({g4}{row})<>0,FALSE)");
    let reversed = format!("IFERROR(N({ic}{row})<>0,FALSE)");
    let statuses: Vec<String> = DELIVERED_STATUSES
        .iter()
        .map(|s| format!("{status}{row}=\"{s}\""))
        .collect();
    let is_delivered = format!(
        "OR({delivered}{row}<>\"\",{carrier}{row}=\"Return Delivered\",{})",
        statuses.join(",")
    );
    let since = format!("IF({delivered}{row}<>\"\",{delivered}{row},{challan}{row})");
    let no_pickup = match letter("COURIER PICKUP") {
        Ok(p) => format!(
            "OR({})",
            NO_PICKUP
                .iter()
                .map(|v| format!("{p}{row}=\"{v}\""))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Err(_) => "FALSE".to_string(),
    };
    let accepted = match letter("Credit Note Acceptance date") {
        Ok(cn) => format!("{cn}{row}<>\"\""),
        Err(_) => "FALSE".to_string(),
    };
    let back = format!("AND({is_delivered},{since}<>\"\")");
    let window = format!(
        "IF({no_pickup},\"NON ELIGIBLE\",IF({back},IF({age}{row}<{DISPUTE_AFTER_DAYS},\"UPCOMING CLAIM\",IF({age}{row}<=365,\"ELIGIBLE\",\"NON ELIGIBLE\")),IF({created}{row}<>\"\",IF({age}{row}<60,\"UPCOMING CLAIM\",IF({age}{row}<=90,\"ELIGIBLE\",\"NON ELIGIBLE\")),\"\")))"
    );
    Ok(vec![
        (
            "RETURN MONTH",
            format!(
                "=IF({back},TEXT({since},\"yyyy-mm\"),IF({created}{row}<>\"\",TEXT({created}{row},\"yyyy-mm\"),\"\"))"
            ),
        ),
        (
            "AGE (DAYS)",
            format!("=IF({back},MAX(0,TODAY()-{since}),IF({created}{row}<>\"\",MAX(0,TODAY()-{created}{row}),\"\"))"),
        ),
        (
            "CLAIM STATUS",
            format!(
                "=IF({final_}{row}=\"{RECEIVED}\",\"\",IF(AND({accepted},{window}=\"ELIGIBLE\"),\"{MANUAL_CLAIM}\",{window}))"
            ),
        ),
        (
            "CLAIM TYPE",
            format!(
                "=IF({final_}{row}=\"{RECEIVED}\",\"\",IF({is_delivered},\"RETURN NOT RECEIVED\",IF(ISNUMBER(SEARCH(\"CANCEL\",{carrier}{row})),\"RETURN CANCELLED\",\"RETURN IN TRANSIT\")))"
            ),
        ),
        (
            "FINAL RETURN STATUS",
            format!(
                "=IF(OR(ISNUMBER(SEARCH(\"RECEIVED\",{oms}{row})),{manual}{row}=\"{RECEIVED}\"),\"{RECEIVED}\",IF(AND({paid},NOT({reversed}),NOT({is_delivered})),\"{PAYMENT_DONE}\",\"\"))"
            ),
        ),
    ])
}

/// `output_headers`: the row sheets' columns, the master's own order plus what it must gain.
fn output_headers(final_headers: &[Value], layout: Option<&Layout>) -> Vec<Value> {
    let Some(layout) = layout else {
        return final_headers
            .iter()
            .filter(|h| !is_named(h, &RETIRED))
            .cloned()
            .collect();
    };
    let mut headers: Vec<Value> = layout
        .order
        .iter()
        .filter(|h| has_value(final_headers, h) && !is_named(h, &RETIRED))
        .cloned()
        .collect();
    let offered: Vec<&str> = if layout.order.iter().any(|h| is_named(h, &COMMENTS)) {
        TICKET_FIELDS.iter().map(|(m, _)| *m).collect()
    } else {
        TICKET_HEADERS.to_vec()
    };
    for h in offered {
        let hv = json!(h);
        if has_value(&headers, &hv) {
            continue;
        }
        let block: Vec<usize> = headers
            .iter()
            .enumerate()
            .filter(|(_, n)| is_named(n, &TICKET_HEADERS))
            .map(|(i, _)| i)
            .collect();
        let at = block.last().map_or(headers.len(), |b| b + 1);
        headers.insert(at, hv);
    }
    if !layout.order.iter().any(|h| is_named(h, &DISPATCH_HEADERS)) {
        let anchor = headers
            .iter()
            .position(|h| h.as_str() == Some(DISPATCH_TRACKING))
            .map_or(headers.len(), |p| p + 1);
        for (offset, h) in DISPATCH_HEADERS.iter().enumerate() {
            let hv = json!(h);
            if has_value(final_headers, &hv) {
                headers.insert((anchor + offset).min(headers.len()), hv);
            }
        }
    }
    for h in REQUIRED {
        let hv = json!(h);
        if has_value(final_headers, &hv) && !has_value(&headers, &hv) {
            headers.push(hv);
        }
    }
    headers
}

impl Engine {
    fn read_layout(&self) -> Result<Option<Layout>> {
        let p = self.at(Path::new(MASTER));
        if !p.exists() {
            return Ok(None);
        }
        let look = Look::read(&p)?;
        let sheet = [SHEET, LEGACY_SHEET]
            .iter()
            .find_map(|n| look.sheet(n))
            .or(look.sheets.first())
            .ok_or_else(|| anyhow!("{MASTER} has no sheet"))?;
        let max_column = sheet.max_column();
        let mut used: Vec<Vec<(String, usize)>> = vec![vec![]; max_column as usize];
        for (&(r, c), cell) in &sheet.cells {
            if r < 2 || !cell.filled() {
                continue;
            }
            let fmt = look.xf(cell.style).numfmt;
            let counts = &mut used[c as usize - 1];
            match counts.iter_mut().find(|(f, _)| *f == fmt) {
                Some(e) => e.1 += 1,
                None => counts.push((fmt, 1)),
            }
        }
        let mut layout = Layout {
            order: vec![],
            header: HashMap::new(),
            body: HashMap::new(),
            width: HashMap::new(),
            freeze: Some((1, 0)),
        };
        for column in 1..=max_column {
            let head = sheet
                .cells
                .get(&(1, column))
                .map_or(Value::Null, |c| kind_value(&c.kind));
            if blank(&head) {
                continue;
            }
            let key = hkey(&head);
            layout.order.push(head);
            let mut hx = look.cell_xf(sheet, (1, column));
            hx.numfmt = "General".into();
            layout.header.insert(key.clone(), hx);
            let body = look.cell_xf(sheet, (2, column));
            let dim = sheet.cols.get(&column).filter(|c| c.first);
            let counts = &used[column as usize - 1];
            let number_format = if counts.is_empty() {
                let col_format = dim
                    .and_then(|d| d.style)
                    .map_or("General".to_string(), |s| look.xf(s).numfmt);
                if col_format == "General" {
                    body.numfmt.clone()
                } else {
                    col_format
                }
            } else {
                let mut best = &counts[0];
                for e in counts {
                    if e.1 > best.1 {
                        best = e;
                    }
                }
                best.0.clone()
            };
            layout.body.insert(key.clone(), (body.font.clone(), number_format));
            if let Some(w) = dim.and_then(|d| d.width).filter(|w| *w != 0.0) {
                layout.width.insert(key, w);
            }
        }
        layout.freeze = match &sheet.pane {
            Some(p) if p.state == "frozen" || p.state == "frozenSplit" => Some((p.y, u16::try_from(p.x).unwrap_or(0))),
            Some(_) => Some((1, 0)),
            None => None,
        };
        Ok(Some(layout))
    }

    #[allow(clippy::too_many_lines)]
    fn write(&mut self, final_headers: &[Value], records: &[Row], out: &Cols, log: &[LogEntry]) -> Result<()> {
        let layout = self.read_layout()?;
        let master = self.at(Path::new(MASTER));
        if master.exists() {
            let backup = self.at(Path::new(BACKUP_DIR));
            std::fs::create_dir_all(&backup)?;
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            std::fs::copy(&master, backup.join(format!("AJIO MASTER - {stamp}.xlsx")))?;
        }
        let headers = output_headers(final_headers, layout.as_ref());
        let column_of: HashMap<String, usize> = headers.iter().enumerate().map(|(i, h)| (hkey(h), i)).collect();
        let sources: Vec<usize> = headers
            .iter()
            .map(|h| out.of_value(h).ok_or_else(|| anyhow!("KeyError: {}", py_repr(h))))
            .collect::<Result<_>>()?;

        let getter = |record: &Row| {
            let record = record.clone();
            move |h: &str| -> Value {
                let v = out.get(h).map_or(Value::Null, |c| cell(&record, c).clone());
                match dt_of(&v) {
                    Some(t) => json!(t.format("%Y-%m-%d").to_string()),
                    None => v,
                }
            }
        };
        let worked: Vec<Value> = records
            .iter()
            .map(|r| ajio_master::computed_values(&getter(r), self.today))
            .collect();
        let on_road: Vec<bool> = records
            .iter()
            .map(|r| !ajio_master::delivered_to_us(&getter(r)))
            .collect();

        let styled_like = |h: &Value| -> Option<String> {
            let layout = layout.as_ref()?;
            if layout.header.contains_key(&hkey(h)) {
                return Some(hkey(h));
            }
            if is_named(h, &TICKET_HEADERS) {
                return TICKET_HEADERS
                    .iter()
                    .rev()
                    .map(|n| hkey(&json!(n)))
                    .find(|k| layout.header.contains_key(k));
            }
            None
        };
        let mut header_formats = vec![];
        let mut body_formats: Vec<String> = vec![];
        let mut body_fonts: Vec<Option<LookFont>> = vec![];
        for h in &headers {
            match styled_like(h) {
                None => {
                    let ours = is_named(h, &DERIVED) || is_named(h, &TICKET_HEADERS) || is_named(h, &DISPATCH_HEADERS);
                    let fill = if ours { DERIVED_FILL } else { SOURCE_FILL };
                    header_formats.push(fill_format(Format::new().set_bold(), fill).set_align(FormatAlign::Left));
                    body_formats.push("General".into());
                    body_fonts.push(None);
                }
                Some(model) => {
                    let layout = layout.as_ref().ok_or_else(|| anyhow!("no layout"))?;
                    header_formats.push(layout.header[&model].format());
                    let (font, fmt) = layout.body[&model].clone();
                    body_formats.push(fmt);
                    let plain = font.name.as_deref() == Some("Calibri")
                        && font.size == Some(11.0)
                        && !font.bold
                        && !font.italic;
                    body_fonts.push((!plain).then_some(font));
                }
            }
        }
        let cell_format = |column: usize, number_format: &str| -> Option<Format> {
            let font = body_fonts[column].as_ref();
            if number_format == "General" && font.is_none() {
                return None;
            }
            let mut f = Format::new();
            if number_format != "General" {
                f = f.set_num_format(number_format);
            }
            if let Some(font) = font {
                f = xlsx_look::font_format(f, font);
            }
            Some(f)
        };

        let mut wb = Workbook::new();
        let fill_sheet = |ws: &mut Worksheet, picked: &[usize]| -> Result<()> {
            for (column, _) in headers.iter().enumerate() {
                put(ws, 0, column as u16, &headers[column], Some(&header_formats[column]))?;
            }
            let formulas_at: HashMap<&str, usize> = [
                "RETURN MONTH",
                "AGE (DAYS)",
                "CLAIM STATUS",
                "CLAIM TYPE",
                "FINAL RETURN STATUS",
            ]
            .iter()
            .filter_map(|h| column_of.get(&hkey(&json!(h))).map(|&c| (*h, c)))
            .collect();
            for (position, &index) in picked.iter().enumerate() {
                let row = position as u32 + 1;
                let record = &records[index];
                let formulas = computed_formulas(&column_of, row + 1)?;
                for (column, &source) in sources.iter().enumerate() {
                    if formulas.iter().any(|(h, _)| formulas_at.get(h) == Some(&column)) {
                        continue;
                    }
                    let value = cell(record, source);
                    if blank(value) {
                        continue;
                    }
                    let mut number_format = body_formats[column].clone();
                    if let Some(t) = dt_of(value) {
                        if number_format == "General" {
                            let timed =
                                value.get("day").and_then(Value::as_bool) != Some(true) && t.time() != NaiveTime::MIN;
                            number_format = if timed { DATETIME_FORMAT } else { DATE_FORMAT }.to_string();
                        }
                        let f = cell_format(column, &number_format).unwrap_or_default();
                        put(ws, row, column as u16, value, Some(&f))?;
                    } else {
                        put(
                            ws,
                            row,
                            column as u16,
                            value,
                            cell_format(column, &number_format).as_ref(),
                        )?;
                    }
                }
                for (h, formula) in formulas {
                    let column = column_of[&hkey(&json!(h))];
                    let mut number_format = body_formats[column].clone();
                    if number_format == "General" && h == "AGE (DAYS)" {
                        number_format = "0".into();
                    }
                    let result = stored(&worked[index][h]);
                    let f = cell_format(column, &number_format).unwrap_or_default();
                    ws.write_formula_with_format(row, column as u16, Formula::new(&formula).set_result(result), &f)?;
                }
            }
            for (column, h) in headers.iter().enumerate() {
                let model = styled_like(h);
                let mut width = model.as_ref().and_then(|m| layout.as_ref()?.width.get(m).copied());
                if let Some(l) = layout.as_ref()
                    && (is_named(h, &TICKET_HEADERS) || is_named(h, &DISPATCH_HEADERS))
                    && !l.width.contains_key(&hkey(h))
                {
                    width = Some((header_len(h) + 6).max(18) as f64);
                }
                let width = width
                    .filter(|w| *w != 0.0)
                    .unwrap_or_else(|| (header_len(h) + 4).clamp(12, 30) as f64);
                ws.set_column_width_pixels(column as u16, width_px(width))?;
                if body_formats[column] != "General" {
                    ws.set_column_format(column as u16, &Format::new().set_num_format(&body_formats[column]))?;
                }
            }
            let freeze = match layout.as_ref() {
                Some(l) => l.freeze,
                None => Some((1, 0)),
            };
            if let Some((r, c)) = freeze
                && (r, c) != (0, 0)
            {
                ws.set_freeze_panes(r, c)?;
            }
            ws.autofilter(0, 0, picked.len() as u32, headers.len().saturating_sub(1) as u16)?;
            Ok(())
        };
        let delivered: Vec<usize> = (0..records.len()).filter(|&i| !on_road[i]).collect();
        let transit: Vec<usize> = (0..records.len()).filter(|&i| on_road[i]).collect();
        {
            // an empty worked-out value saved as "" (store_values), not rust_xlsxwriter's default 0
            let ws = wb.add_worksheet().set_name(SHEET)?.set_formula_result_default("");
            fill_sheet(ws, &delivered)?;
        }
        {
            // an empty worked-out value saved as "" (store_values), not rust_xlsxwriter's default 0
            let ws = wb
                .add_worksheet()
                .set_name(TRANSIT_SHEET)?
                .set_formula_result_default("");
            fill_sheet(ws, &transit)?;
        }
        {
            // an empty worked-out value saved as "" (store_values), not rust_xlsxwriter's default 0
            let ws = wb
                .add_worksheet()
                .set_name(SUMMARY_SHEET)?
                .set_formula_result_default("");
            let last = self.write_summary(ws, &column_of, records, out, &worked)?;
            write_coverage(ws, last + 3, log)?;
        }
        self.save_input_log(log)?;
        wb.save(&master)?;
        xlsx_look::openpyxl_errors(&master)?;
        Ok(())
    }

    /// `write_summary`: per account and RETURN MONTH, COUNTIFS/SUMIFS over both row sheets with their worked-out
    /// values. Returns the last row (1-based).
    #[allow(clippy::too_many_lines)]
    fn write_summary(
        &self,
        ws: &mut Worksheet,
        column_of: &HashMap<String, usize>,
        records: &[Row],
        out: &Cols,
        worked: &[Value],
    ) -> Result<u32> {
        let whole = |h: &str, sheet: &str| -> Result<String> {
            let c = column_of
                .get(&hkey(&json!(h)))
                .ok_or_else(|| anyhow!("KeyError: '{h}'"))?;
            let l = xlsx_look::letter(*c as u32 + 1);
            Ok(format!("'{sheet}'!${l}:${l}"))
        };
        let q = |v: &str| format!("\"{v}\"");
        type Pair = (&'static str, String);
        let criteria = |row: u32, pairs: &[Pair], sheet: &str| -> Result<String> {
            let mut parts = vec![
                format!("{},$A{row}", whole(ACCOUNT, sheet)?),
                format!("{},$B{row}", whole("RETURN MONTH", sheet)?),
            ];
            for (h, crit) in pairs {
                parts.push(format!("{},{crit}", whole(h, sheet)?));
            }
            Ok(parts.join(","))
        };
        let count = |row: u32, pairs: &[Pair]| -> Result<String> {
            let parts: Vec<String> = MASTER_SHEETS
                .iter()
                .map(|s| Ok(format!("COUNTIFS({})", criteria(row, pairs, s)?)))
                .collect::<Result<_>>()?;
            Ok(parts.join("+"))
        };
        let total = |row: u32, pairs: &[Pair], amount: &'static str| -> Result<String> {
            let mut all = pairs.to_vec();
            all.push((amount, q(">=-1E+307")));
            let parts: Vec<String> = MASTER_SHEETS
                .iter()
                .map(|s| Ok(format!("SUMIFS({},{})", whole(amount, s)?, criteria(row, &all, s)?)))
                .collect::<Result<_>>()?;
            Ok(parts.join("+"))
        };
        #[derive(Clone, Copy)]
        enum Build {
            Count,
            Total(&'static str),
        }
        let build = |b: Build, row: u32, pairs: &[Pair]| -> Result<String> {
            match b {
                Build::Count => count(row, pairs),
                Build::Total(a) => total(row, pairs, a),
            }
        };
        let no_ticket = |b: Build, row: u32, pairs: &[Pair]| -> Result<String> {
            let parts: Vec<String> = NO_TICKET
                .iter()
                .map(|empty| {
                    let mut all = pairs.to_vec();
                    all.push(("TICKET ID", q(empty)));
                    build(b, row, &all)
                })
                .collect::<Result<_>>()?;
            Ok(parts.join("+"))
        };
        let received: Pair = ("FINAL RETURN STATUS", q(RECEIVED));
        let payment_done: Pair = ("FINAL RETURN STATUS", q(PAYMENT_DONE));
        let not_received: [Pair; 2] = [
            ("FINAL RETURN STATUS", q(&format!("<>{RECEIVED}"))),
            ("FINAL RETURN STATUS", q(&format!("<>{PAYMENT_DONE}"))),
        ];
        let not_back: Pair = ("FINAL RETURN STATUS", q(&format!("<>{RECEIVED}")));
        let in_transit: Pair = ("CLAIM TYPE", q("RETURN IN TRANSIT"));
        let delivered: Pair = ("CLAIM TYPE", q("RETURN NOT RECEIVED"));
        let eligible: Pair = ("CLAIM STATUS", q("ELIGIBLE"));
        let upcoming: Pair = ("CLAIM STATUS", q("UPCOMING CLAIM"));
        let manual: Pair = ("CLAIM STATUS", q(MANUAL_CLAIM));
        let with = |a: &[Pair], b: &[Pair]| -> Vec<Pair> { a.iter().chain(b).cloned().collect() };

        // the same tests over the rows, for the saved values
        let rcell = |i: usize, h: &str| out.get(h).map_or(Value::Null, |c| cell(&records[i], c).clone());
        let wk = |i: usize, h: &str| worked[i].get(h).map_or(String::new(), pstr);
        let amount_of = |i: usize, h: &str| match rcell(i, h) {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            _ => 0.0,
        };
        let is_open = |i: usize| ![RECEIVED, PAYMENT_DONE].contains(&wk(i, "FINAL RETURN STATUS").as_str());
        let ticketless = |i: usize| NO_TICKET.contains(&text(&rcell(i, "TICKET ID")).as_str());
        let open_as = |i: usize, kind: &str| is_open(i) && wk(i, "CLAIM TYPE") == kind;
        let claimable =
            |i: usize, status: &str| wk(i, "FINAL RETURN STATUS") != RECEIVED && wk(i, "CLAIM STATUS") == status;
        let b2f = |b: bool| if b { 1.0 } else { 0.0 };

        type Formula1<'a> = Box<dyn Fn(u32) -> Result<String> + 'a>;
        type One<'a> = Box<dyn Fn(usize) -> f64 + 'a>;
        let columns: Vec<(&str, &str, Formula1, One)> = vec![
            (
                "TOTAL RETURNS",
                COUNT_FORMAT,
                Box::new(|r| count(r, &[])),
                Box::new(|_| 1.0),
            ),
            (
                "RETURN RECEIVED",
                COUNT_FORMAT,
                Box::new(|r| count(r, std::slice::from_ref(&received))),
                Box::new(|i| b2f(wk(i, "FINAL RETURN STATUS") == RECEIVED)),
            ),
            (
                "PAYMENT DONE",
                COUNT_FORMAT,
                Box::new(|r| count(r, std::slice::from_ref(&payment_done))),
                Box::new(|i| b2f(wk(i, "FINAL RETURN STATUS") == PAYMENT_DONE)),
            ),
            (
                "IN TRANSIT",
                COUNT_FORMAT,
                Box::new(|r| count(r, &with(&not_received, std::slice::from_ref(&in_transit)))),
                Box::new(|i| b2f(open_as(i, "RETURN IN TRANSIT"))),
            ),
            (
                "IN TRANSIT AMT",
                AMOUNT_FORMAT,
                Box::new(|r| total(r, &with(&not_received, std::slice::from_ref(&in_transit)), AMOUNT)),
                Box::new(|i| {
                    if open_as(i, "RETURN IN TRANSIT") {
                        amount_of(i, AMOUNT)
                    } else {
                        0.0
                    }
                }),
            ),
            (
                "DELIVERED PENDING",
                COUNT_FORMAT,
                Box::new(|r| count(r, &with(&not_received, std::slice::from_ref(&delivered)))),
                Box::new(|i| b2f(open_as(i, "RETURN NOT RECEIVED"))),
            ),
            (
                "DELIVERED PENDING AMT",
                AMOUNT_FORMAT,
                Box::new(|r| total(r, &with(&not_received, std::slice::from_ref(&delivered)), AMOUNT)),
                Box::new(|i| {
                    if open_as(i, "RETURN NOT RECEIVED") {
                        amount_of(i, AMOUNT)
                    } else {
                        0.0
                    }
                }),
            ),
            (
                "ELIGIBLE CLAIMS",
                COUNT_FORMAT,
                Box::new(|r| no_ticket(Build::Count, r, &[not_back.clone(), eligible.clone()])),
                Box::new(|i| b2f(claimable(i, "ELIGIBLE") && ticketless(i))),
            ),
            (
                "ELIGIBLE CLAIM AMT",
                AMOUNT_FORMAT,
                Box::new(|r| no_ticket(Build::Total(AMOUNT), r, &[not_back.clone(), eligible.clone()])),
                Box::new(|i| {
                    if claimable(i, "ELIGIBLE") && ticketless(i) {
                        amount_of(i, AMOUNT)
                    } else {
                        0.0
                    }
                }),
            ),
            (
                "MANUAL CLAIMS",
                COUNT_FORMAT,
                Box::new(|r| no_ticket(Build::Count, r, &[not_back.clone(), manual.clone()])),
                Box::new(|i| b2f(claimable(i, MANUAL_CLAIM) && ticketless(i))),
            ),
            (
                "UPCOMING CLAIM AMT",
                AMOUNT_FORMAT,
                Box::new(|r| total(r, &[not_back.clone(), upcoming.clone()], AMOUNT)),
                Box::new(|i| {
                    if claimable(i, "UPCOMING CLAIM") {
                        amount_of(i, AMOUNT)
                    } else {
                        0.0
                    }
                }),
            ),
            (
                "CLAIM DONE",
                COUNT_FORMAT,
                Box::new(|r| {
                    Ok(format!(
                        "{}-({})",
                        count(r, &[("TICKET ID", q("<>"))])?,
                        count(r, &[("TICKET ID", q("#N/A"))])?
                    ))
                }),
                Box::new(|i| b2f(!ticketless(i))),
            ),
            (
                "SPF PAID AMT",
                AMOUNT_FORMAT,
                Box::new(|r| {
                    Ok(format!(
                        "{}-({})",
                        total(r, &[], "G4 PAYMENT")?,
                        total(r, &[], "IC REVERSE")?
                    ))
                }),
                Box::new(|i| amount_of(i, "G4 PAYMENT") - amount_of(i, "IC REVERSE")),
            ),
        ];
        let mut headers: Vec<&str> = vec!["ACCOUNT", "RETURN MONTH"];
        headers.extend(columns.iter().map(|c| c.0));
        let width = headers.len() as u16;

        let month_of = |i: usize| -> Option<NaiveDate> {
            let label = wk(i, "RETURN MONTH");
            NaiveDate::parse_from_str(&format!("{label}-01"), "%Y-%m-%d")
                .ok()
                .filter(|_| label.len() >= 6 && !label.contains(' '))
        };
        let month_dates: Vec<Option<NaiveDate>> = (0..records.len()).map(month_of).collect();
        let months: Vec<NaiveDate> = month_dates.iter().flatten().copied().collect();
        let first_of = self.today.with_day(1).unwrap_or(self.today);
        let mut cursor = months.iter().copied().min().unwrap_or(first_of);
        let end = months.iter().copied().max().unwrap_or(first_of).max(first_of);
        let mut labels = vec![];
        while cursor <= end {
            labels.push(cursor.format("%Y-%m").to_string());
            cursor = cursor
                .checked_add_months(chrono::Months::new(1))
                .unwrap_or(NaiveDate::MAX);
        }
        let account_column = out.need(ACCOUNT)?;
        let accounts: BTreeSet<String> = records
            .iter()
            .map(|r| text(cell(r, account_column)))
            .filter(|t| !t.is_empty())
            .collect();
        let mut rows_of: HashMap<(String, String), Vec<usize>> = HashMap::new();
        for (i, r) in records.iter().enumerate() {
            if let Some(m) = month_dates[i] {
                rows_of
                    .entry((text(cell(r, account_column)), m.format("%Y-%m").to_string()))
                    .or_default()
                    .push(i);
            }
        }

        // what each cell holds, styled at the end like Python's last pass
        enum Held {
            Text(String),
            Formula(String, String, &'static str),
        }
        let mut grid: BTreeMap<(u32, u16), Held> = BTreeMap::new();
        let mut painted: HashMap<u32, u32> = HashMap::new();
        let mut values: HashMap<(u32, u16), f64> = HashMap::new();
        for (c, h) in headers.iter().enumerate() {
            grid.insert((1, c as u16 + 1), Held::Text((*h).to_string()));
        }
        painted.insert(1, SUMMARY_HEADER_FILL);
        let fill_row = |grid: &mut BTreeMap<(u32, u16), Held>,
                        values: &mut HashMap<(u32, u16), f64>,
                        row: u32,
                        total: Option<Option<&[u32]>>,
                        members: &[usize]|
         -> Result<()> {
            for (k, (_, fmt, build, one)) in columns.iter().enumerate() {
                let col = k as u16 + 3;
                let l = xlsx_look::letter(u32::from(col));
                let (formula, value) = match total {
                    None => (build(row)?, members.iter().map(|&i| one(i)).sum::<f64>()),
                    Some(None) => {
                        let span: Vec<u32> = (row - labels.len() as u32..row).collect();
                        (
                            format!("SUM({l}{}:{l}{})", span[0], span[span.len() - 1]),
                            span.iter()
                                .map(|r| values.get(&(*r, col)).copied().unwrap_or(0.0))
                                .sum(),
                        )
                    }
                    Some(Some(block)) => (
                        block.iter().map(|r| format!("{l}{r}")).collect::<Vec<_>>().join("+"),
                        block
                            .iter()
                            .map(|r| values.get(&(*r, col)).copied().unwrap_or(0.0))
                            .sum(),
                    ),
                };
                let value = if *fmt == COUNT_FORMAT {
                    value.round()
                } else {
                    py_round(value, 2)
                };
                values.insert((row, col), value);
                let shown = if *fmt == COUNT_FORMAT {
                    format!("{}", value as i64)
                } else {
                    py_float(value)
                };
                grid.insert((row, col), Held::Formula(formula, shown, fmt));
            }
            Ok(())
        };
        let mut row = 2u32;
        let mut total_rows = vec![];
        for name in &accounts {
            for label in &labels {
                grid.insert((row, 1), Held::Text(name.clone()));
                grid.insert((row, 2), Held::Text(label.clone()));
                let members = rows_of.get(&(name.clone(), label.clone())).cloned().unwrap_or_default();
                fill_row(&mut grid, &mut values, row, None, &members)?;
                row += 1;
            }
            grid.insert((row, 1), Held::Text(name.clone()));
            grid.insert((row, 2), Held::Text("TOTAL".into()));
            fill_row(&mut grid, &mut values, row, Some(None), &[])?;
            painted.insert(row, SUMMARY_TOTAL_FILL);
            total_rows.push(row);
            row += 2;
        }
        grid.insert((row, 1), Held::Text("ALL".into()));
        grid.insert((row, 2), Held::Text("GRAND TOTAL".into()));
        fill_row(&mut grid, &mut values, row, Some(Some(&total_rows)), &[])?;
        painted.insert(row, SUMMARY_HEADER_FILL);

        for r in 1..=row {
            for c in 1..=width {
                let mut f = Format::new().set_align(FormatAlign::Left);
                f = match painted.get(&r) {
                    Some(&fill) => fill_format(
                        f.set_font_name("Calibri")
                            .set_font_size(10)
                            .set_bold()
                            .set_font_color(Color::RGB(0x000000)),
                        fill,
                    ),
                    None => f.set_font_name("Aptos Narrow").set_font_size(11),
                };
                match grid.get(&(r, c)) {
                    None => {
                        ws.write_blank(r - 1, c - 1, &f)?;
                    }
                    Some(Held::Text(t)) => {
                        ws.write_string_with_format(r - 1, c - 1, t, &f)?;
                    }
                    Some(Held::Formula(formula, shown, fmt)) => {
                        let f = f.set_num_format(*fmt);
                        if formula.is_empty() {
                            ws.write_string_with_format(r - 1, c - 1, "=", &f)?;
                        } else {
                            ws.write_formula_with_format(
                                r - 1,
                                c - 1,
                                Formula::new(format!("={formula}")).set_result(shown),
                                &f,
                            )?;
                        }
                    }
                }
            }
        }
        for (c, h) in headers.iter().enumerate() {
            ws.set_column_width_pixels(c as u16, width_px((h.chars().count() + 2).max(9) as f64))?;
        }
        Ok(row)
    }

    /// `save_data_sheet` + `write_input_log`: the bot's data file, its INPUT LOG rewritten last, other sheets kept.
    fn save_input_log(&self, log: &[LogEntry]) -> Result<()> {
        let path = self.at(Path::new(DATA));
        let mut wb = Workbook::new();
        if path.exists() {
            let look = Look::read(&path)?;
            for sheet in look.sheets.iter().filter(|s| s.name != INPUT_LOG_SHEET) {
                let ws = wb.add_worksheet().set_name(&sheet.name)?.set_formula_result_default("");
                copy_sheet(ws, &look, sheet)?;
            }
        }
        let ws = wb.add_worksheet().set_name(INPUT_LOG_SHEET)?;
        let head = fill_format(Format::new().set_bold(), SUMMARY_HEADER_FILL);
        for (c, h) in INPUT_LOG_HEADERS.iter().enumerate() {
            ws.write_string_with_format(0, c as u16, *h, &head)?;
            ws.set_column_width_pixels(c as u16, width_px(INPUT_LOG_WIDTHS[c]))?;
        }
        ws.set_freeze_panes(1, 0)?;
        let date = Format::new().set_num_format(DATE_FORMAT);
        for (r, e) in log.iter().enumerate() {
            let r = r as u32 + 1;
            let day = |d: Option<NaiveDate>| d.map_or(Value::Null, |d| day_value(&d));
            let values = [
                e.account.clone(),
                day(Some(e.first)),
                day(Some(e.last)),
                e.rows.clone(),
                day(e.from),
                day(e.to),
                e.file.clone(),
                day(e.read),
            ];
            for (c, v) in values.iter().enumerate() {
                put(ws, r, c as u16, v, is_dt(v).then_some(&date))?;
            }
        }
        wb.save(&path)?;
        xlsx_look::openpyxl_errors(&path)?;
        Ok(())
    }
}

/// A sheet openpyxl loads and saves again: values, formulas (without their worked-out values), styles, widths
/// and the frozen pane.
fn copy_sheet(ws: &mut Worksheet, look: &Look, sheet: &xlsx_look::Sheet) -> Result<()> {
    for (&(r, c), cell) in &sheet.cells {
        let f = look.xf(cell.style).format();
        let (r, c) = (r - 1, u16::try_from(c - 1).unwrap_or(0));
        if let Some(formula) = &cell.formula {
            ws.write_formula_with_format(r, c, Formula::new(format!("={formula}")).set_result(""), &f)?;
            continue;
        }
        match &cell.kind {
            Kind::Empty => {
                ws.write_blank(r, c, &f)?;
            }
            Kind::Str(s) => {
                ws.write_string_with_format(r, c, s, &f)?;
            }
            Kind::Num(n) => {
                ws.write_number_with_format(r, c, *n, &f)?;
            }
            Kind::Bool(b) => {
                ws.write_boolean_with_format(r, c, *b, &f)?;
            }
            Kind::Err(e) => {
                ws.write_string_with_format(r, c, e, &f)?;
            }
        }
    }
    for (&c, col) in &sheet.cols {
        if let Some(w) = col.width {
            ws.set_column_width_pixels(u16::try_from(c - 1).unwrap_or(0), width_px(w))?;
        }
    }
    if let Some(p) = &sheet.pane
        && (p.state == "frozen" || p.state == "frozenSplit")
    {
        ws.set_freeze_panes(p.y, u16::try_from(p.x).unwrap_or(0))?;
    }
    Ok(())
}

/// `write_coverage`: account-wise date range of every report read, below the SUMMARY table.
fn write_coverage(ws: &mut Worksheet, row: u32, log: &[LogEntry]) -> Result<()> {
    let bold = bold_black_10();
    let head = fill_format(bold_black_10(), SUMMARY_HEADER_FILL);
    ws.write_string_with_format(
        row - 1,
        0,
        "INPUT DATA COVERAGE (every report read - see INPUT LOG in AJIO SPF BOT DATA.xlsx)",
        &bold,
    )?;
    for (c, h) in ["ACCOUNT", "FROM", "TO", "FILES", "MISSING DATES"].iter().enumerate() {
        ws.write_string_with_format(row, c as u16, *h, &head)?;
    }
    let date = Format::new().set_num_format(DATE_FORMAT);
    for (k, (account, first, last, files, missing)) in input_coverage(log).into_iter().enumerate() {
        let r = row + 1 + k as u32;
        put(ws, r, 0, &account, None)?;
        put(ws, r, 1, &day_value(&first), Some(&date))?;
        put(ws, r, 2, &day_value(&last), Some(&date))?;
        put(ws, r, 3, &json!(files), None)?;
        put(ws, r, 4, &json!(missing), None)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ the shadow

/// Copy a folder, each file's modified time kept (the engine orders reports by it); `skip` top-level names left out.
fn copy_tree(from: &Path, to: &Path, skip: &[&str]) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name.to_string_lossy() == *s) {
            continue;
        }
        let (src, dst) = (entry.path(), to.join(&name));
        if entry.file_type()?.is_dir() {
            copy_tree(&src, &dst, &[])?;
        } else {
            std::fs::copy(&src, &dst)?;
            let modified = std::fs::metadata(&src)?.modified()?;
            std::fs::File::options()
                .write(true)
                .open(&dst)?
                .set_modified(modified)?;
        }
    }
    Ok(())
}

/// Every file under input/, as "input/..." paths, sorted.
fn files_left(root: &Path) -> Vec<String> {
    let mut found = vec![];
    walk(&root.join(INPUT_DIR), Path::new(INPUT_DIR), &mut found);
    let mut out: Vec<String> = found.iter().map(|p| rel_text(p)).collect();
    out.sort();
    out
}

/// One build of the bundle against the engine run on a copy of the folder it started from.
fn shadow_build(r: &mut Report, n: usize, build: &Value) -> Result<()> {
    let s = |k: &str| build.get(k).and_then(Value::as_str).map(str::to_string);
    let tag = format!("build {n}");
    let today = s("today")
        .and_then(|t| NaiveDate::parse_from_str(&t, "%Y-%m-%d").ok())
        .ok_or_else(|| anyhow!("{tag}: no today"))?;
    let input = PathBuf::from(s("in").ok_or_else(|| anyhow!("{tag}: no in"))?);
    let work = std::env::temp_dir().join(format!("edots-ops-shadow-ajio-master-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    copy_tree(&input, &work, &[])?;
    let mut engine = Engine::new(&work, today);
    let ran = engine.run();
    let python_error = s("error").filter(|e| !e.is_empty());
    let rust_error = ran.as_ref().err().map(|e| format!("{e:#}"));
    r.add(
        &format!("{tag}: stops the same"),
        python_error.is_some() == rust_error.is_some(),
        format!(
            "Python {}, Rust {}",
            python_error.as_deref().unwrap_or("ran through"),
            rust_error.as_deref().unwrap_or("ran through")
        ),
        json!({"python": python_error, "rust": rust_error}),
    );
    let py_work = s("work").unwrap_or_default();
    // paths are compared with "/" (on Windows the work folder's paths print with "\\")
    let py_log = s("log")
        .unwrap_or_default()
        .replace(&py_work, "<work>")
        .replace('\\', "/");
    let rs_log = engine
        .log
        .replace(&work.display().to_string(), "<work>")
        .replace('\\', "/");
    if python_error.is_none() && rust_error.is_none() {
        r.same_text(&format!("{tag}: printed log"), &py_log, &rs_log);
    } else {
        let _ = std::fs::remove_dir_all(&work);
        return Ok(());
    }
    let py_left: Vec<String> = build
        .get("left")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    r.same_value(
        &format!("{tag}: files left in input/"),
        &json!(py_left),
        &json!(files_left(&work)),
    );

    // the master: both row sheets and SUMMARY, look and all
    if let Some(p) = s("master") {
        let py = Look::read(Path::new(&p))?;
        let rs = Look::read(&work.join(MASTER))?;
        let names = |l: &Look| l.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        r.same_value(&format!("{tag}: master sheets"), &json!(names(&py)), &json!(names(&rs)));
        for sheet in &py.sheets {
            if let Some(mine) = rs.sheet(&sheet.name) {
                xlsx_look::compare_sheet(
                    r,
                    &format!("{tag}: master {}", sheet.name),
                    (&py, sheet),
                    (&rs, mine),
                    xlsx_look::Depth::Full,
                );
            }
        }
    }
    // the bot's data file: INPUT LOG look and all, the other sheets' values and formulas
    if let Some(p) = s("data") {
        let py = Look::read(Path::new(&p))?;
        let rs = Look::read(&work.join(DATA))?;
        let names = |l: &Look| l.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        r.same_value(
            &format!("{tag}: data file sheets"),
            &json!(names(&py)),
            &json!(names(&rs)),
        );
        for sheet in &py.sheets {
            if let Some(mine) = rs.sheet(&sheet.name) {
                let depth = if sheet.name == INPUT_LOG_SHEET {
                    xlsx_look::Depth::Full
                } else {
                    xlsx_look::Depth::Values
                };
                xlsx_look::compare_sheet(
                    r,
                    &format!("{tag}: data file {}", sheet.name),
                    (&py, sheet),
                    (&rs, mine),
                    depth,
                );
            }
        }
    }
    if std::env::var_os("EDOTS_SHADOW_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&work);
    }
    Ok(())
}

/// `edots-ops shadow ajio-master`: every master build of an AJIO SPF run, done again here on a copy of the folder
/// Python's build started from (its "today" kept), and the master, the data file, what is left in input/ and the
/// printed log compared. Works on copies only.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("ajio-master");
    let builds = b.get("builds")?.as_array().cloned().unwrap_or_default();
    for (n, build) in builds.iter().enumerate() {
        if let Err(e) = shadow_build(&mut r, n + 1, build) {
            r.failed(&format!("build {}", n + 1), &e);
        }
    }
    Ok(r)
}

/// Standard base64 (the fixture's file bytes).
fn unbase64(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => bail!("not base64: {:?}", ch as char),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// Write a fixture's files ({"files": [{"path", "b64", "mtime"}]}) under `root`.
pub fn write_fixture(spec: &Value, root: &Path) -> Result<()> {
    for f in spec["files"].as_array().context("files")? {
        let path = root.join(f["path"].as_str().context("path")?);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, unbase64(f["b64"].as_str().context("b64")?)?)?;
        if let Some(t) = f["mtime"].as_f64() {
            let when = UNIX_EPOCH + std::time::Duration::from_secs_f64(t);
            std::fs::File::options().write(true).open(&path)?.set_modified(when)?;
        }
    }
    Ok(())
}
