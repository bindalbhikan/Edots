//! The steps of the whole AJIO SPF run (`ajio_spf/pipeline.py`, `pickup.py`, `followup.py`, `inputs.py`) that are
//! not the claim rules (`ajio_spf`) or the master build (`ajio_engine`): the master and data file read as openpyxl
//! reads them, the master edited in place and saved again as openpyxl saves it (with the formulas' saved values
//! kept, `master_engine.resave`), the windows the reports are read for, the ticket export, the OMSGuru lookups
//! written into the master, the courier pickup check, the SPF tickets raised, the replies on tickets waiting for us,
//! the SPF BOT LOG and the actions file. Every portal and courier call goes through the caller's closures or traits,
//! so these steps run the same on a live run and on a rehearsal that replays a Python run's answers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeDelta};
use regex::Regex;
use rust_xlsxwriter::{Format, FormatPattern, Formula, Workbook, Worksheet};
use serde_json::{Value, json};
use ultron_core::xlsx::{Cell as XCell, Sheet as XSheet};

use crate::ajio_spf::{self, CN_NOTE, Candidate, DISPUTE, Row, amount, as_date, txt};
use crate::awb;
use crate::shadow_kit::{py_float, py_str};
use crate::xlsx_look::{self, Font as LookFont, Kind, Look, Xf};

pub const MASTER_NAME: &str = crate::ajio_engine::MASTER;
pub const DATA_NAME: &str = crate::ajio_engine::DATA;
pub const LOG_SHEET: &str = "SPF BOT LOG";
pub const LOG_COLUMNS: [&str; 10] = [
    "RUN DATE",
    "MODE",
    "ACTION",
    "RETURN ORDER",
    "TICKET ID",
    "TYPE / STATUS",
    "REASON",
    "AMOUNT",
    "RESULT",
    "REPLY TEXT",
];
const LOG_WIDTHS: [f64; 10] = [12.0, 9.0, 18.0, 14.0, 16.0, 26.0, 40.0, 10.0, 22.0, 80.0];
const INPUT_LOG_SHEET: &str = "INPUT LOG";
/// The master's row sheets, in `master_engine.master_sheets` order (RETURN DELIVERED, RETURN IN TRANSIT, the old
/// Sheet1).
const MASTER_SHEETS: [&str; 3] = ["RETURN DELIVERED", "RETURN IN TRANSIT", "Sheet1"];
/// `claims.read_sheet`'s order.
const READ_SHEETS: [&str; 3] = ["RETURN DELIVERED", "Sheet1", "RETURN IN TRANSIT"];
const DATE_FORMAT: &str = "dd-mm-yyyy";

pub const OMS_COLUMNS: [&str; 35] = [
    "Return Log ID",
    "Channel Name",
    "Invoice Number",
    "Invoice Date",
    "Order Number",
    "Sub Order ID",
    "Selling Price Per Item",
    "SKU MRP",
    "Shipped Qty",
    "Invoice",
    "Item SkuCode",
    "Good Qty",
    "Bad Qty",
    "Payment Type",
    "Return Reason",
    "Return Sub Reason",
    "Return Comments",
    "Return Log Comments",
    "Received On",
    "Received By",
    "Return Action",
    "FWD Courier",
    "FWD Tracker",
    "Return Tracker",
    "Extra Details",
    "State Name",
    "Extra Key",
    "Order Status",
    "Channel Return Init Date",
    "Channel Return Delivered Date",
    "Brand",
    "Return Status",
    "Payment Weight",
    " Payment Weight Type",
    "DATE",
];
pub const TICKET_COLUMNS: [&str; 30] = [
    "ticketId",
    "createdDate",
    "status",
    "ticketType",
    "issueType",
    "subIssueType",
    "issueTitle",
    "storeName",
    "orderId",
    "lastUpdatedOn",
    "resolution",
    "resolvedDate",
    "returnOrderId",
    "returnAwbNumber",
    "returnShipmentId",
    "returnCarrier",
    "returnType",
    "returnCreationDate",
    "customerOrderId",
    "forwardPONumber",
    "forwardInvoiceNumber",
    "forwardInvoiceAmount",
    "forwardAwbNumber",
    "skuId",
    "jioCode",
    "commentsTotal",
    "lastCommentBy",
    "lastCommentType",
    "lastCommentAt",
    "lastCommentText",
];
pub const COMMENT_COLUMNS: [&str; 8] = [
    "ticketId",
    "status",
    "seq",
    "side",
    "authorType",
    "authorName",
    "createdAt",
    "content",
];
const ORDER_DETAIL_KEYS: [&str; 13] = [
    "returnOrderId",
    "returnAwbNumber",
    "returnShipmentId",
    "returnCarrier",
    "returnType",
    "returnCreationDate",
    "customerOrderId",
    "forwardPONumber",
    "forwardInvoiceNumber",
    "forwardInvoiceAmount",
    "forwardAwbNumber",
    "skuId",
    "jioCode",
];
pub const RAISE_COLUMNS: [&str; 10] = [
    "return_order",
    "pob",
    "type",
    "reason",
    "awb",
    "invoice",
    "amount",
    "sku",
    "ticket",
    "result",
];
pub const REPLY_COLUMNS: [&str; 8] = [
    "ticket",
    "return_order",
    "status",
    "reopen",
    "why",
    "by",
    "reply",
    "result",
];

fn re(p: &str) -> Regex {
    Regex::new(p).expect("regex")
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Python's `str(value or "")` of a JSON value.
fn or_text(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        Value::Array(a) if a.is_empty() => String::new(),
        Value::Object(o) if o.is_empty() => String::new(),
        other => py_str(other),
    }
}

/// Python's `str(value)` of a JSON value (None reads "None").
fn s(v: &Value) -> String {
    py_str(v)
}

// ------------------------------------------------------------------ workbooks as openpyxl reads them

static STRIP: LazyLock<Regex> = LazyLock::new(|| re(r#""[^"]*"|\[[^\]]*\]"#));
static DATE_CHARS: LazyLock<Regex> = LazyLock::new(|| re(r"[dmhysDMHYS]"));

/// openpyxl's `is_date_format`: the first section of a number format, quoted text and [...] left out, names a day,
/// month, year, hour or second (not after "_" or "\").
pub fn is_date_format(fmt: &str) -> bool {
    let first = fmt.split(';').next().unwrap_or("");
    let plain = STRIP.replace_all(first, "");
    DATE_CHARS.find_iter(&plain).any(|m| {
        let before = plain[..m.start()].chars().last();
        !matches!(before, Some('_' | '\\'))
    })
}

fn excel_base() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(1899, 12, 30)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or_default()
}

/// openpyxl's `from_excel`: a serial as a time, to the microsecond.
pub fn from_serial(serial: f64) -> Option<NaiveDateTime> {
    let days = serial.floor();
    let micros = ((serial - days) * 86_400_000_000.0).round() as i64;
    excel_base()
        .checked_add_signed(TimeDelta::days(days as i64))?
        .checked_add_signed(TimeDelta::microseconds(micros))
}

/// A day as an Excel serial.
pub fn day_serial(d: NaiveDate) -> f64 {
    (d - excel_base().date()).num_days() as f64
}

/// A time as Python's rust_shadow records it.
pub fn time_text(t: &NaiveDateTime) -> String {
    t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

/// A saved cell's value as openpyxl gives it: a formula as its "=..." text (`data_only` False) or its saved value
/// (`data_only` True), a number in a date format as a time (recorded as text), a whole number as an int.
pub fn cell_value(look: &Look, cell: &xlsx_look::Cell, data_only: bool) -> Value {
    if let (Some(f), false) = (&cell.formula, data_only) {
        return json!(format!("={f}"));
    }
    match &cell.kind {
        Kind::Empty => Value::Null,
        Kind::Str(t) => json!(t),
        Kind::Bool(b) => json!(b),
        Kind::Err(e) => json!(e),
        Kind::Num(n) => {
            if is_date_format(&look.xf(cell.style).numfmt)
                && let Some(t) = from_serial(*n)
            {
                return json!(time_text(&t));
            }
            if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.2e18 {
                json!(*n as i64)
            } else {
                json!(*n)
            }
        }
    }
}

fn sheet_value(look: &Look, sheet: &xlsx_look::Sheet, at: (u32, u32), data_only: bool) -> Value {
    sheet
        .cells
        .get(&at)
        .map_or(Value::Null, |c| cell_value(look, c, data_only))
}

fn max_row(sheet: &xlsx_look::Sheet) -> u32 {
    sheet.cells.keys().map(|k| k.0).max().unwrap_or(0)
}

/// `str(h).strip()` of a header cell, "" for an empty one.
fn header_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        other => py_str(other).trim().to_string(),
    }
}

/// The master's rows (`claims.read_sheet`): RETURN DELIVERED, the old Sheet1 and RETURN IN TRANSIT, each row by its
/// sheet's headers; rows with nothing in them left out.
pub struct Rows {
    pub cols: BTreeMap<String, usize>,
    pub cells: Vec<Vec<Value>>,
}

impl Rows {
    pub fn rows(&self) -> Vec<Row<'_>> {
        self.cells.iter().map(|c| Row::new(&self.cols, c)).collect()
    }

    /// The values of these columns of every row (pipeline `record_rules`' "rows").
    pub fn table(&self, columns: &[&str]) -> Value {
        Value::Array(
            self.rows()
                .iter()
                .map(|r| Value::Array(columns.iter().map(|c| r.get(c).clone()).collect()))
                .collect(),
        )
    }
}

fn filled(v: &Value) -> bool {
    !(v.is_null() || v.as_str() == Some(""))
}

/// `claims.read_sheet`.
pub fn read_sheet(path: &Path) -> Result<Rows> {
    let look = Look::read(path)?;
    let mut cols: BTreeMap<String, usize> = BTreeMap::new();
    let mut cells = Vec::new();
    for name in READ_SHEETS {
        let Some(sheet) = look.sheet(name) else { continue };
        let width = sheet.max_column();
        let headers: Vec<String> = (1..=width)
            .map(|c| header_text(&sheet_value(&look, sheet, (1, c), false)))
            .collect();
        for h in &headers {
            let n = cols.len();
            cols.entry(h.clone()).or_insert(n);
        }
        for r in 2..=max_row(sheet) {
            let values: Vec<Value> = (1..=width).map(|c| sheet_value(&look, sheet, (r, c), false)).collect();
            if !values.iter().any(filled) {
                continue;
            }
            let mut row = vec![Value::Null; cols.len()];
            for (h, v) in headers.iter().zip(values) {
                row[cols[h]] = v;
            }
            cells.push(row);
        }
    }
    let width = cols.len();
    for row in &mut cells {
        row.resize(width, Value::Null);
    }
    Ok(Rows { cols, cells })
}

/// `master_engine.data_book`: the data file when it has the sheet, else the master; None when neither has it.
fn data_book<'a>(sheet: &str, data: &'a Path, master: &'a Path) -> Option<(&'a Path, Look)> {
    for path in [data, master] {
        if path.exists()
            && let Ok(look) = Look::read(path)
            && look.sheet(sheet).is_some()
        {
            return Some((path, look));
        }
    }
    None
}

