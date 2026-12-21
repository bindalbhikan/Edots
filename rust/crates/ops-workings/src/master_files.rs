//! The master sheet tool's files (`master_sheet/legacy.py`, read through `xlcompat.py`): the portal files of its
//! input/ folder (Myntra, Nykaa and Amazon csv / txt, Flipkart xls, Meesho, AJIO and Snapdeal xlsx) told apart by
//! their own headers, read into portal records and brand evidence, and OMSGuru's channel listing export (csv, or
//! zipped).
//!
//! A workbook cell comes back as the Python tool sees it: as openpyxl would give it for an xlsx (a whole number as
//! an int, a day as a datetime, an empty cell as None) and as xlrd would for an xls (every number and day as a
//! float, an empty cell as ""). A datetime is held as `{"dt": "YYYY-MM-DD HH:MM:SS"}` (its Python `str()`).

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail};
use calamine::{Data, Reader, Sheets, open_workbook_auto_from_rs};
use chrono::{NaiveDate, NaiveDateTime, Timelike};
use regex::Regex;
use serde_json::{Value, json};

use crate::master_map::{
    BrandIndex, FileRow, Input, Record, amazon_record, get, make_record, myntra_record, nykaa_record, pairs, with_ids,
};
use crate::master_sku::{parse_and_clean, prefix_brand, text, title_or_prefix_brand};

pub const AJIO_SHEET: &str = "B2C InventoryView";
pub const MEESHO_SHEET: &str = "Inventory-Update-Data-Fill This";
pub const OMS_HINT: &str = "channel_listing_mapping";
const SUFFIXES: [&str; 4] = ["csv", "txt", "xls", "xlsx"];
const MEESHO_EXPORT: [&str; 3] = ["catalog_id", "product_id", "product_identifier"];

static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9 .&'-]*\s+-\s+").expect("regex"));
static NOT_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Z0-9]+").expect("regex"));

/// A sheet's cells from A1, row by row.
pub type Grid = Vec<Vec<Value>>;

/// How a workbook is read: as openpyxl (xlsx) or as xlrd (xls) would give the values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Xlsx,
    Xls,
    /// python-calamine's own values (`to_python`): empty "", a day as a date
    Raw,
}

/// Python's `str()` of a datetime.
pub fn dt_text(t: &NaiveDateTime) -> String {
    if t.nanosecond() == 0 {
        t.format("%Y-%m-%d %H:%M:%S").to_string()
    } else {
        t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
    }
}

/// A datetime as a cell value.
pub fn dt_value(t: &NaiveDateTime) -> Value {
    json!({ "dt": dt_text(t) })
}