/// pipeline `input_log_spans`: the INPUT LOG coverage (first, last day of each input), sorted; None when it is not
/// readable.
pub fn input_log_spans(data: &Path, master: &Path) -> Option<Vec<(NaiveDate, NaiveDate)>> {
    let (_, look) = data_book(INPUT_LOG_SHEET, data, master)?;
    let sheet = look.sheet(INPUT_LOG_SHEET)?;
    let mut spans: Vec<(NaiveDate, NaiveDate)> = (2..=max_row(sheet))
        .filter_map(|r| {
            let a = as_date(&sheet_value(&look, sheet, (r, 5), false))?;
            let b = as_date(&sheet_value(&look, sheet, (r, 6), false))?;
            Some((a, b))
        })
        .collect();
    spans.sort();
    Some(spans)
}

/// pipeline `rtv_start`: where the returns report starts (the first gap in the coverage, at most `refresh` days
/// back).
pub fn rtv_start(today: NaiveDate, spans: &[(NaiveDate, NaiveDate)], refresh_days: i64) -> NaiveDate {
    let refresh = today - TimeDelta::days(refresh_days);
    let Some(first) = spans.first() else {
        return refresh;
    };
    let mut reach = first.1;
    for (start, end) in &spans[1..] {
        if *start > reach + TimeDelta::days(1) {
            break;
        }
        reach = reach.max(*end);
    }
    (reach + TimeDelta::days(1)).min(refresh)
}

/// pipeline `open_days`: created days of the returns still open (FINAL RETURN STATUS blank, its saved value);
/// None when the master is not readable.
pub fn open_days(master: &Path) -> Option<Vec<NaiveDate>> {
    let look = Look::read(master).ok()?;
    let mut days = Vec::new();
    for name in MASTER_SHEETS {
        let Some(sheet) = look.sheet(name) else { continue };
        let width = sheet.max_column();
        let head: Vec<String> = (1..=width)
            .map(|c| header_text(&sheet_value(&look, sheet, (1, c), true)))
            .collect();
        let at = |h: &str| head.iter().position(|x| x == h).map(|i| i as u32 + 1);
        let (Some(created), Some(fin)) = (at("Return Created Date"), at("FINAL RETURN STATUS")) else {
            return None;
        };
        for r in 2..=max_row(sheet) {
            let values: Vec<Value> = (1..=width).map(|c| sheet_value(&look, sheet, (r, c), true)).collect();
            if !values.iter().any(|v| !v.is_null()) {
                continue;
            }
            if txt(&values[(fin - 1) as usize]).is_empty() {
                days.push(as_date(&values[(created - 1) as usize]));
            }
        }
    }
    Some(days.into_iter().flatten().collect())
}

/// pipeline `cn_start`.
pub fn cn_start(today: NaiveDate, oldest: Option<NaiveDate>, cn_days: i64, cn_max: i64) -> NaiveDate {
    (today - TimeDelta::days(cn_days))
        .min(oldest.unwrap_or(today) - TimeDelta::days(30))
        .max(today - TimeDelta::days(cn_max))
}

/// The SRM ledger's first day (pipeline `fetch_all.srm`).
pub fn srm_start(today: NaiveDate, oldest: Option<NaiveDate>, days: i64, max_days: i64) -> NaiveDate {
    (today - TimeDelta::days(days))
        .min(oldest.unwrap_or(today))
        .max(today - TimeDelta::days(max_days))
}

/// `daily_reports._pick`: the saved files touching first..last, newest first, leaving out one that shares a day with
/// a newer one. `found`: (name, first, last) in the folder's name order.
pub fn pick_reports(
    found: &[(String, NaiveDate, NaiveDate)],
    first: NaiveDate,
    last: NaiveDate,
) -> Vec<(String, NaiveDate, NaiveDate)> {
    let mut sorted = found.to_vec();
    sorted.sort_by_key(|x| std::cmp::Reverse((x.2, x.1)));
    let mut out: Vec<(String, NaiveDate, NaiveDate)> = Vec::new();
    for (name, a, b) in sorted {
        if b < first || a > last || out.iter().any(|(_, x, y)| a <= *y && *x <= b) {
            continue;
        }
        out.push((name, a, b));
    }
    out
}

/// `daily_reports.missing_text`: days as short ranges ("01 Dec to 03 Dec, 05 Dec").
pub fn missing_text(days: &[NaiveDate]) -> String {
    let mut sorted = days.to_vec();
    sorted.sort();
    let mut runs: Vec<Vec<NaiveDate>> = Vec::new();
    for d in sorted {
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|l| d == *l + TimeDelta::days(1)) => run.push(d),
            _ => runs.push(vec![d]),
        }
    }
    runs.iter()
        .map(|r| {
            let a = r[0].format("%d %b").to_string();
            if r.len() == 1 {
                a
            } else {
                format!("{a} to {}", r[r.len() - 1].format("%d %b"))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// ------------------------------------------------------------------ saving as openpyxl saves

/// A value put into a cell by an edit.
#[derive(Clone, Debug, PartialEq)]
pub enum Put {
    Empty,
    Text(String),
    /// a day, its cell given the dd-mm-yyyy number format
    Day(NaiveDate),
}

/// Edits on an open workbook (openpyxl's `cell.value = ...`): the cell keeps its style, a day gets dd-mm-yyyy.
pub struct Editor<'a> {
    pub look: &'a mut Look,
    dated: HashMap<usize, usize>,
}

impl<'a> Editor<'a> {
    pub fn new(look: &'a mut Look) -> Self {
        Self {
            look,
            dated: HashMap::new(),
        }
    }

    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        self.look.sheets.iter().position(|s| s.name == name)
    }

    /// A cell's value as openpyxl gives it (formulas as their text).
    pub fn value(&self, sheet: usize, at: (u32, u32)) -> Value {
        sheet_value(&*self.look, &self.look.sheets[sheet], at, false)
    }

    fn new_style(&mut self, xf: Xf) -> usize {
        if let Some(i) = self.look.xfs.iter().position(|x| *x == xf) {
            return i;
        }
        self.look.xfs.push(xf);
        self.look.xfs.len() - 1
    }

    pub fn put(&mut self, sheet: usize, at: (u32, u32), v: &Put) {
        let style = self.look.sheets[sheet].cells.get(&at).map_or(0, |c| c.style);
        let (kind, style) = match v {
            Put::Empty => (Kind::Empty, style),
            Put::Text(t) => (Kind::Str(t.clone()), style),
            Put::Day(d) => {
                let style = match self.dated.get(&style) {
                    Some(&s) => s,
                    None => {
                        let mut xf = self.look.xf(style);
                        xf.numfmt = DATE_FORMAT.into();
                        let s = self.new_style(xf);
                        self.dated.insert(style, s);
                        s
                    }
                };
                (Kind::Num(day_serial(*d)), style)
            }
        };
        self.look.sheets[sheet].cells.insert(
            at,
            xlsx_look::Cell {
                style,
                kind,
                formula: None,
            },
        );
    }

    /// A header cell in a new column with the font of A1 (pickup.py `ws.cell(1, n, name).font = copy(A1.font)`).
    pub fn add_header(&mut self, sheet: usize, col: u32, name: &str) {
        let font: LookFont = self.look.cell_xf(&self.look.sheets[sheet], (1, 1)).font;
        let style = self.new_style(Xf {
            numfmt: "General".into(),
            font,
            ..Xf::default()
        });
        self.look.sheets[sheet].cells.insert(
            (1, col),
            xlsx_look::Cell {
                style,
                kind: Kind::Str(name.into()),
                formula: None,
            },
        );
    }
}

/// A formula's saved value as rust_xlsxwriter writes it.
fn saved_text(k: &Kind) -> String {
    match k {
        Kind::Empty => String::new(),
        Kind::Str(t) | Kind::Err(t) => t.clone(),
        Kind::Num(n) => format!("{n}"),
        Kind::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
    }
}

/// "A1:BZ500" as 0-based (first row, first column, last row, last column).
fn range_of(r: &str) -> Option<(u32, u16, u32, u16)> {
    let (a, b) = r.split_once(':').unwrap_or((r, r));
    let (r1, c1) = xlsx_look::cell_at(a.trim_matches('$').replace('$', "").as_str())?;
    let (r2, c2) = xlsx_look::cell_at(b.trim_matches('$').replace('$', "").as_str())?;
    Some((
        r1.checked_sub(1)?,
        u16::try_from(c1.checked_sub(1)?).ok()?,
        r2.checked_sub(1)?,
        u16::try_from(c2.checked_sub(1)?).ok()?,
    ))
}

fn copy_sheet(ws: &mut Worksheet, look: &Look, sheet: &xlsx_look::Sheet, keep_values: bool) -> Result<()> {
    let mut formats: HashMap<usize, Format> = HashMap::new();
    let mut fmt = |i: usize| -> Format { formats.entry(i).or_insert_with(|| look.xf(i).format()).clone() };
    for (&(r, c), cell) in &sheet.cells {
        let f = fmt(cell.style);
        let (r, c) = (r - 1, u16::try_from(c - 1).unwrap_or(0));
        if let Some(formula) = &cell.formula {
            let result = if keep_values {
                saved_text(&cell.kind)
            } else {
                String::new()
            };
            ws.write_formula_with_format(r, c, Formula::new(format!("={formula}")).set_result(result), &f)?;
            continue;
        }
        match &cell.kind {
            Kind::Empty => {
                if cell.style != 0 {
                    ws.write_blank(r, c, &f)?;
                }
            }
            Kind::Str(t) | Kind::Err(t) => {
                ws.write_string_with_format(r, c, t, &f)?;
            }
            Kind::Num(n) => {
                ws.write_number_with_format(r, c, *n, &f)?;
            }
            Kind::Bool(b) => {
                ws.write_boolean_with_format(r, c, *b, &f)?;
            }
        }
    }
    for (&c, col) in &sheet.cols {
        let c = u16::try_from(c - 1).unwrap_or(0);
        if let Some(w) = col.width {
            ws.set_column_width_pixels(c, xlsx_look::pixels(w))?;
        }
        if let Some(st) = col.style.filter(|s| *s != 0) {
            ws.set_column_format(c, &fmt(st))?;
        }
    }
    if let Some(p) = &sheet.pane
        && (p.state == "frozen" || p.state == "frozenSplit")
    {
        ws.set_freeze_panes(p.y, u16::try_from(p.x).unwrap_or(0))?;
    }
    if let Some((r1, c1, r2, c2)) = sheet.filter.as_deref().and_then(range_of) {
        ws.autofilter(r1, c1, r2, c2)?;
    }
    Ok(())
}

/// A workbook written again from what it holds (openpyxl's load and save): every cell with its style, the column
/// widths and formats, the frozen pane and the filter; a formula with its saved value when `keep_values`
/// (`master_engine.resave`), else without (a plain openpyxl save). `extra` adds sheets after the copied ones.
pub fn write_look(
    path: &Path,
    look: &Look,
    keep_values: bool,
    extra: impl FnOnce(&mut Workbook) -> Result<()>,
) -> Result<()> {
    let mut wb = Workbook::new();
    for sheet in &look.sheets {
        let ws = wb.add_worksheet().set_name(&sheet.name)?.set_formula_result_default("");
        copy_sheet(ws, look, sheet, keep_values)?;
    }
    extra(&mut wb)?;
    wb.save(path).with_context(|| format!("saving {}", path.display()))?;
    Ok(())
}

/// `master_engine.resave` after `edit`: the master opened, edited and saved with its formulas' saved values kept.
pub fn resave(path: &Path, edit: impl FnOnce(&mut Editor) -> Result<()>) -> Result<()> {
    let mut look = Look::read(path)?;
    {
        let mut ed = Editor::new(&mut look);
        edit(&mut ed)?;
    }
    write_look(path, &look, true, |_| Ok(()))
}

/// The row sheets of the master in `master_sheets` order: (index in the workbook, header name -> column, 1-based),
/// headers read as `{str(c.value).strip(): c.column for c in ws[1] if c.value}`.
fn master_heads(ed: &Editor) -> Vec<(usize, HashMap<String, u32>)> {
    MASTER_SHEETS
        .iter()
        .filter_map(|name| ed.sheet_index(name))
        .map(|i| {
            let sheet = &ed.look.sheets[i];
            let mut head = HashMap::new();
            for c in 1..=sheet.max_column() {
                let v = ed.value(i, (1, c));
                if ajio_truthy(&v) {
                    head.insert(header_text(&v), c);
                }
            }
            (i, head)
        })
        .collect()
}

/// Python's truth of a cell value.
fn ajio_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(t) => !t.is_empty(),
        _ => true,
    }
}

// ------------------------------------------------------------------ inputs.py

static TAGS: LazyLock<Regex> = LazyLock::new(|| re(r"<[^>]+>"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));

/// `inputs.plain`: a portal comment as plain text.
pub fn plain(v: &Value) -> String {
    let t = TAGS
        .replace_all(&or_text(v), " ")
        .replace("&nbsp;", " ")
        .replace('\u{a0}', " ");
    SPACES.replace_all(&t, " ").trim().to_string()
}

/// `inputs.is_seller`.
pub fn is_seller(c: &Value, seller_id: &str) -> bool {
    or_text(&c["authorType"]).to_uppercase() == "SELLER" || s(&c["authorId"]) == seller_id
}

/// `inputs.sorted_comments`: by createdAt as text, stably.
pub fn sorted_comments(t: &Value) -> Vec<Value> {
    let mut cs: Vec<Value> = t["comments"].as_array().cloned().unwrap_or_default();
    cs.sort_by_key(|c| or_text(&c["createdAt"]));
    cs
}

/// A JSON value as the cell `write_sheets` writes for it.
pub fn json_cell(v: &Value) -> XCell {
    match v {
        Value::Null => XCell::Empty,
        Value::Bool(b) => XCell::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => XCell::Int(i),
            _ => XCell::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(t) => XCell::Text(t.clone()),
        other => XCell::Text(py_str(other)),
    }
}

fn row_of(columns: &[&str], rec: &Value) -> Vec<XCell> {
    columns.iter().map(|c| json_cell(&rec[*c])).collect()
}

/// `inputs.ticket_sheets`: the Tickets and Comments sheets of the SPF tickets read.
pub fn ticket_sheets(details: &[Value], seller_id: &str) -> Vec<XSheet> {
    let (mut tickets, mut comments) = (Vec::new(), Vec::new());
    for t in details {
        let od = if ajio_truthy_json(&t["orderDetails"]) {
            t["orderDetails"].clone()
        } else {
            json!({})
        };
        let cs = sorted_comments(t);
        let last = cs.last().cloned().unwrap_or_else(|| json!({}));
        let or = |a: &Value, b: &Value| -> Value { if ajio_truthy_json(a) { a.clone() } else { b.clone() } };
        let mut rec = serde_json::Map::new();
        rec.insert("ticketId".into(), json!(or_text(&t["ticketId"])));
        rec.insert("createdDate".into(), t["createdDate"].clone());
        rec.insert("status".into(), t["status"].clone());
        rec.insert("ticketType".into(), t["ticketType"].clone());
        rec.insert("issueType".into(), or(&t["issueType"], &t["category"]));
        rec.insert("subIssueType".into(), or(&t["subIssueType"], &t["subCategory"]));
        rec.insert("issueTitle".into(), or(&t["issueTitle"], &t["subject"]));
        rec.insert("storeName".into(), t["storeName"].clone());
        rec.insert("orderId".into(), t["orderId"].clone());
        rec.insert("lastUpdatedOn".into(), t["lastUpdatedOn"].clone());
        rec.insert("resolution".into(), t["resolution"].clone());
        rec.insert("resolvedDate".into(), t["resolvedDate"].clone());
        for k in ORDER_DETAIL_KEYS {
            rec.insert(k.into(), od[k].clone());
        }
        rec.insert("commentsTotal".into(), json!(cs.len()));
        rec.insert("lastCommentBy".into(), or(&last["authorName"], &last["authorType"]));
        rec.insert(
            "lastCommentType".into(),
            if !cs.is_empty() && is_seller(&last, seller_id) {
                json!("SELLER")
            } else if cs.is_empty() {
                Value::Null
            } else {
                last["authorType"].clone()
            },
        );
        rec.insert("lastCommentAt".into(), last["createdAt"].clone());
        rec.insert(
            "lastCommentText".into(),
            if cs.is_empty() {
                Value::Null
            } else {
                json!(plain(&last["content"]))
            },
        );
        tickets.push(row_of(&TICKET_COLUMNS, &Value::Object(rec)));
        for (seq, c) in cs.iter().enumerate() {
            let rec = json!({
                "ticketId": or_text(&t["ticketId"]), "status": t["status"], "seq": seq + 1,
                "side": if is_seller(c, seller_id) { "SELLER" } else { "AJIO" }, "authorType": c["authorType"],
                "authorName": c["authorName"], "createdAt": c["createdAt"], "content": plain(&c["content"]),
            });
            comments.push(row_of(&COMMENT_COLUMNS, &rec));
        }
    }
    vec![
        XSheet {
            name: "Tickets".into(),
            headers: TICKET_COLUMNS.iter().map(|c| (*c).to_string()).collect(),
            rows: tickets,
        },
        XSheet {
            name: "Comments".into(),
            headers: COMMENT_COLUMNS.iter().map(|c| (*c).to_string()).collect(),
            rows: comments,
        },
    ]
}

fn ajio_truthy_json(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// pipeline `spf_ticket_details`' ids: the SPF tickets of the list.
pub fn spf_ids(listed: &[Value]) -> Vec<String> {
    listed
        .iter()
        .filter(|t| or_text(&t["ticketType"]).trim().to_uppercase() == "SPF")
        .map(|t| s(&t["ticketId"]))
        .collect()
}

/// pipeline `spf_ticket_details`' error naming the SPF tickets whose details were not read (None when all were).
pub fn unread_error(ids: &[String], details: &[Value]) -> Option<String> {
    let read: HashSet<String> = details.iter().map(|d| s(&d["ticketId"])).collect();
    let missing: Vec<&String> = ids.iter().filter(|i| !read.contains(*i)).collect();
    if missing.is_empty() {
        return None;
    }
    let shown: Vec<&str> = missing.iter().take(10).map(|m| m.as_str()).collect();
    Some(format!(
        "AJIO tickets: {} of {} SPF tickets' details not read ({}{})",
        missing.len(),
        ids.len(),
        shown.join(", "),
        if missing.len() > 10 { " ..." } else { "" }
    ))
}

// ------------------------------------------------------------------ claims.row_facts

/// `claims.row_facts`, in its order.
pub fn row_facts(r: &Row) -> Vec<(&'static str, Value)> {
    let d = |c: &str| {
        as_date(r.get(c))
            .map(|x| x.format("%d-%m-%Y").to_string())
            .unwrap_or_default()
    };
    let mut delivered = d("Return Delivered Date");
    if delivered.is_empty() {
        delivered = d("Delivery Challan Date");
    }
    vec![
        ("return_order", json!(r.txt("RETURN ORDER NUMBER"))),
        ("return_awb", json!(r.txt("Return AWB No"))),
        ("return_carrier", json!(r.txt("Return Carrier Name"))),
        ("return_created", json!(d("Return Created Date"))),
        ("return_status", json!(r.txt("Return Status"))),
        ("ajio_3pl_status", json!(r.txt("3PL Delivery Status"))),
        ("marked_delivered_on", json!(delivered)),
        ("delivery_challan", json!(r.txt("Delivery Challan No"))),
        ("invoice", json!(r.txt("FWD B2B INVOICE No"))),
        ("invoice_amount", json!(amount(r.get("FWD B2B Invoice Amt")))),
        ("sku", json!(r.txt("SELLER SKU"))),
        ("forward_awb", json!(r.txt("FWD AWB"))),
        ("dispatched_on", json!(d("DISPATCH DATE"))),
        ("g4_paid", json!(amount(r.get("G4 PAYMENT")))),
        ("ic_reversed", json!(amount(r.get("IC REVERSE")))),
        ("received_in_warehouse", json!(ajio_spf::is_received(r))),
        ("oms_status", json!(r.txt("OMSGURU STATUS"))),
        ("courier_pickup", json!(r.txt("COURIER PICKUP"))),
        ("courier_pickup_date", json!(d("PICKUP DATE"))),
        ("courier_status", json!(r.txt("COURIER STATUS"))),
    ]
}

fn fact<'a>(facts: &'a [(&str, Value)], k: &str) -> &'a Value {
    facts.iter().find(|(n, _)| *n == k).map_or(&Value::Null, |(_, v)| v)
}