/// A cell value's datetime, if it is one.
pub fn dt_of(v: &Value) -> Option<NaiveDateTime> {
    let s = v.get("dt")?.as_str()?;
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// A day (Python `date`) as a cell value: its str() is the day alone.
pub fn day_value(d: &NaiveDate) -> Value {
    json!({ "dt": d.format("%Y-%m-%d").to_string(), "day": true })
}

/// python-calamine's value of a cell (`to_python`).
pub fn raw_value(d: &Data) -> Value {
    match d {
        Data::Empty | Data::Error(_) => Value::String(String::new()),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => Value::String(s.clone()),
        Data::Bool(b) => Value::Bool(*b),
        Data::Int(i) => json!(i),
        Data::Float(f) => float(*f),
        Data::DateTime(t) => match excel_serial(t.as_f64()) {
            Some(t) if t.time() == chrono::NaiveTime::MIN => day_value(&t.date()),
            Some(t) => dt_value(&t),
            None => Value::Null,
        },
    }
}

fn excel_serial(serial: f64) -> Option<NaiveDateTime> {
    let base = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let millis = (serial * 86_400_000.0).round() as i64;
    base.checked_add_signed(chrono::TimeDelta::milliseconds(millis))
}

fn float(f: f64) -> Value {
    serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
}

/// xlcompat `_xlsx_value`.
pub fn xlsx_value(d: &Data) -> Value {
    match d {
        Data::Empty | Data::Error(_) => Value::Null,
        Data::String(s) if s.is_empty() => Value::Null,
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => Value::String(s.clone()),
        Data::Bool(b) => Value::Bool(*b),
        Data::Int(i) => json!(i),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => json!(*f as i64),
        Data::Float(f) => float(*f),
        Data::DateTime(t) => excel_serial(t.as_f64()).map_or(Value::Null, |t| dt_value(&t)),
    }
}

/// xlcompat `_xls_value`.
pub fn xls_value(d: &Data) -> Value {
    match d {
        Data::Empty | Data::Error(_) => Value::String(String::new()),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => Value::String(s.clone()),
        Data::Bool(b) => json!(i64::from(*b)),
        Data::Int(i) => float(*i as f64),
        Data::Float(f) => float(*f),
        Data::DateTime(t) => float(t.as_f64()),
    }
}

/// A workbook, opened by its content (a Flipkart file is an xlsx under the .xls name the tool looks for).
pub struct Book {
    sheets: Sheets<Cursor<Vec<u8>>>,
    pub names: Vec<String>,
}

impl Book {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let sheets =
            open_workbook_auto_from_rs(Cursor::new(bytes)).with_context(|| format!("opening {}", path.display()))?;
        let names = sheets.sheet_names().to_vec();
        Ok(Self { sheets, names })
    }

    /// The sheet's cells from A1 (python-calamine's `to_python(skip_empty_area=False)`); as openpyxl, trailing
    /// empty rows dropped.
    pub fn grid(&mut self, name: &str, mode: Mode) -> Result<Grid> {
        let range = self
            .sheets
            .worksheet_range(name)
            .map_err(|e| anyhow!("sheet {name}: {e}"))?;
        let Some((r0, c0)) = range.start() else {
            return Ok(vec![]);
        };
        let (r0, c0) = (r0 as usize, c0 as usize);
        let (h, w) = (r0 + range.height(), c0 + range.width());
        let blank = if mode == Mode::Xlsx {
            Value::Null
        } else {
            Value::String(String::new())
        };
        let mut g = vec![vec![blank; w]; h];
        for (r, c, d) in range.cells() {
            g[r0 + r][c0 + c] = match mode {
                Mode::Xlsx => xlsx_value(d),
                Mode::Xls => xls_value(d),
                Mode::Raw => raw_value(d),
            };
        }
        if mode == Mode::Xlsx {
            while g.last().is_some_and(|r| r.iter().all(Value::is_null)) {
                g.pop();
            }
        }
        Ok(g)
    }

    pub fn grid_at(&mut self, i: usize, mode: Mode) -> Result<Grid> {
        let name = self.names.get(i).cloned().ok_or_else(|| anyhow!("no sheet {i}"))?;
        self.grid(&name, mode)
    }

    /// The sheet's merged ranges, 0-based (first row, first column, last row, last column).
    pub fn merges(&mut self, name: &str) -> Vec<(usize, usize, usize, usize)> {
        let dims = match &mut self.sheets {
            Sheets::Xlsx(x) => x.merge_cells_by_sheet_name(name).unwrap_or_default(),
            Sheets::Xls(x) => x.merge_cells_by_sheet_name(name).unwrap_or_default(),
            _ => vec![],
        };
        dims.iter()
            .map(|d| {
                (
                    d.start.0 as usize,
                    d.start.1 as usize,
                    d.end.0 as usize,
                    d.end.1 as usize,
                )
            })
            .collect()
    }
}

/// The rows of a csv text as Python's `csv.reader` gives them (a blank line is an empty row).
pub fn csv_rows(data: &str, delim: char) -> Vec<Vec<String>> {
    #[derive(PartialEq)]
    enum S {
        Start,
        Field,
        Quoted,
        QuoteInQuoted,
    }
    let (mut rows, mut row, mut field) = (vec![], Vec::<String>::new(), String::new());
    let mut s = S::Start;
    let mut started = false;
    let mut chars = data.chars().peekable();
    while let Some(c) = chars.next() {
        let newline = c == '\n' || c == '\r';
        if newline && s != S::Quoted {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if started || !row.is_empty() {
                row.push(std::mem::take(&mut field));
            }
            rows.push(std::mem::take(&mut row));
            (s, started) = (S::Start, false);
            continue;
        }
        match s {
            S::Start => {
                started = true;
                if c == '"' {
                    s = S::Quoted;
                } else if c == delim {
                    row.push(std::mem::take(&mut field));
                } else {
                    field.push(c);
                    s = S::Field;
                }
            }
            S::Field => {
                if c == delim {
                    row.push(std::mem::take(&mut field));
                    s = S::Start;
                } else {
                    field.push(c);
                }
            }
            S::Quoted => {
                if c == '"' {
                    s = S::QuoteInQuoted;
                } else {
                    field.push(c);
                }
            }
            S::QuoteInQuoted => {
                if c == '"' {
                    field.push('"');
                    s = S::Quoted;
                } else if c == delim {
                    row.push(std::mem::take(&mut field));
                    s = S::Start;
                } else {
                    field.push(c);
                    s = S::Field;
                }
            }
        }
    }
    if started || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn read_text(path: &Path) -> Result<String> {
    let mut bytes = vec![];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_to_end(&mut bytes))
        .with_context(|| format!("reading {}", path.display()))?;
    let s = String::from_utf8_lossy(&bytes).into_owned();
    Ok(s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s))
}