/// Python's `json.dumps(value, ensure_ascii=False)` of one value (floats as repr).
fn py_json(v: &Value) -> String {
    match v {
        Value::Number(n) if n.is_f64() => py_float(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// `json.dumps(facts, ensure_ascii=False, indent=1)`.
pub fn facts_json(facts: &[(&str, Value)]) -> String {
    if facts.is_empty() {
        return "{}".into();
    }
    let items: Vec<String> = facts
        .iter()
        .map(|(k, v)| format!(" {}: {}", py_json(&json!(k)), py_json(v)))
        .collect();
    format!("{{\n{}\n}}", items.join(",\n"))
}

// ------------------------------------------------------------------ OMSGuru lookups (pipeline.oms_lookup)

/// The returns looked up in OMSGuru: every return not received or cancelled created in the last `days`, and every
/// row without a forward AWB; one per (return order, SKU).
pub fn oms_wanted(rows: &[Row], today: NaiveDate, days: i64) -> Vec<Value> {
    let oldest = today - TimeDelta::days(days);
    let (mut wanted, mut seen) = (Vec::new(), HashSet::new());
    for r in rows {
        let created = as_date(r.get("Return Created Date"));
        let open = !ajio_spf::is_received(r) && !ajio_spf::is_cancelled(r) && created.is_some_and(|c| c >= oldest);
        if !open && !r.txt("FWD AWB").is_empty() {
            continue;
        }
        let f = row_facts(r);
        let key = (
            fact(&f, "return_order").as_str().unwrap_or("").to_string(),
            fact(&f, "sku").as_str().unwrap_or("").to_string(),
        );
        if !seen.insert(key) {
            continue;
        }
        wanted.push(json!({
            "return_order": fact(&f, "return_order"), "return_awb": fact(&f, "return_awb"),
            "forward_awb": fact(&f, "forward_awb"), "sku": fact(&f, "sku"), "invoice": fact(&f, "invoice"),
            "order_id": r.txt("FWD Seller Order ID"),
        }));
    }
    wanted
}

/// What OMSGuru's lookups changed in the master: the forward AWB and carrier where blank, the OMSGuru status of
/// returns not received; (forward AWBs, statuses) written. `found`: (return, {status, forward_awb, carrier,
/// received_row}).
pub fn oms_apply(master: &Path, found: &[(Value, Value)]) -> Result<(usize, usize)> {
    let by_key: HashMap<(String, String), &Value> = found
        .iter()
        .map(|(ret, res)| ((or_text(&ret["return_order"]), or_text(&ret["sku"])), res))
        .collect();
    let (mut awbs, mut statuses) = (0, 0);
    resave(master, |ed| {
        const NEED: [&str; 6] = [
            "RETURN ORDER NUMBER",
            "SELLER SKU",
            "FWD AWB",
            "FWD Carrier Name",
            "OMSGURU STATUS",
            "MANUAL RETURN STATUS",
        ];
        for (i, head) in master_heads(ed) {
            if NEED.iter().any(|h| !head.contains_key(*h)) {
                bail!(
                    "Master {} lacks one of ({})",
                    ed.look.sheets[i].name,
                    NEED.iter().map(|h| format!("'{h}'")).collect::<Vec<_>>().join(", ")
                );
            }
            let col = |h: &str| head[h];
            for r in 2..=max_row(&ed.look.sheets[i]) {
                let key = (
                    txt(&ed.value(i, (r, col("RETURN ORDER NUMBER")))),
                    txt(&ed.value(i, (r, col("SELLER SKU")))),
                );
                let Some(res) = by_key.get(&key) else { continue };
                let fwd = or_text(&res["forward_awb"]);
                if !fwd.is_empty() && txt(&ed.value(i, (r, col("FWD AWB")))).is_empty() {
                    ed.put(i, (r, col("FWD AWB")), &Put::Text(fwd));
                    let carrier = or_text(&res["carrier"]);
                    if !carrier.is_empty() && txt(&ed.value(i, (r, col("FWD Carrier Name")))).is_empty() {
                        ed.put(i, (r, col("FWD Carrier Name")), &Put::Text(carrier));
                    }
                    awbs += 1;
                }
                let current = txt(&ed.value(i, (r, col("OMSGURU STATUS"))));
                let status = or_text(&res["status"]);
                if !status.is_empty()
                    && !ajio_truthy_json(&res["received_row"])
                    && !current.to_uppercase().contains("RECEIVED")
                    && txt(&ed.value(i, (r, col("MANUAL RETURN STATUS")))).to_uppercase() != "RETURN RECEIVED"
                    && current != status
                {
                    ed.put(i, (r, col("OMSGURU STATUS")), &Put::Text(status));
                    statuses += 1;
                }
            }
        }
        Ok(())
    })?;
    Ok((awbs, statuses))
}

/// The receipts OMSGuru shows, as the sheet the master build reads (AJIO RETURN SHEET OMS GURU - LIVE.xlsx).
pub fn received_sheet(received: &[Value]) -> XSheet {
    XSheet {
        name: "Sheet1".into(),
        headers: OMS_COLUMNS.iter().map(|c| (*c).to_string()).collect(),
        rows: received.iter().map(|r| row_of(&OMS_COLUMNS, r)).collect(),
    }
}

// ------------------------------------------------------------------ courier pickup (pickup.py)

pub const PICKED: &str = "PICKED UP";
pub const NOT_PICKED: &str = "NOT PICKED UP";
pub const CANCELLED: &str = "PICKUP CANCELLED";
pub const FAILED: &str = "PICKUP FAILED";
pub const NO_TRACKING: &str = "NO TRACKING";
const PICKUP_COLUMNS: [&str; 6] = [
    "COURIER PICKUP",
    "PICKUP DATE",
    "COURIER STATUS",
    "COURIER UPDATED",
    "FWD COURIER STATUS",
    "FWD COURIER UPDATED",
];
const NOT_FOUND: &str = "NOT_FOUND";
const NOT_FOUND_AFTER_DAYS: i64 = 60;
pub const SKIP_REASONS: [&str; 4] = [
    "return settled",
    "return not found (weekly)",
    "forward final",
    "forward not found (weekly)",
];

static FINAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)deliver|dlvd|rto|returned|cancel"));
static FWD_DONE_TEXT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^returned\b|back to origin|rto ?deliver"));
static PRE_PICKUP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)out ?(for|to) ?p|pick ?up (attempt|fail|sched|cancel|reschedul)|data received|manifest|soft ?data|booked|not picked|cancel",
    )
});
static TEXT_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (re(r"(?i)cancel"), CANCELLED),
        (
            re(r"(?i)pick ?up (attempt|fail)|not picked|unable to pick|wrong pincode|customer (not|refus)"),
            FAILED,
        ),
        (
            re(r"(?i)out (to|for) p/?u|out ?for ?pick|pick ?up sched|pending pick"),
            NOT_PICKED,
        ),
        (
            re(
                r"(?i)picked|in ?transit|dlvd|deliver|received|returned|rto|bag|hub|dispatched|connected|prod_replaced|reached",
            ),
            PICKED,
        ),
    ]
});
static AJIO_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (re(r"(?i)cancel"), CANCELLED),
        (re(r"(?i)picked|intransit|in transit|delivered|delayed"), PICKED),
    ]
});

/// What the pickup check reads of one courier answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tracked {
    pub ok: bool,
    pub status: String,
    pub status_raw: String,
    pub status_detail: String,
    pub last_update: String,
    pub error: String,
    /// (timestamp, status, remark)
    pub events: Vec<(String, String, String)>,
}

impl Tracked {
    pub fn of(t: &awb::Track) -> Self {
        Self {
            ok: t.ok,
            status: t.status.clone(),
            status_raw: t.status_raw.clone(),
            status_detail: t.status_detail.clone(),
            last_update: t.last_update.clone(),
            error: t.error.clone(),
            events: t
                .events
                .iter()
                .map(|e| (e.timestamp.clone(), e.status.clone(), e.remark.clone()))
                .collect(),
        }
    }

    /// As the Python run recorded it (pickup `_record`).
    pub fn from_json(v: &Value) -> Self {
        let t = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Self {
            ok: v["ok"].as_bool().unwrap_or(false),
            status: t("status"),
            status_raw: t("status_raw"),
            status_detail: t("status_detail"),
            last_update: t("last_update"),
            error: t("error"),
            events: v["events"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    let p = |i: usize| e[i].as_str().unwrap_or("").to_string();
                    (p(0), p(1), p(2))
                })
                .collect(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"ok": self.ok, "status": self.status, "status_raw": self.status_raw,
               "status_detail": self.status_detail, "last_update": self.last_update, "error": self.error,
               "events": self.events.iter().map(|(a, b, c)| json!([a, b, c])).collect::<Vec<_>>()})
    }

    /// `res.status_raw or res.status or res.error`.
    fn shown(&self) -> String {
        [&self.status_raw, &self.status, &self.error]
            .into_iter()
            .find(|x| !x.is_empty())
            .cloned()
            .unwrap_or_default()
    }
}

fn by_text(rules: &[(Regex, &'static str)], texts: &[&str]) -> Option<&'static str> {
    for t in texts {
        for (p, v) in rules {
            if !t.is_empty() && p.is_match(t) {
                return Some(v);
            }
        }
    }
    None
}

/// pickup `verdict`: the courier's answer (else AJIO's own 3PL status) as a pickup verdict.
pub fn verdict(res: Option<&Tracked>, ajio_status: &str) -> &'static str {
    const WAITING: [&str; 3] = [awb::PENDING, "RETURN_PENDING", awb::OUT_FOR_PICKUP];
    const MOVED: [&str; 11] = [
        awb::PICKED_UP,
        "RETURN_PICKED_UP",
        awb::IN_TRANSIT,
        "RETURN_IN_TRANSIT",
        awb::OUT_FOR_DELIVERY,
        "RETURN_OUT_FOR_DELIVERY",
        awb::DELIVERED,
        awb::RETURN_DELIVERED,
        awb::RTO,
        awb::UNDELIVERED,
        awb::LOST,
    ];
    if let Some(r) = res
        && r.ok
        && r.status != NOT_FOUND
        && r.status != awb::UNKNOWN
    {
        if r.status == awb::PICKUP_FAILED {
            return FAILED;
        }
        if r.status == awb::CANCELLED {
            return CANCELLED;
        }
        if WAITING.contains(&r.status.as_str()) {
            return NOT_PICKED;
        }
        if MOVED.contains(&r.status.as_str()) {
            return PICKED;
        }
    }
    if let Some(r) = res.filter(|r| r.ok)
        && let Some(v) = by_text(&TEXT_RULES, &[&r.status_raw, &r.status_detail])
    {
        return v;
    }
    by_text(&AJIO_RULES, &[ajio_status]).unwrap_or(NO_TRACKING)
}

/// pickup `as_date`: the day of a courier time ("YYYY-MM-DD..." first 10 characters).
fn iso_day(v: &str) -> Option<NaiveDate> {
    let head: String = v.chars().take(10).collect();
    NaiveDate::parse_from_str(&head, "%Y-%m-%d")
        .ok()
        .filter(|_| head.len() == 10)
}

/// pickup `pickup_date`: the first scan after which the courier had the parcel.
pub fn pickup_date(res: Option<&Tracked>) -> Option<NaiveDate> {
    let mut events: Vec<&(String, String, String)> = res.map(|r| r.events.iter().collect()).unwrap_or_default();
    events.sort_by(|a, b| a.0.cmp(&b.0));
    events
        .into_iter()
        .find(|(t, st, rm)| !t.is_empty() && !PRE_PICKUP.is_match(&format!("{st} {rm}")))
        .and_then(|(t, _, _)| iso_day(t))
}

fn settled(r: &Row) -> bool {
    let cp = r.txt("COURIER PICKUP");
    cp == CANCELLED || (cp == PICKED && FINAL.is_match(&r.txt("COURIER STATUS")))
}

fn fwd_final(r: &Row) -> bool {
    let t = r.txt("FWD COURIER STATUS");
    !t.is_empty() && ([awb::DELIVERED, awb::CANCELLED].contains(&awb::classify(&[&t])) || FWD_DONE_TEXT.is_match(&t))
}

/// zlib's CRC-32.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// pickup `weekly`: the one weekday this AWB is tried again.
pub fn weekly(awb: &str, today: NaiveDate) -> bool {
    crc32(awb.as_bytes()) % 7 == today.weekday().num_days_from_monday()
}

fn old_not_found(r: &Row, today: NaiveDate) -> bool {
    r.txt("COURIER STATUS") == NOT_FOUND
        && as_date(r.get("Return Created Date")).is_some_and(|c| (today - c).num_days() > NOT_FOUND_AFTER_DAYS)
}

/// What the pickup check tracks: (AWB, courier) in order, the old "not found" return AWBs left out, and how many
/// were left out by reason (pickup `plan`).
pub struct PickupPlan {
    pub jobs: Vec<(String, String)>,
    pub stale: HashSet<String>,
    pub skipped: Vec<(&'static str, i64)>,
}

impl PickupPlan {
    pub fn to_json(&self) -> Value {
        let mut stale: Vec<&String> = self.stale.iter().collect();
        stale.sort();
        json!({"jobs": self.jobs.iter().map(|(a, p)| json!([a, p])).collect::<Vec<_>>(), "stale": stale,
               "skipped": self.skipped.iter().map(|(k, v)| ((*k).to_string(), json!(v))).collect::<serde_json::Map<_, _>>()})
    }
}

/// pickup `plan`.
pub fn pickup_plan(rows: &[Row], today: NaiveDate) -> PickupPlan {
    let (mut jobs, mut seen, mut stale) = (Vec::new(), HashSet::new(), HashSet::new());
    let mut skipped: Vec<(&'static str, i64)> = SKIP_REASONS.iter().map(|k| (*k, 0)).collect();
    let mut skip = |k: usize| skipped[k].1 += 1;
    let open: Vec<&Row> = rows.iter().filter(|r| !ajio_spf::is_received(r)).collect();
    for r in &open {
        let awb = r.txt("Return AWB No");
        if awb.is_empty() || seen.contains(&awb) {
            continue;
        }
        if settled(r) {
            skip(0);
        } else if old_not_found(r, today) && !weekly(&awb, today) {
            skip(1);
            stale.insert(awb);
        } else {
            seen.insert(awb.clone());
            jobs.push((awb, r.txt("Return Carrier Name")));
        }
    }
    for r in &open {
        let fwd = r.txt("FWD AWB");
        if fwd.is_empty() || seen.contains(&fwd) {
            continue;
        }
        seen.insert(fwd.clone());
        if fwd_final(r) {
            skip(2);
        } else if r.txt("FWD COURIER STATUS") == NOT_FOUND && !weekly(&fwd, today) {
            skip(3);
        } else {
            jobs.push((fwd, r.txt("FWD Carrier Name")));
        }
    }
    let tracked: HashSet<&String> = jobs.iter().map(|(a, _)| a).collect();
    stale.retain(|a| !tracked.contains(a));
    PickupPlan { jobs, stale, skipped }
}

/// pickup `check`'s writing: the courier columns of every return not received, from the answers `results` (AWB ->
/// answer); the counts by verdict ("tracked" first).
pub fn pickup_apply(
    master: &Path,
    results: &HashMap<String, Tracked>,
    stale: &HashSet<String>,
) -> Result<Vec<(String, i64)>> {
    let mut counts: Vec<(String, i64)> = vec![("tracked".into(), results.len() as i64)];
    counts.extend(
        [PICKED, NOT_PICKED, CANCELLED, FAILED, NO_TRACKING]
            .iter()
            .map(|k| ((*k).to_string(), 0)),
    );
    resave(master, |ed| {
        for (i, mut head) in master_heads(ed) {
            for name in PICKUP_COLUMNS {
                if !head.contains_key(name) {
                    let col = ed.look.sheets[i].max_column() + 1;
                    ed.add_header(i, col, name);
                    head.insert(name.into(), col);
                }
            }
            let at = |h: &str| head.get(h).copied();
            let need = |h: &str| at(h).ok_or_else(|| anyhow!("'{h}'"));
            for r in 2..=max_row(&ed.look.sheets[i]) {
                let vals: Vec<Value> = ["OMSGURU STATUS", "MANUAL RETURN STATUS"]
                    .iter()
                    .map(|h| at(h).map_or(Value::Null, |c| ed.value(i, (r, c))))
                    .collect();
                let cols: BTreeMap<String, usize> =
                    BTreeMap::from([("OMSGURU STATUS".into(), 0), ("MANUAL RETURN STATUS".into(), 1)]);
                if ajio_spf::is_received(&Row::new(&cols, &vals)) {
                    continue;
                }
                let awb = txt(&ed.value(i, (r, need("Return AWB No")?)));
                let ajio = at("3PL Delivery Status").map_or(String::new(), |c| txt(&ed.value(i, (r, c))));
                let res = results.get(&awb);
                let cp = need("COURIER PICKUP")?;
                if stale.contains(&awb) {
                    ed.put(i, (r, cp), &Put::Text(verdict(None, &ajio).into()));
                    ed.put(i, (r, need("PICKUP DATE")?), &Put::Empty);
                } else if !awb.is_empty() && (res.is_some() || txt(&ed.value(i, (r, cp))).is_empty()) {
                    let v = verdict(res, &ajio);
                    ed.put(i, (r, cp), &Put::Text(v.into()));
                    let day = if v == PICKED { pickup_date(res) } else { None };
                    ed.put(i, (r, need("PICKUP DATE")?), &day.map_or(Put::Empty, Put::Day));
                    let status = res.map_or(ajio.clone(), Tracked::shown);
                    ed.put(i, (r, need("COURIER STATUS")?), &Put::Text(status));
                    let updated = res.and_then(|x| iso_day(&x.last_update));
                    ed.put(i, (r, need("COURIER UPDATED")?), &updated.map_or(Put::Empty, Put::Day));
                }
                if let Some(c) = at("FWD AWB")
                    && let Some(fwd) = results.get(&txt(&ed.value(i, (r, c))))
                {
                    ed.put(i, (r, need("FWD COURIER STATUS")?), &Put::Text(fwd.shown()));
                    let updated = iso_day(&fwd.last_update);
                    ed.put(
                        i,
                        (r, need("FWD COURIER UPDATED")?),
                        &updated.map_or(Put::Empty, Put::Day),
                    );
                }
                let v = txt(&ed.value(i, (r, cp)));
                if let Some(c) = counts.iter_mut().skip(1).find(|(k, _)| *k == v) {
                    c.1 += 1;
                }
            }
        }
        Ok(())
    })?;
    Ok(counts)
}

/// The counts as the summary and dashboard read them (a dict in its order).
pub fn counts_json(counts: &[(String, i64)]) -> Value {
    Value::Object(counts.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
}

// ------------------------------------------------------------------ raising (pipeline.raise_tickets)

/// The AJIO calls raising needs.
pub trait SpfPortal {
    fn return_tickets(&self, return_order: &str) -> Result<Vec<Value>>;
    fn return_order(&self, return_order: &str, pob_id: &str) -> Result<Option<Value>>;
    fn create_spf(&self, payload: &Value) -> Result<String>;
    /// AJIO may have made it (the answer was lost): never sent again.
    fn unsure(&self, e: &anyhow::Error) -> bool;
    fn pause(&self, secs: f64);
}

/// pipeline `posted`.
pub fn posted(rec: &Value) -> bool {
    ajio_spf::posted(rec)
}

/// pipeline `raise_tickets`: one SPF ticket per item of each candidate return.
#[allow(clippy::too_many_arguments)]
pub fn raise_tickets(
    cands: &[Candidate],
    rows: &[Row],
    portal: Option<&dyn SpfPortal>,
    dry: bool,
    lookup_failed: &HashSet<String>,
    cap: usize,
    payload: &dyn Fn(&Value, &Value, &str, &str, &str) -> Value,
) -> Vec<Value> {
    let mut done: Vec<Value> = Vec::new();
    for cand in cands {
        let first = &rows[cand.rows[0]];
        let f = row_facts(first);
        let skus: Vec<String> = cand.rows.iter().map(|&i| rows[i].txt("SELLER SKU")).collect();
        let mut rec = json!({
            "return_order": cand.return_order, "pob": cand.pob, "type": cand.sub, "reason": cand.reason,
            "awb": fact(&f, "return_awb"), "invoice": fact(&f, "invoice"), "amount": fact(&f, "invoice_amount"),
            "sku": skus.join(", "), "ticket": "", "result": "",
        });
        if lookup_failed.contains(&cand.return_order) {
            rec["result"] = json!("skipped (OMSGuru lookup failed)");
            done.push(rec);
            continue;
        }
        if done
            .iter()
            .filter(|d| posted(d) || d["result"].as_str() == Some("dry-run"))
            .count()
            >= cap
        {
            rec["result"] = json!("over daily cap");
            done.push(rec);
            continue;
        }
        let Some(client) = portal.filter(|_| !dry) else {
            rec["result"] = json!(if dry { "dry-run" } else { "skipped (AJIO not logged in)" });
            done.push(rec);
            continue;
        };
        let mut attempt = || -> Result<()> {
            let existing = client.return_tickets(&cand.return_order)?;
            let bare: Vec<&Value> = existing
                .iter()
                .filter(|t| !ultron_portals::ajio::claims_item(std::slice::from_ref(*t), &json!({})).is_empty())
                .collect();
            if !bare.is_empty() {
                let ids: Vec<String> = existing.iter().map(|t| s(&t["ticketId"])).collect();
                rec["result"] = json!("already has ticket");
                rec["ticket"] = json!(ids.join(", "));
                return Ok(());
            }
            let ro = client.return_order(&cand.return_order, &cand.pob)?;
            let items: Vec<Value> = ro
                .as_ref()
                .and_then(|r| r["returnOrderItems"].as_array().cloned())
                .unwrap_or_default();
            let Some(ro) = ro.filter(|_| !items.is_empty()) else {
                rec["result"] = json!("return order not found on portal");
                return Ok(());
            };
            let sub = if s(&ro["returnStatus"]).to_uppercase() == "RETURN_DELIVERED" {
                DISPUTE
            } else {
                cand.sub
            };
            let text = ajio_spf::describe(cand, rows);
            let (mut made, mut have, mut failed) = (Vec::<String>::new(), Vec::<String>::new(), Vec::<String>::new());
            let mut by_sku = serde_json::Map::new();
            for item in &items {
                let on = ultron_portals::ajio::claims_item(&existing, item);
                if !on.is_empty() {
                    have.extend(on);
                    continue;
                }
                let product = &item["product"];
                let what = if ajio_truthy_json(&product["sellerSkuId"]) {
                    s(&product["sellerSkuId"])
                } else {
                    s(&item["returnItemId"])
                };
                match client.create_spf(&payload(&ro, item, sub, &text, &cand.pob)) {
                    Ok(tid) => {
                        made.push(tid.clone());
                        by_sku.insert(txt(&product["sellerSkuId"]), json!(tid));
                        client.pause(1.2);
                    }
                    Err(e) if client.unsure(&e) => failed.push(format!("{what}: unsure ({e})")),
                    Err(e) => failed.push(format!("{what}: {e}")),
                }
            }
            let mut ids: Vec<String> = Vec::new();
            for t in made.iter().chain(&have) {
                if !ids.contains(t) {
                    ids.push(t.clone());
                }
            }
            rec["ticket"] = json!(ids.join(", "));
            rec["type"] = json!(sub);
            rec["by_sku"] = Value::Object(by_sku);
            rec["result"] = json!(if !made.is_empty() && failed.is_empty() {
                "created".to_string()
            } else if !made.is_empty() {
                cut(
                    &format!("created {}, failed {}: {}", made.len(), failed.len(), failed.join("; ")),
                    300,
                )
            } else if !failed.is_empty() {
                cut(&format!("error: {}", failed.join("; ")), 300)
            } else {
                "already has ticket".to_string()
            });
            Ok(())
        };
        if let Err(e) = attempt() {
            rec["result"] = json!(cut(&format!("error: {e}"), 300));
        }
        done.push(rec);
    }
    done
}

// ------------------------------------------------------------------ follow up (followup.py)

const CLOSED: [&str; 8] = [
    "RESOLVED",
    "CLOSED",
    "COMPLETED",
    "CANCELLED",
    "CANCELED",
    "REJECTED",
    "AUTO_CLOSED",
    "WITHDRAWN",
];
static GENERIC_ACK: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)working on (your|the) request|will update (it|you)? ?shortly"));
const GENERIC_WAIT_HOURS: i64 = 72;
static FALLBACK_RULES: LazyLock<Vec<(Vec<Regex>, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            vec![re(r"working on (your|the) request|will update (it|you)? ?shortly")],
            "Any update on this?\n\nWe have still not received the return yet. Kindly check and update us on the status.",
        ),
        (
            vec![
                re(r"marked as lost"),
                re(r"claim (is|has been) approved|reimbursement policy"),
            ],
            "Please share the UTR if the payment has been processed.\n\nIf the payment has not been processed yet, \
             kindly share the settlement date.",
        ),
        (
            vec![re(r"return has been delivered|receipt is (now )?closed")],
            "We have not received the return yet. Kindly check again.\n\nIf the return has been delivered, please \
             share the POD. Otherwise, please reimburse the invoice amount.",
        ),
    ]
});
const CLOSED_REPLY: &str = "This ticket has been closed but the issue is not resolved. The return has still not been \
                            received at our warehouse. Kindly re-open, share the POD if it was delivered, or \
                            reimburse the invoice amount under SPF.\n\nTeam Bindal Exports";

/// followup `ts`: a portal time (first 19 characters, a space as "T").
pub fn ts(v: &Value) -> Option<NaiveDateTime> {
    let t: String = py_str(v).trim().replace(' ', "T").chars().take(19).collect();
    for f in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%dT%H"] {
        if let Ok(x) = NaiveDateTime::parse_from_str(&t, f) {
            return Some(x);
        }
    }
    NaiveDate::parse_from_str(&t, "%Y-%m-%d")
        .ok()
        .filter(|_| t.len() == 10)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// followup `needs_us`: AJIO has the last word (a comment, or a close we have not answered), past the cooldown.
pub fn needs_us(t: &Value, seller_id: &str, now: NaiveDateTime, cooldown_hours: i64) -> bool {
    let cs = sorted_comments(t);
    let last_ours = cs
        .iter()
        .rev()
        .find(|c| is_seller(c, seller_id))
        .and_then(|c| ts(&c["createdAt"]));
    if last_ours.is_some_and(|l| now - l < TimeDelta::hours(cooldown_hours)) {
        return false;
    }
    if let Some(last) = cs.last()
        && !is_seller(last, seller_id)
    {
        let said = ts(&last["createdAt"]);
        if GENERIC_ACK.is_match(&plain(&last["content"]))
            && said.is_some_and(|x| now - x < TimeDelta::hours(GENERIC_WAIT_HOURS))
        {
            return false;
        }
        return true;
    }
    if CLOSED.contains(&or_text(&t["status"]).to_uppercase().as_str()) {
        let at = if ajio_truthy_json(&t["resolvedDate"]) {
            &t["resolvedDate"]
        } else {
            &t["lastUpdatedOn"]
        };
        let closed = ts(at);
        return last_ours.is_none() || closed.is_some_and(|c| last_ours.is_some_and(|l| c > l));
    }
    false
}

/// followup `conversation_text`.
pub fn conversation_text(t: &Value, seller_id: &str, limit: usize) -> String {
    let cs = sorted_comments(t);
    let mut lines: Vec<String> = cs[cs.len().saturating_sub(limit)..]
        .iter()
        .map(|c| {
            let who = if is_seller(c, seller_id) {
                "US (seller)".to_string()
            } else {
                let name = [&c["authorName"], &c["authorType"]]
                    .into_iter()
                    .find(|v| ajio_truthy_json(v))
                    .map_or("support".to_string(), py_str);
                format!("AJIO ({name})")
            };
            format!(
                "[{}] {who}: {}",
                cut(&or_text(&c["createdAt"]), 16),
                cut(&plain(&c["content"]), 1200)
            )
        })
        .collect();
    if ajio_truthy_json(&t["resolution"]) {
        lines.push(format!("[resolution] AJIO: {}", cut(&plain(&t["resolution"]), 800)));
    }
    if lines.is_empty() {
        "(no comments yet)".into()
    } else {
        lines.join("\n")
    }
}

/// followup `fallback`: the fixed rules when no model answered.
pub fn fallback(t: &Value, seller_id: &str) -> Option<String> {
    let theirs: Vec<Value> = sorted_comments(t)
        .into_iter()
        .filter(|c| !is_seller(c, seller_id))
        .collect();
    let said = match theirs.last() {
        Some(c) => plain(&c["content"]).to_lowercase(),
        None => plain(&t["resolution"]).to_lowercase(),
    };
    for (patterns, reply) in FALLBACK_RULES.iter() {
        if !said.is_empty() && patterns.iter().all(|p| p.is_match(&said)) {
            return Some((*reply).to_string());
        }
    }
    CLOSED
        .contains(&or_text(&t["status"]).to_uppercase().as_str())
        .then(|| CLOSED_REPLY.to_string())
}

/// Python's `template.format(**values)`: "{name}" replaced, "{{" and "}}" read as braces.
pub fn py_format(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
        } else if tail.starts_with('{')
            && let Some(end) = tail.find('}')
            && let Some((_, v)) = values.iter().find(|(k, _)| *k == &tail[1..end])
        {
            out.push_str(v);
            rest = &tail[end + 1..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// followup `plan_reply`'s prompt.
pub fn reply_prompt(template: &str, facts: &[(&str, Value)], t: &Value, seller_id: &str) -> String {
    let sub = [&t["subIssueType"], &t["subCategory"]]
        .into_iter()
        .find(|v| ajio_truthy_json(v))
        .map_or(String::new(), py_str);
    py_format(
        template,
        &[
            ("facts", facts_json(facts)),
            ("ticket_id", s(&t["ticketId"])),
            ("status", or_text(&t["status"]).to_uppercase()),
            ("sub_issue", sub),
            ("created", cut(&or_text(&t["createdDate"]), 10)),
            ("conversation", conversation_text(t, seller_id, 14)),
        ],
    )
}

/// A model's answer to the reply prompt: {"action", "reason", "reply"} (fences around it left out); None when it
/// is not readable or names no action.
pub fn read_answer(text: &str) -> Option<Value> {
    static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"^```(?:json)?|```$"));
    let out: Value = serde_json::from_str(FENCE.replace_all(text.trim(), "").trim()).ok()?;
    matches!(out["action"].as_str(), Some("reply" | "skip")).then_some(out)
}

/// A model asked the reply prompt: (its answer, the model) or None when none answered.
pub type Decide<'a> = dyn Fn(&str) -> Option<(Value, String)> + 'a;

/// What follow-up needs: the tickets, the seller, the clock and limits, the model and the comment call.
pub struct FollowUp<'a> {
    pub seller_id: &'a str,
    pub now: NaiveDateTime,
    pub cap: usize,
    pub cooldown_hours: i64,
    pub dry: bool,
    /// the reply prompt template (prompts.rs AJIO_SPF_REPLY)
    pub template: &'a str,
    /// Some when a model is set (GEMINI_API_KEY): asks it, (answer, model name) or None when none answered
    pub decide: Option<&'a Decide<'a>>,
    /// waits after each model call (GEMINI_PAUSE_SECONDS)
    pub pause: &'a dyn Fn(),
    pub comment: &'a dyn Fn(&str, &str) -> Result<()>,
}