/// A csv file as `csv.DictReader` reads it: (its headers as written, each row by header, values as written).
pub fn dict_rows(path: &Path, delim: char) -> Result<Vec<FileRow>> {
    Ok(dict_of(csv_rows(&read_text(path)?, delim)))
}

fn dict_of(rows: Vec<Vec<String>>) -> Vec<FileRow> {
    let mut it = rows.into_iter();
    let headers = it.next().unwrap_or_default();
    it.filter(|r| !r.is_empty())
        .map(|r| {
            headers
                .iter()
                .enumerate()
                .map(|(i, h)| (h.clone(), r.get(i).cloned().unwrap_or_default()))
                .collect()
        })
        .collect()
}

/// A raw row with its headers folded and values trimmed (`{text(k).casefold(): text(v)}`).
pub fn fold_row(row: &FileRow) -> FileRow {
    row.iter()
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .collect()
}

/// `csv_headers`: the first row's headers, folded.
pub fn csv_headers(path: &Path, delim: char) -> HashSet<String> {
    let Ok(t) = read_text(path) else {
        return HashSet::new();
    };
    csv_rows(&t, delim)
        .into_iter()
        .next()
        .unwrap_or_default()
        .iter()
        .map(|h| h.trim().to_lowercase())
        .collect()
}

/// `{headers[i]: text(v) for i, v in enumerate(values) if i < len(headers)}`.
pub fn sheet_row(headers: &[String], values: &[Value]) -> FileRow {
    let mut out = FileRow::new();
    for (i, v) in values.iter().enumerate().take(headers.len()) {
        out.insert(headers[i].clone(), text(v));
    }
    out
}

/// A header row as the tool reads it: `text(value).casefold()`.
pub fn header_row(values: &[Value]) -> Vec<String> {
    values.iter().map(|v| text(v).to_lowercase()).collect()
}