/// pipeline `follow_up`: a reply on every SPF ticket waiting for us whose return is still not in, at most `cap`.
pub fn follow_up(rows: &[Row], tickets: &[Value], f: &FollowUp) -> Vec<Value> {
    let mut by_rt: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_line: HashMap<(String, String), usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        by_rt.entry(r.txt("RETURN ORDER NUMBER")).or_default().push(i);
        by_line.insert((r.txt("FWD B2B INVOICE No"), r.txt("SELLER SKU")), i);
    }
    let mut out = Vec::new();
    for t in tickets {
        if out.len() >= f.cap {
            break;
        }
        let od = if ajio_truthy_json(&t["orderDetails"]) {
            t["orderDetails"].clone()
        } else {
            json!({})
        };
        let mine: Vec<usize> = match by_rt.get(&or_text(&od["returnOrderId"])) {
            Some(v) => v.clone(),
            None => by_line
                .get(&(or_text(&od["forwardInvoiceNumber"]), or_text(&od["skuId"])))
                .copied()
                .into_iter()
                .collect(),
        };
        if mine.is_empty()
            || mine.iter().any(|&i| {
                let r = &rows[i];
                ajio_spf::is_received(r) || ajio_spf::not_picked(r) || ajio_spf::cn_accepted(r)
            })
        {
            continue;
        }
        if !needs_us(t, f.seller_id, f.now, f.cooldown_hours) {
            continue;
        }
        let facts = row_facts(&rows[mine[0]]);
        let status = or_text(&t["status"]).to_uppercase();
        let tid = s(&t["ticketId"]);
        let rt = if ajio_truthy_json(&od["returnOrderId"]) {
            s(&od["returnOrderId"])
        } else {
            fact(&facts, "return_order").as_str().unwrap_or("").to_string()
        };
        let reopen = CLOSED.contains(&status.as_str());
        let mut plan: Option<(String, String, String)> = None;
        let mut asked = false;
        if let Some(decide) = f.decide {
            let got = decide(&reply_prompt(f.template, &facts, t, f.seller_id));
            asked = true;
            if let Some((ans, model)) = got {
                let reply = match &ans["reply"] {
                    Value::Null => String::new(),
                    v => py_str(v).trim().to_string(),
                };
                if ans["action"].as_str() == Some("skip") || reply.is_empty() {
                    (f.pause)();
                    continue;
                }
                plan = Some((reply, or_text(&ans["reason"]), model));
            }
        }
        if plan.is_none()
            && let Some(reply) = fallback(t, f.seller_id)
        {
            plan = Some((reply, "fixed rule (Gemini unavailable)".into(), "rule".into()));
        }
        if asked {
            (f.pause)();
        }
        let Some((mut reply, why, by)) = plan else { continue };
        if !reply.to_lowercase().contains(&CN_NOTE.to_lowercase()) {
            reply = format!("{}\n\n{CN_NOTE}", reply.trim_end());
        }
        let mut rec = json!({"ticket": tid, "return_order": rt, "status": status, "reopen": if reopen { "yes" } else { "" },
                             "why": why, "by": by, "reply": reply, "result": "dry-run"});
        if !f.dry {
            rec["result"] = match (f.comment)(&tid, &reply) {
                Ok(()) => json!("sent"),
                Err(e) => json!(cut(&format!("error: {e}"), 300)),
            };
        }
        out.push(rec);
    }
    out
}

// ------------------------------------------------------------------ SPF BOT LOG

fn log_cell(look: &Look, sheet: &xlsx_look::Sheet, at: (u32, u32)) -> XCell {
    let Some(c) = sheet.cells.get(&at) else {
        return XCell::Empty;
    };
    if let Some(f) = &c.formula {
        return XCell::Text(format!("={f}"));
    }
    match &c.kind {
        Kind::Empty => XCell::Empty,
        Kind::Str(t) | Kind::Err(t) => XCell::Text(t.clone()),
        Kind::Bool(b) => XCell::Bool(*b),
        Kind::Num(n) => {
            if is_date_format(&look.xf(c.style).numfmt)
                && let Some(t) = from_serial(*n)
            {
                XCell::DateTime(t)
            } else if n.fract() == 0.0 && n.abs() < 9.2e18 {
                XCell::Int(*n as i64)
            } else {
                XCell::Float(*n)
            }
        }
    }
}

/// Python's truth of a cell value.
fn cell_truthy(c: &XCell) -> bool {
    match c {
        XCell::Empty => false,
        XCell::Bool(b) => *b,
        XCell::Int(i) => *i != 0,
        XCell::Float(x) => *x != 0.0,
        XCell::Text(t) => !t.is_empty(),
        XCell::Date(_) | XCell::DateTime(_) => true,
    }
}

/// pipeline `read_bot_log`: the bot's history rows (in the data file next to the master, else the master).
pub fn read_bot_log(master: &Path) -> Vec<Vec<XCell>> {
    let data = master.with_file_name(DATA_NAME);
    let Some((_, look)) = data_book(LOG_SHEET, &data, master) else {
        return Vec::new();
    };
    let Some(sheet) = look.sheet(LOG_SHEET) else {
        return Vec::new();
    };
    let width = sheet.max_column();
    (2..=max_row(sheet))
        .map(|r| (1..=width).map(|c| log_cell(&look, sheet, (r, c))).collect::<Vec<_>>())
        .filter(|row| row.iter().any(cell_truthy))
        .collect()
}

/// pipeline `ticket_of_row`.
pub fn ticket_of_row(rec: &Value, sku: &str) -> String {
    if let Some(t) = rec["by_sku"].get(sku) {
        return s(t);
    }
    if rec["result"].as_str() == Some("created") {
        or_text(&rec["ticket"])
    } else {
        String::new()
    }
}

fn amount_cell(v: &Value) -> XCell {
    json_cell(v)
}

/// This run's SPF BOT LOG rows (pipeline `write_bot_log`'s `new`).
pub fn log_rows(raised: &[Value], replies: &[Value], dry: bool, today: NaiveDate) -> Vec<Vec<XCell>> {
    let mode = if dry { "DRY RUN" } else { "LIVE" };
    let t = |v: &Value| json_cell(v);
    let mut new: Vec<Vec<XCell>> = raised
        .iter()
        .map(|r| {
            vec![
                XCell::Date(today),
                XCell::Text(mode.into()),
                XCell::Text("RAISE".into()),
                t(&r["return_order"]),
                t(&r["ticket"]),
                t(&r["type"]),
                t(&r["reason"]),
                amount_cell(&r["amount"]),
                t(&r["result"]),
                XCell::Text(String::new()),
            ]
        })
        .collect();
    new.extend(replies.iter().map(|r| {
        let reopen = ajio_truthy_json(&r["reopen"]);
        vec![
            XCell::Date(today),
            XCell::Text(mode.into()),
            XCell::Text(format!("REPLY{}", if reopen { " + RE-OPEN" } else { "" })),
            t(&r["return_order"]),
            t(&r["ticket"]),
            t(&r["status"]),
            t(&r["why"]),
            XCell::Empty,
            t(&r["result"]),
            t(&r["reply"]),
        ]
    }));
    new
}

fn write_log_sheet(wb: &mut Workbook, rows: &[Vec<XCell>]) -> Result<()> {
    let ws = wb.add_worksheet().set_name(LOG_SHEET)?;
    let head = Format::new()
        .set_bold()
        .set_pattern(FormatPattern::Solid)
        .set_background_color(rust_xlsxwriter::Color::RGB(0xFFFF00));
    for (c, h) in LOG_COLUMNS.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &head)?;
    }
    let day = Format::new().set_num_format(DATE_FORMAT);
    let when = Format::new().set_num_format("yyyy-mm-dd h:mm:ss");
    for (r, row) in rows.iter().enumerate() {
        let r = r as u32 + 1;
        for (c, v) in row.iter().enumerate() {
            let c = c as u16;
            let first = c == 0;
            let plain = if first { day.clone() } else { Format::new() };
            match v {
                XCell::Empty => {
                    if first {
                        ws.write_blank(r, c, &day)?;
                    }
                }
                XCell::Bool(b) => {
                    ws.write_boolean_with_format(r, c, *b, &plain)?;
                }
                XCell::Int(i) => {
                    ws.write_number_with_format(r, c, *i as f64, &plain)?;
                }
                XCell::Float(x) => {
                    ws.write_number_with_format(r, c, *x, &plain)?;
                }
                XCell::Text(t) => {
                    ws.write_string_with_format(r, c, t, &plain)?;
                }
                XCell::Date(d) => {
                    ws.write_number_with_format(r, c, day_serial(*d), if first { &day } else { &when })?;
                }
                XCell::DateTime(t) => {
                    let serial = day_serial(t.date())
                        + f64::from(chrono::Timelike::num_seconds_from_midnight(&t.time())) / 86_400.0;
                    ws.write_number_with_format(r, c, serial, if first { &day } else { &when })?;
                }
            }
        }
    }
    for (c, w) in LOG_WIDTHS.iter().enumerate() {
        ws.set_column_width_pixels(c as u16, xlsx_look::pixels(*w))?;
    }
    ws.set_freeze_panes(1, 0)?;
    Ok(())
}

/// pipeline `write_bot_log`: this run on top of the SPF BOT LOG sheet of the data file next to the master (its other
/// sheets kept, as openpyxl saves them), and the ticket ids of the tickets made this run on their master rows.
pub fn write_bot_log(
    master: &Path,
    previous: &[Vec<XCell>],
    raised: &[Value],
    replies: &[Value],
    dry: bool,
    today: NaiveDate,
) -> Result<()> {
    let mut rows = log_rows(raised, replies, dry, today);
    rows.reverse();
    rows.extend(previous.iter().cloned());
    let data = master.with_file_name(DATA_NAME);
    let mut look = if data.exists() {
        Look::read(&data)?
    } else {
        Look {
            sheets: Vec::new(),
            xfs: Vec::new(),
        }
    };
    look.sheets.retain(|s| s.name != LOG_SHEET);
    write_look(&data, &look, false, |wb| write_log_sheet(wb, &rows))?;

    let created: HashMap<String, &Value> = raised
        .iter()
        .filter(|r| posted(r))
        .map(|r| (or_text(&r["return_order"]), r))
        .collect();
    resave(master, |ed| {
        ed.look.sheets.retain(|s| s.name != LOG_SHEET);
        if created.is_empty() {
            return Ok(());
        }
        for (i, head) in master_heads(ed) {
            let (Some(&rt), Some(&tid)) = (head.get("RETURN ORDER NUMBER"), head.get("TICKET ID")) else {
                continue;
            };
            let (st, sku) = (head.get("STATUS").copied(), head.get("SELLER SKU").copied());
            for r in 2..=max_row(&ed.look.sheets[i]) {
                let Some(rec) = created.get(&txt(&ed.value(i, (r, rt)))) else {
                    continue;
                };
                let sku = sku.map_or(String::new(), |c| txt(&ed.value(i, (r, c))));
                let ticket = ticket_of_row(rec, &sku);
                if !ticket.is_empty() {
                    ed.put(i, (r, tid), &Put::Text(ticket));
                    if let Some(st) = st {
                        ed.put(i, (r, st), &Put::Text("CREATED (bot)".into()));
                    }
                }
            }
        }
        Ok(())
    })
}

// ------------------------------------------------------------------ report

/// pipeline `actions_file`'s sheets.
pub fn actions_sheets(raised: &[Value], replies: &[Value]) -> Vec<XSheet> {
    vec![
        XSheet {
            name: "Raise".into(),
            headers: RAISE_COLUMNS.iter().map(|c| (*c).to_string()).collect(),
            rows: raised.iter().map(|r| row_of(&RAISE_COLUMNS, r)).collect(),
        },
        XSheet {
            name: "Replies".into(),
            headers: REPLY_COLUMNS.iter().map(|c| (*c).to_string()).collect(),
            rows: replies.iter().map(|r| row_of(&REPLY_COLUMNS, r)).collect(),
        },
    ]
}

fn pick_keys(r: &Value, keys: &[&str]) -> Value {
    Value::Object(keys.iter().map(|k| ((*k).to_string(), r[*k].clone())).collect())
}

/// pipeline `record_summary`'s "raised" and "replies" (what the summary reads of them).
pub fn recorded_actions(raised: &[Value], replies: &[Value]) -> (Value, Value) {
    (
        Value::Array(
            raised
                .iter()
                .map(|r| pick_keys(r, &["return_order", "type", "reason", "amount", "result"]))
                .collect(),
        ),
        Value::Array(replies.iter().map(|r| pick_keys(r, &["result", "reopen"])).collect()),
    )
}