fn suffix(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The folder's files sorted by name, case folded (as the tool lists them).
pub fn files_by_name(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("listing {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    out.sort_by_key(|p| name_of(p).to_lowercase());
    Ok(out)
}

/// The tool's loader for a portal file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loader {
    Myntra,
    Nykaa,
    Amazon,
    Flipkart,
    Meesho,
    Ajio,
    Snapdeal,
}

fn has_all(headers: &HashSet<String>, want: &[&str]) -> bool {
    want.iter().all(|w| headers.contains(*w))
}

/// `meesho_export_sheet`: the sheet of an xlsx that holds the Meesho catalogue export.
pub fn meesho_export_sheet(path: &Path) -> Option<String> {
    let mut book = Book::open(path).ok()?;
    for name in book.names.clone() {
        let g = book.grid(&name, Mode::Xlsx).ok()?;
        let first: HashSet<String> = g
            .first()
            .map(|r| header_row(r).into_iter().collect())
            .unwrap_or_default();
        if has_all(&first, &MEESHO_EXPORT) {
            return Some(name);
        }
    }
    None
}

fn is_meesho_export(path: &Path) -> bool {
    match suffix(path).as_str() {
        "csv" => has_all(&csv_headers(path, ','), &MEESHO_EXPORT),
        "xlsx" => meesho_export_sheet(path).is_some(),
        _ => false,
    }
}

/// `find_meesho_exports`: every Meesho catalogue export of the folder, newest last.
pub fn find_meesho_exports(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = files_by_name(dir)?
        .into_iter()
        .filter(|p| is_meesho_export(p))
        .map(|p| {
            (
                std::fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH),
                p,
            )
        })
        .collect();
    found.sort_by_key(|(t, _)| *t);
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

/// `classify_portal_file`: the loader the file's own header row calls for, if any.
pub fn classify(path: &Path) -> Option<Loader> {
    match suffix(path).as_str() {
        "csv" => {
            let h = csv_headers(path, ',');
            if has_all(&h, &["seller sku code", "sku id", "style id"]) {
                Some(Loader::Myntra)
            } else if has_all(&h, &["nykaa sku code", "vendor sku code"]) {
                Some(Loader::Nykaa)
            } else if has_all(&h, &["seller-sku", "asin1"]) {
                Some(Loader::Amazon)
            } else {
                None
            }
        }
        "txt" => has_all(&csv_headers(path, '\t'), &["seller-sku", "asin1"]).then_some(Loader::Amazon),
        "xls" => {
            let mut book = Book::open(path).ok()?;
            let g = book.grid_at(0, Mode::Xls).ok()?;
            let h: HashSet<String> = g
                .first()
                .map(|r| header_row(r).into_iter().collect())
                .unwrap_or_default();
            has_all(&h, &["seller sku id", "flipkart serial number"]).then_some(Loader::Flipkart)
        }
        "xlsx" => {
            let mut book = Book::open(path).ok()?;
            if book.names.iter().any(|n| n == MEESHO_SHEET) {
                return Some(Loader::Meesho);
            }
            if book.names.iter().any(|n| n == AJIO_SHEET) {
                return Some(Loader::Ajio);
            }
            let g = book.grid_at(0, Mode::Xlsx).ok()?;
            let h: HashSet<String> = g
                .first()
                .map(|r| header_row(r).into_iter().collect())
                .unwrap_or_default();
            has_all(&h, &["supc", "sku code"]).then_some(Loader::Snapdeal)
        }
        _ => None,
    }
}

/// `portal_files`: (path, loader) for every portal file of the folder that carries a mapping.
pub fn portal_files(dir: &Path) -> Result<Vec<(PathBuf, Loader)>> {
    Ok(files_by_name(dir)?
        .into_iter()
        .filter(|p| SUFFIXES.contains(&suffix(p).as_str()) && !name_of(p).to_lowercase().contains(OMS_HINT))
        .filter_map(|p| classify(&p).map(|l| (p, l)))
        .collect())
}

/// A workbook sheet as (header row, data rows) read the tool's way: the header on `head` (0-based), data from
/// `first` on, each data row with its 1-based row number.
pub fn sheet_rows(grid: &Grid, head: usize, first: usize) -> (Vec<String>, Vec<(usize, FileRow)>) {
    let headers = grid.get(head).map(|r| header_row(r)).unwrap_or_default();
    let rows = grid
        .iter()
        .enumerate()
        .skip(first)
        .map(|(i, r)| (i + 1, sheet_row(&headers, r)))
        .collect();
    (headers, rows)
}

/// The AJIO inventory view's rows (headers on row 2).
pub fn ajio_rows(path: &Path) -> Result<Vec<(usize, FileRow)>> {
    let grid = Book::open(path)?.grid(AJIO_SHEET, Mode::Xlsx)?;
    Ok(sheet_rows(&grid, 1, 2).1)
}

/// The Meesho inventory sheet's rows (headers on row 1, a description row, then data).
pub fn meesho_rows(path: &Path) -> Result<Vec<(usize, FileRow)>> {
    let grid = Book::open(path)?.grid(MEESHO_SHEET, Mode::Xlsx)?;
    Ok(sheet_rows(&grid, 0, 2).1)
}

/// The Flipkart listings' rows (xls: headers on row 1, a help row, then data).
pub fn flipkart_rows(path: &Path) -> Result<Vec<(usize, FileRow)>> {
    let grid = Book::open(path)?.grid_at(0, Mode::Xls)?;
    let headers = grid.first().map(|r| header_row(r)).unwrap_or_default();
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    Ok(grid
        .iter()
        .enumerate()
        .skip(2)
        .map(|(i, r)| {
            let mut row = FileRow::new();
            for c in 0..width {
                let v = r.get(c).cloned().unwrap_or(Value::String(String::new()));
                row.insert(headers.get(c).cloned().unwrap_or_default(), text(&v));
            }
            (i + 1, row)
        })
        .collect())
}

/// The Snapdeal catalog's rows (first sheet, headers on row 1).
pub fn snapdeal_rows(path: &Path) -> Result<Vec<(usize, FileRow)>> {
    let grid = Book::open(path)?.grid_at(0, Mode::Xlsx)?;
    Ok(sheet_rows(&grid, 0, 1).1)
}

fn both(a: &str, b: &str, sep: char) -> String {
    if a.is_empty() || b.is_empty() {
        String::new()
    } else {
        format!("{a}{sep}{b}")
    }
}

/// `load_jio_xlsx`'s record of one row.
pub fn jio_record(row: &FileRow, file: &str, source_row: usize) -> Record {
    let (listing, ean, seller) = (get(row, "jiocode"), get(row, "ean"), get(row, "seller sku"));
    let (style, size) = (get(row, "seller style code"), get(row, "size"));
    let r = make_record(
        "AJIO",
        file,
        source_row,
        &pairs(&[
            ("Seller SKU", seller),
            ("Seller Style Code + Size", &both(style, size, '-')),
        ]),
        &pairs(&[("JIO_CODE", listing), ("EAN", ean), ("SELLER_SKU", seller)]),
    );
    with_ids(r, listing, ean, seller)
}

fn product_name_key(v: &str) -> String {
    NOT_ALNUM.replace_all(&v.trim().to_uppercase(), " ").trim().to_string()
}

fn ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// `load_meesho_xlsx`'s records of a sheet's rows: a numeric style id takes the one style family its exact
/// product name has elsewhere.
pub fn meesho_records(rows: &[(usize, FileRow)], file: &str) -> Vec<Record> {
    let mut name_to_family: HashMap<String, Vec<String>> = HashMap::new();
    for (_, row) in rows {
        if let Some(p) = parse_and_clean(&format!("{}-{}", get(row, "style id"), get(row, "variation"))) {
            let fam = name_to_family
                .entry(product_name_key(get(row, "product name")))
                .or_default();
            if !fam.contains(&p.my_sku) {
                fam.push(p.my_sku);
            }
        }
    }
    rows.iter()
        .map(|(source_row, row)| {
            let (catalog, product, style) = (get(row, "catalog id"), get(row, "product id"), get(row, "style id"));
            let (variation_id, size) = (get(row, "variation id"), get(row, "variation"));
            let constructed = both(style, size, '-');
            let mut candidates = pairs(&[("Style ID + Variation", &constructed)]);
            if parse_and_clean(&constructed).is_none() && ascii_digits(style) {
                let fam = name_to_family.get(&product_name_key(get(row, "product name")));
                if let Some(f) = fam.filter(|f| f.len() == 1) {
                    candidates.push((
                        "Product Name exact family + Variation".into(),
                        format!("{}-{size}", f[0]),
                    ));
                }
            }
            let listing = if product.is_empty() || size.is_empty() {
                product.to_string()
            } else {
                format!("{product}_{size}")
            };
            let channel = if catalog.is_empty() || size.is_empty() {
                catalog.to_string()
            } else {
                format!("{catalog}_{size}")
            };
            let r = make_record(
                "MEESHO",
                file,
                *source_row,
                &candidates,
                &pairs(&[
                    ("PRODUCT_ID_SIZE", &listing),
                    ("CATALOG_ID_SIZE", &channel),
                    ("PRODUCT_ID_VARIATION_ID", &both(product, variation_id, '_')),
                    ("CATALOG_ID_VARIATION_ID", &both(catalog, variation_id, '_')),
                    ("CONSTRUCTED_SKU", &constructed),
                ]),
            );
            with_ids(r, &listing, &channel, &constructed)
        })
        .collect()
}

/// `load_flipkart_xls`'s record of one row.
pub fn flipkart_record(row: &FileRow, file: &str, source_row: usize) -> Record {
    let (seller, listing, serial) = (
        get(row, "seller sku id"),
        get(row, "listing id"),
        get(row, "flipkart serial number"),
    );
    let r = make_record(
        "FLIPKART",
        file,
        source_row,
        &pairs(&[("Seller SKU Id", seller)]),
        &pairs(&[
            ("LISTING_ID", listing),
            ("SELLER_SKU", seller),
            ("SERIAL_NUMBER", serial),
        ]),
    );
    with_ids(r, listing, serial, seller)
}

/// `load_snapdeal_xlsx`'s record of one row (None without a SUPC).
pub fn snapdeal_record(row: &FileRow, file: &str, source_row: usize) -> Option<Record> {
    let (listing, seller) = (get(row, "supc"), get(row, "sku code"));
    if listing.is_empty() {
        return None;
    }
    let r = make_record(
        "SNAPDEAL",
        file,
        source_row,
        &pairs(&[("SKU Code", seller)]),
        &pairs(&[("LISTING_ID", listing), ("SELLER_SKU", seller), ("SUPC", listing)]),
    );
    Some(with_ids(r, listing, listing, seller))
}

/// The records of one portal file.
pub fn load_records(path: &Path, loader: Loader) -> Result<Vec<Record>> {
    let file = name_of(path);
    let numbered = |rows: Vec<FileRow>| rows.into_iter().enumerate().map(|(i, r)| (i + 2, fold_row(&r)));
    Ok(match loader {
        Loader::Myntra => numbered(dict_rows(path, ',')?)
            .map(|(i, r)| myntra_record(&r, &file, i))
            .collect(),
        Loader::Nykaa => numbered(dict_rows(path, ',')?)
            .map(|(i, r)| nykaa_record(&r, &file, i))
            .collect(),
        Loader::Amazon => numbered(dict_rows(path, '\t')?)
            .map(|(i, r)| amazon_record(&r, &file, i))
            .collect(),
        Loader::Flipkart => flipkart_rows(path)?
            .iter()
            .map(|(i, r)| flipkart_record(r, &file, *i))
            .collect(),
        Loader::Meesho => meesho_records(&meesho_rows(path)?, &file),
        Loader::Ajio => ajio_rows(path)?.iter().map(|(i, r)| jio_record(r, &file, *i)).collect(),
        Loader::Snapdeal => snapdeal_rows(path)?
            .iter()
            .filter_map(|(i, r)| snapdeal_record(r, &file, *i))
            .collect(),
    })
}

/// `load_portal_records`: every portal file's records, files by name.
pub fn load_portal_records(dir: &Path) -> Result<Vec<Record>> {
    let mut out = vec![];
    for (path, loader) in portal_files(dir)? {
        out.extend(load_records(&path, loader)?);
    }
    Ok(out)
}

impl BrandIndex {
    /// A Flipkart listings row: the brand from the title, else the SKU prefix.
    pub fn flipkart(&mut self, row: &FileRow, file: &str) {
        let seller = get(row, "seller sku id");
        let (brand, kind) = title_or_prefix_brand(get(row, "product title"), seller, "FLIPKART");
        self.add(
            "FLIPKART",
            brand,
            &[seller, get(row, "listing id"), get(row, "flipkart serial number")],
            &[seller],
            &format!("{file}: {kind}"),
        );
    }

    /// A Meesho inventory row: the brand from the catalog name, else the product name, else the prefix.
    pub fn meesho(&mut self, row: &FileRow, file: &str) {
        let (style, size) = (get(row, "style id"), get(row, "variation"));
        let constructed = if style.is_empty() || size.is_empty() {
            style.to_string()
        } else {
            format!("{style}-{size}")
        };
        let (mut brand, mut kind) = title_or_prefix_brand(get(row, "catalog name"), &constructed, "MEESHO");
        if brand.is_empty() {
            (brand, kind) = title_or_prefix_brand(get(row, "product name"), &constructed, "MEESHO");
        }
        let (product, catalog, vid) = (get(row, "product id"), get(row, "catalog id"), get(row, "variation id"));
        self.add(
            "MEESHO",
            brand,
            &[
                &format!("{product}_{size}"),
                &format!("{catalog}_{size}"),
                &format!("{product}_{vid}"),
                &format!("{catalog}_{vid}"),
                &constructed,
            ],
            &[&constructed],
            &format!("{file}: {kind}"),
        );
    }

    /// An AJIO inventory row: the brand from the SKU prefix.
    pub fn ajio(&mut self, row: &FileRow, file: &str) {
        let (seller, style, size) = (get(row, "seller sku"), get(row, "seller style code"), get(row, "size"));
        let brand = prefix_brand(if seller.is_empty() { style } else { seller }, "AJIO");
        let style_size = format!("{style}-{size}");
        self.add(
            "AJIO",
            brand,
            &[get(row, "jiocode"), get(row, "ean"), seller, &style_size],
            &[seller, &style_size],
            &format!("{file}: portal SKU prefix"),
        );
    }

    /// A Snapdeal catalog row: the brand from the product name, else the SKU prefix.
    pub fn snapdeal(&mut self, row: &FileRow, file: &str) {
        let seller = get(row, "sku code");
        let (brand, kind) = title_or_prefix_brand(get(row, "product name"), seller, "SNAPDEAL");
        self.add(
            "SNAPDEAL",
            brand,
            &[get(row, "supc"), seller],
            &[seller],
            &format!("{file}: {kind}"),
        );
    }
}

/// `build_brand_indexes`: the brand evidence of every portal file of the folder.
pub fn build_brand_indexes(dir: &Path) -> Result<BrandIndex> {
    let mut index = BrandIndex::default();
    for (path, loader) in portal_files(dir)? {
        let file = name_of(&path);
        match loader {
            Loader::Myntra => dict_rows(&path, ',')?.iter().for_each(|r| index.myntra(r, &file)),
            Loader::Amazon => dict_rows(&path, '\t')?.iter().for_each(|r| index.amazon(r, &file)),
            Loader::Nykaa => dict_rows(&path, ',')?.iter().for_each(|r| index.nykaa(r, &file)),
            Loader::Flipkart => flipkart_rows(&path)?.iter().for_each(|(_, r)| index.flipkart(r, &file)),
            Loader::Meesho => meesho_rows(&path)?.iter().for_each(|(_, r)| index.meesho(r, &file)),
            Loader::Ajio => ajio_rows(&path)?.iter().for_each(|(_, r)| index.ajio(r, &file)),
            Loader::Snapdeal => {
                let grid = Book::open(&path)?.grid_at(0, Mode::Xlsx)?;
                sheet_rows(&grid, 0, 1)
                    .1
                    .iter()
                    .for_each(|(_, r)| index.snapdeal(r, &file));
            }
        }
    }
    Ok(index)
}

/// `find_oms_export`: OMSGuru's channel listing export in the folder, loose or zipped (file, zip entry); the
/// newest when there are several.
pub fn find_oms_export(dir: &Path) -> Result<Option<(PathBuf, Option<String>)>> {
    let mut best: Option<(std::time::SystemTime, PathBuf, Option<String>)> = None;
    for path in files_by_name(dir)? {
        let mut found = vec![];
        match suffix(&path).as_str() {
            "zip" => {
                let file = std::fs::File::open(&path)?;
                let archive = zip::ZipArchive::new(file).with_context(|| format!("opening {}", path.display()))?;
                for entry in archive.file_names().filter_map(Result::ok) {
                    if entry.to_lowercase().contains(OMS_HINT) {
                        found.push(Some(entry.to_string()));
                    }
                }
            }
            "csv" if name_of(&path).to_lowercase().contains(OMS_HINT) => found.push(None),
            _ => {}
        }
        let when = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        for entry in found {
            if best.as_ref().is_none_or(|(t, _, _)| when > *t) {
                best = Some((when, path.clone(), entry));
            }
        }
    }
    Ok(best.map(|(_, p, e)| (p, e)))
}

/// `load_oms_rows`: OMSGuru's listings as (row, channel listing SKU code, listing id, channel, product SKU code),
/// the seller entity cut off the channel name.
pub fn load_oms_rows(dir: &Path) -> Result<Vec<Input>> {
    let Some((path, entry)) = find_oms_export(dir)? else {
        bail!(
            "No OMS channel-listing export (*{OMS_HINT}*.csv, loose or zipped) found in {}",
            dir.display()
        );
    };
    let data = match entry {
        None => read_text(&path)?,
        Some(e) => {
            let mut archive = zip::ZipArchive::new(std::fs::File::open(&path)?)?;
            let mut bytes = vec![];
            archive.by_name(&e)?.read_to_end(&mut bytes)?;
            let s = String::from_utf8_lossy(&bytes).into_owned();
            s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s)
        }
    };
    Ok(dict_of(csv_rows(&data, ','))
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            let row = fold_row(raw);
            let channel = ENTITY.replace(get(&row, "channel name"), "").into_owned();
            (
                i + 2,
                get(&row, "channel listing sku code").to_string(),
                get(&row, "channel listing id").to_string(),
                channel,
                get(&row, "product skucode").to_string(),
            )
        })
        .collect())
}