/// pipeline `dashboard_data`: the open returns (`ajio_spf::dashboard`) with the run's date, mode, what it raised and
/// replied, the pickup counts and the errors.
#[allow(clippy::too_many_arguments)]
pub fn dashboard_data(
    open: &Value,
    raised: &[Value],
    replies: &[Value],
    soon: &BTreeMap<&'static str, i64>,
    pickup: &Value,
    errors: &[String],
    dry: bool,
    today: NaiveDate,
) -> Value {
    let mut d = open.clone();
    d["date"] = json!(today.format("%Y-%m-%d").to_string());
    d["dry"] = json!(dry);
    d["soon"] = json!(soon);
    d["pickup"] = if pickup.is_null() { json!({}) } else { pickup.clone() };
    d["raised"] = Value::Array(
        raised
            .iter()
            .take(200)
            .map(|r| pick_keys(r, &["return_order", "type", "reason", "amount", "ticket", "result"]))
            .collect(),
    );
    d["replies"] = Value::Array(
        replies
            .iter()
            .take(200)
            .map(|r| pick_keys(r, &["ticket", "return_order", "status", "reopen", "why", "result"]))
            .collect(),
    );
    d["errors"] = json!(errors);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("a day")
    }

    #[test]
    fn crc32_like_zlib() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        // zlib.crc32(b"R123456789") % 7 == 0 (a Monday)
        assert_eq!(crc32(b"R123456789") % 7, 0);
    }

    #[test]
    fn date_formats_like_openpyxl() {
        assert!(is_date_format("dd-mm-yyyy"));
        assert!(is_date_format("yyyy-mm-dd hh:mm:ss"));
        assert!(!is_date_format("General"));
        assert!(!is_date_format("0.00"));
        assert!(!is_date_format("\"days\" 0"));
        assert!(!is_date_format("[Red]0.00"));
        assert!(!is_date_format("#,##0_);(#,##0)"));
    }

    #[test]
    fn windows_like_python() {
        let today = d(2026, 12, 20);
        assert_eq!(rtv_start(today, &[], 90), d(2026, 9, 21));
        let spans = [
            (d(2026, 9, 1), d(2026, 9, 30)),
            (d(2026, 10, 1), d(2026, 12, 10)),
            (d(2026, 12, 15), d(2026, 12, 19)),
        ];
        assert_eq!(rtv_start(today, &spans, 90), d(2026, 9, 21));
        assert_eq!(rtv_start(today, &spans, 5), d(2026, 12, 11));
        assert_eq!(cn_start(today, None, 120, 400), d(2026, 8, 22));
        assert_eq!(cn_start(today, Some(d(2026, 3, 1)), 120, 400), d(2026, 1, 30));
        assert_eq!(cn_start(today, Some(d(2025, 3, 1)), 120, 400), d(2025, 11, 15));
        assert_eq!(srm_start(today, Some(d(2025, 3, 1)), 365, 540), d(2025, 6, 28));
        assert_eq!(
            missing_text(&[d(2026, 12, 3), d(2026, 12, 1), d(2026, 12, 2), d(2026, 12, 5)]),
            "01 Dec to 03 Dec, 05 Dec"
        );
    }

    #[test]
    fn reports_picked_newest_first() {
        let found = vec![
            ("A".to_string(), d(2026, 11, 1), d(2026, 11, 30)),
            ("B".to_string(), d(2026, 11, 20), d(2026, 12, 19)),
            ("C".to_string(), d(2026, 10, 1), d(2026, 10, 31)),
        ];
        let got: Vec<String> = pick_reports(&found, d(2026, 10, 15), d(2026, 12, 19))
            .into_iter()
            .map(|x| x.0)
            .collect();
        assert_eq!(got, vec!["B", "C"]);
    }

    #[test]
    fn verdicts_like_pickup_py() {
        let t = |status: &str, raw: &str| Tracked {
            ok: true,
            status: status.into(),
            status_raw: raw.into(),
            ..Tracked::default()
        };
        assert_eq!(verdict(Some(&t("RETURN_IN_TRANSIT", "")), ""), PICKED);
        assert_eq!(verdict(Some(&t("PICKUP_FAILED", "")), ""), FAILED);
        assert_eq!(verdict(Some(&t("OUT_FOR_PICKUP", "")), ""), NOT_PICKED);
        assert_eq!(verdict(Some(&t("UNKNOWN", "Pickup attempted")), ""), FAILED);
        assert_eq!(verdict(Some(&t("NOT_FOUND", "")), "Return In Transit"), PICKED);
        assert_eq!(verdict(None, "RTO Cancelled"), CANCELLED);
        assert_eq!(verdict(None, ""), NO_TRACKING);
        let mut r = t("RETURN_DELIVERED", "Delivered");
        r.events = vec![
            ("2026-12-02 10:00".into(), "In transit".into(), String::new()),
            ("2026-12-01 09:00".into(), "Out for pickup".into(), String::new()),
            (String::new(), "Picked".into(), String::new()),
        ];
        assert_eq!(pickup_date(Some(&r)), Some(d(2026, 12, 2)));
    }

    #[test]
    fn followup_rules() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 20)
            .and_then(|x| x.and_hms_opt(10, 0, 0))
            .expect("a time");
        let t = json!({"ticketId": 7, "status": "OPEN", "comments": [
            {"authorType": "SELLER", "createdAt": "2026-12-10T10:00:00", "content": "where?"},
            {"authorType": "AGENT", "authorName": "Asha", "createdAt": "2026-12-12 09:00:00", "content": "<p>Return has been delivered&nbsp;to you</p>"}]});
        assert!(needs_us(&t, "S1", now, 24));
        assert_eq!(
            fallback(&t, "S1")
                .as_deref()
                .map(|x| x.starts_with("We have not received")),
            Some(true)
        );
        assert_eq!(
            conversation_text(&t, "S1", 14),
            "[2026-12-10T10:00] US (seller): where?\n[2026-12-12 09:00] AJIO (Asha): Return has been delivered to you"
        );
        let ack = json!({"status": "OPEN", "comments": [{"authorType": "AGENT", "createdAt": "2026-12-19T10:00:00",
                                                         "content": "We are working on your request"}]});
        assert!(!needs_us(&ack, "S1", now, 24));
        let closed = json!({"status": "Resolved", "resolvedDate": "2026-12-15T10:00:00", "comments": [
            {"authorId": "S1", "createdAt": "2026-12-14T10:00:00", "content": "x"}]});
        assert!(needs_us(&closed, "S1", now, 24));
        assert_eq!(fallback(&closed, "S1").as_deref(), Some(CLOSED_REPLY));
        assert_eq!(
            py_format("a {x} {{\"k\": 1}} {y}", &[("x", "{1}".into()), ("y", "z".into())]),
            "a {1} {\"k\": 1} z"
        );
        assert_eq!(
            read_answer("```json\n{\"action\": \"skip\"}\n```").map(|v| v["action"].clone()),
            Some(json!("skip"))
        );
        assert_eq!(read_answer("{\"action\": \"maybe\"}"), None);
    }

    #[test]
    fn facts_as_python_dumps() {
        let f = vec![("a", json!("x\"é")), ("b", json!(1299.0)), ("c", json!(true))];
        assert_eq!(
            facts_json(&f),
            "{\n \"a\": \"x\\\"é\",\n \"b\": 1299.0,\n \"c\": true\n}"
        );
    }

    #[test]
    fn master_edited_and_read_back() {
        let dir = std::env::temp_dir().join(format!("ajio_spf_steps_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(MASTER_NAME);
        let mut wb = Workbook::new();
        {
            let ws = wb
                .add_worksheet()
                .set_name("RETURN DELIVERED")
                .expect("sheet")
                .set_formula_result_default("");
            let bold = Format::new().set_bold();
            for (c, h) in [
                "RETURN ORDER NUMBER",
                "SELLER SKU",
                "Return AWB No",
                "OMSGURU STATUS",
                "FINAL RETURN STATUS",
                "Return Created Date",
                "TICKET ID",
                "STATUS",
            ]
            .iter()
            .enumerate()
            {
                ws.write_string_with_format(0, c as u16, *h, &bold).expect("head");
            }
            let date = Format::new().set_num_format("dd-mm-yyyy");
            ws.write_string(1, 0, "RT1").expect("v");
            ws.write_string(1, 1, "SKU-1").expect("v");
            ws.write_number(1, 2, 1_234_567_890.0).expect("v");
            ws.write_formula(
                1,
                4,
                Formula::new("=IF(D2=\"\",\"\",\"Return Received\")").set_result(""),
            )
            .expect("f");
            ws.write_number_with_format(1, 5, day_serial(d(2026, 10, 1)), &date)
                .expect("v");
            ws.write_string(2, 0, "RT2").expect("v");
            ws.write_string(2, 3, "Return Received ERP").expect("v");
            ws.write_formula(2, 4, Formula::new("=\"Return Received\"").set_result("Return Received"))
                .expect("f");
            ws.autofilter(0, 0, 2, 7).expect("filter");
            ws.set_freeze_panes(1, 0).expect("pane");
        }
        wb.save(&path).expect("save");
        let rows = read_sheet(&path).expect("rows");
        assert_eq!(rows.cells.len(), 2);
        let r = rows.rows();
        assert_eq!(r[0].get("Return AWB No"), &json!(1_234_567_890));
        assert_eq!(r[0].get("Return Created Date"), &json!("2026-10-01 00:00:00.000000"));
        assert_eq!(
            r[0].get("FINAL RETURN STATUS"),
            &json!("=IF(D2=\"\",\"\",\"Return Received\")")
        );
        assert_eq!(open_days(&path), Some(vec![d(2026, 10, 1)]));

        let results = HashMap::from([(
            "1234567890".to_string(),
            Tracked {
                ok: true,
                status: "RETURN_IN_TRANSIT".into(),
                status_raw: "In Transit".into(),
                last_update: "2026-12-03 10:00:00".into(),
                events: vec![("2026-12-02 11:00:00".into(), "Picked up".into(), String::new())],
                ..Tracked::default()
            },
        )]);
        let counts = pickup_apply(&path, &results, &HashSet::new()).expect("pickup");
        assert_eq!(counts[1], (PICKED.to_string(), 1));
        let rows = read_sheet(&path).expect("rows");
        let r = rows.rows();
        assert_eq!(r[0].get("COURIER PICKUP"), &json!(PICKED));
        assert_eq!(r[0].get("PICKUP DATE"), &json!("2026-12-02 00:00:00.000000"));
        assert_eq!(r[0].get("COURIER UPDATED"), &json!("2026-12-03 00:00:00.000000"));
        assert_eq!(r[1].get("COURIER PICKUP"), &Value::Null);
        // the formula's saved value is kept through the edit
        let look = Look::read(&path).expect("look");
        let sheet = look.sheet("RETURN DELIVERED").expect("sheet");
        assert_eq!(sheet.cells[&(3, 5)].kind, Kind::Str("Return Received".into()));
        assert!(sheet.filter.is_some());

        let raised = vec![
            json!({"return_order": "RT1", "type": DISPUTE, "reason": "r", "amount": 10.0, "ticket": "55",
                                 "result": "created", "by_sku": {"SKU-1": "55"}}),
        ];
        write_bot_log(&path, &[], &raised, &[], false, d(2026, 12, 20)).expect("log");
        let rows = read_sheet(&path).expect("rows");
        assert_eq!(rows.rows()[0].get("TICKET ID"), &json!("55"));
        assert_eq!(rows.rows()[0].get("STATUS"), &json!("CREATED (bot)"));
        let log = read_bot_log(&path);
        assert_eq!(log.len(), 1);
        assert_eq!(
            log[0][0],
            XCell::DateTime(d(2026, 12, 20).and_hms_opt(0, 0, 0).expect("t"))
        );
        assert_eq!(log[0][4], XCell::Text("55".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct Fake {
        tickets: Vec<Value>,
        ro: Option<Value>,
        made: std::cell::RefCell<Vec<Value>>,
    }

    impl SpfPortal for Fake {
        fn return_tickets(&self, _: &str) -> Result<Vec<Value>> {
            Ok(self.tickets.clone())
        }
        fn return_order(&self, _: &str, _: &str) -> Result<Option<Value>> {
            Ok(self.ro.clone())
        }
        fn create_spf(&self, payload: &Value) -> Result<String> {
            self.made.borrow_mut().push(payload.clone());
            if payload["sku"] == "B" {
                bail!("HTTP 500");
            }
            Ok(format!("T{}", self.made.borrow().len()))
        }
        fn unsure(&self, _: &anyhow::Error) -> bool {
            false
        }
        fn pause(&self, _: f64) {}
    }

    #[test]
    fn tickets_raised_per_item() {
        let cols: BTreeMap<String, usize> = [
            "RETURN ORDER NUMBER",
            "POB ID",
            "SELLER SKU",
            "Return Created Date",
            "FWD B2B Invoice Amt",
        ]
        .iter()
        .enumerate()
        .map(|(i, c)| ((*c).to_string(), i))
        .collect();
        let cells = [
            vec![json!("RT1"), json!("P1"), json!("A"), json!("2026-10-01"), json!(500)],
            vec![json!("RT1"), json!("P1"), json!("B"), json!("2026-10-01"), json!(500)],
        ];
        let rows: Vec<Row> = cells.iter().map(|c| Row::new(&cols, c)).collect();
        let rules = ajio_spf::Rules {
            dispute_after: 6,
            dispute_max: 365,
            transit_after: 60,
            transit_max: 90,
        };
        let cands = ajio_spf::candidates(&rows, d(2026, 12, 5), rules, false);
        assert_eq!(cands.len(), 1);
        let portal = Fake {
            tickets: vec![],
            ro: Some(json!({"returnStatus": "IN_TRANSIT", "returnOrderItems": [
                {"returnItemId": 1, "product": {"sellerSkuId": "A"}}, {"returnItemId": 2, "product": {"sellerSkuId": "B"}}]})),
            made: std::cell::RefCell::new(vec![]),
        };
        let payload =
            |_: &Value, item: &Value, _: &str, _: &str, _: &str| json!({"sku": item["product"]["sellerSkuId"]});
        let got = raise_tickets(&cands, &rows, Some(&portal), false, &HashSet::new(), 40, &payload);
        assert_eq!(got[0]["result"], json!("created 1, failed 1: B: HTTP 500"));
        assert_eq!(got[0]["ticket"], json!("T1"));
        assert_eq!(got[0]["by_sku"], json!({"A": "T1"}));
        assert_eq!(got[0]["sku"], json!("A, B"));
        let dry = raise_tickets(&cands, &rows, Some(&portal), true, &HashSet::new(), 40, &payload);
        assert_eq!(dry[0]["result"], json!("dry-run"));
        let skipped = raise_tickets(
            &cands,
            &rows,
            Some(&portal),
            false,
            &HashSet::from(["RT1".to_string()]),
            40,
            &payload,
        );
        assert_eq!(skipped[0]["result"], json!("skipped (OMSGuru lookup failed)"));
    }
}
