//! Workbook and CSV reading as the Python engine reads them (python-calamine's values through `_cell`, openpyxl's
//! formula text for the previous master), the xlsxwriter calls the engine makes, and a cell-by-cell compare of two
//! workbooks (a rehearsal's master against the one the Python run wrote).

#![allow(clippy::type_complexity)]

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use calamine::{Data, Reader, Xlsx, open_workbook};
use rust_xlsxwriter::{Format, Formula, Note, Url, Worksheet};
use serde_json::{Value, json};

use super::{V, dt_serial, serial_dt};

pub type Row = Vec<Option<V>>;

/// One cell as `_cell` gives it: '' as None, a whole float as an int, a date cell as a time, an error as its text.
pub fn cell(d: &Data) -> Option<V> {
    match d {
        Data::Empty => None,
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => (!s.is_empty()).then(|| V::s(s)),
        Data::Error(e) => Some(V::s(e.to_string())),
        Data::Bool(b) => Some(V::Bool(*b)),
        Data::Int(i) => Some(V::Int(*i)),
        Data::Float(f) if f.is_nan() => None,
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => Some(V::Int(*f as i64)),
        Data::Float(f) => Some(V::Float(*f)),
        Data::DateTime(t) => serial_dt(t.as_f64()).map(V::Dt),
    }
}

/// The sheet names from the workbook's own index (engine `_sheet_names`), else calamine's.
pub fn sheet_names(path: &Path) -> Vec<String> {
    let from_zip = || -> Option<Vec<String>> {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
        let mut text = String::new();
        z.by_name("xl/workbook.xml").ok()?.read_to_string(&mut text).ok()?;
        let re = regex::Regex::new(r#"<sheet[^>]*?name="([^"]*)""#).ok()?;
        let names: Vec<String> = re
            .captures_iter(&text)
            .map(|c| {
                c[1].replace("&amp;", "&")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&apos;", "'")
            })
            .collect();
        (!names.is_empty()).then_some(names)
    };
    from_zip().unwrap_or_else(|| {
        open_workbook::<Xlsx<_>, _>(path)
            .map(|wb| wb.sheet_names().to_vec())
            .unwrap_or_default()
    })
}

/// Every row of a sheet from A1 (None: the first sheet). With `formulas`, a formula cell reads as its text
/// ("=..."), as openpyxl's data_only=False read gives it.
pub fn rows(path: &Path, sheet: Option<&str>, formulas: bool) -> Result<Vec<Row>> {
    let mut wb: Xlsx<_> = open_workbook(path).with_context(|| format!("{} not readable", path.display()))?;
    let name = match sheet {
        Some(s) => s.to_string(),
        None => wb.sheet_names().first().cloned().context("no sheet")?,
    };
    let range = wb.worksheet_range(&name)?;
    let mut out: Vec<Row> = Vec::new();
    if let Some((r0, c0)) = range.start() {
        for (i, row) in range.rows().enumerate() {
            let r = r0 as usize + i;
            while out.len() < r {
                out.push(Vec::new());
            }
            let mut cells: Row = vec![None; c0 as usize];
            cells.extend(row.iter().map(cell));
            out.push(cells);
        }
    }
    if formulas
        && let Ok(f) = wb.worksheet_formula(&name)
        && let Some((r0, c0)) = f.start()
    {
        for (i, row) in f.rows().enumerate() {
            for (j, text) in row.iter().enumerate() {
                if text.is_empty() {
                    continue;
                }
                let (r, c) = (r0 as usize + i, c0 as usize + j);
                while out.len() <= r {
                    out.push(Vec::new());
                }
                if out[r].len() <= c {
                    out[r].resize(c + 1, None);
                }
                out[r][c] = Some(V::s(format!("={text}")));
            }
        }
    }
    // a row of nothing at the end is not a row (calamine's range ends at the last cell)
    while out.last().is_some_and(|r| r.iter().all(Option::is_none)) {
        out.pop();
    }
    Ok(out)
}

/// A CSV file's rows as Python's csv.reader gives them (utf-8-sig).
pub fn csv(path: &Path) -> Result<Vec<Vec<String>>> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).into_owned();
    Ok(crate::master_files::csv_rows(&text, ','))
}

/// engine `_hdr_of`: the headers as text, trailing empty ones cut.
pub fn header_of(row: &[Option<V>]) -> Vec<String> {
    let mut h: Vec<String> = row
        .iter()
        .map(|v| match v {
            None => String::new(),
            Some(V::Str(s)) if s.is_empty() => String::new(),
            Some(v) => v.text().trim().to_string(),
        })
        .collect();
    while h.last().is_some_and(String::is_empty) {
        h.pop();
    }
    h
}

// ------------------------------------------------------------------------------------------------ writing

/// The formats a master's sheets are written with (engine `build_formats`).
pub struct Formats {
    pub head: Format,
    pub head_work: Format,
    pub band: Format,
    pub band_total: Format,
    pub date: Format,
    pub alert: Format,
    pub money: Format,
    pub num: Format,
    pub count: Format,
    pub amount: Format,
    pub tot_mid: Format,
    pub tot_mid_count: Format,
    pub tot_mid_amount: Format,
    pub tot_grand: Format,
    pub tot_grand_count: Format,
    pub tot_grand_amount: Format,
}

fn bold() -> Format {
    Format::new()
        .set_bold()
        .set_font_color(rust_xlsxwriter::Color::Black)
        .set_font_size(10)
}

fn thin(f: Format) -> Format {
    f.set_border_bottom(rust_xlsxwriter::FormatBorder::Thin)
        .set_border_bottom_color(rust_xlsxwriter::Color::RGB(0xBFBFBF))
}

pub const WORK_FILL: u32 = 0xFFFF00;
pub const BAND_FILL: u32 = 0xD9E1F2;

impl Formats {
    pub fn new() -> Self {
        let head = thin(
            bold()
                .set_align(rust_xlsxwriter::FormatAlign::Center)
                .set_align(rust_xlsxwriter::FormatAlign::VerticalCenter),
        );
        let fill = |f: Format, rgb: u32| f.set_background_color(rust_xlsxwriter::Color::RGB(rgb));
        let tot = |rgb: u32| fill(bold(), rgb);
        Self {
            head_work: fill(head.clone(), WORK_FILL),
            head,
            band: fill(thin(Format::new()), BAND_FILL),
            band_total: thin(fill(bold(), BAND_FILL).set_num_format("0.00")),
            date: Format::new().set_num_format("dd-mm-yyyy"),
            alert: Format::new()
                .set_background_color(rust_xlsxwriter::Color::RGB(0xFFC7CE))
                .set_font_color(rust_xlsxwriter::Color::RGB(0x9C0006))
                .set_bold(),
            money: Format::new().set_num_format("0.00"),
            num: Format::new().set_num_format("0"),
            count: Format::new().set_num_format("0"),
            amount: Format::new().set_num_format("#,##0.00"),
            tot_mid: tot(BAND_FILL),
            tot_mid_count: tot(BAND_FILL).set_num_format("0"),
            tot_mid_amount: tot(BAND_FILL).set_num_format("#,##0.00"),
            tot_grand: tot(WORK_FILL),
            tot_grand_count: tot(WORK_FILL).set_num_format("0"),
            tot_grand_amount: tot(WORK_FILL).set_num_format("#,##0.00"),
        }
    }
}

impl Default for Formats {
    fn default() -> Self {
        Self::new()
    }
}

/// A formula's saved value as xlsxwriter writes it (`str(value)`; a whole float as Python prints it).
pub fn result_text(v: &V) -> String {
    match v {
        V::Bool(b) => (if *b { "TRUE" } else { "FALSE" }).into(),
        V::Dt(t) => crate::shadow_kit::py_float(dt_serial(t)),
        other => other.text(),
    }
}

/// xlsxwriter's `write()` of a value (a "=..." text as a formula, a link as a link, a time with the date format).
pub fn write(ws: &mut Worksheet, row: u32, col: u16, v: &V, fmt: Option<&Format>, date: &Format) -> Result<()> {
    match v {
        V::Str(s) if s.starts_with('=') => {
            let f = Formula::new(s.as_str()).set_result("0");
            match fmt {
                Some(f2) => ws.write_formula_with_format(row, col, f, f2)?,
                None => ws.write_formula(row, col, f)?,
            };
        }
        V::Str(s) if s.is_empty() => {
            if let Some(f) = fmt {
                ws.write_blank(row, col, f)?;
            }
        }
        V::Str(s) if is_url(s) && s.len() <= 2079 => {
            match fmt {
                Some(f) => ws.write_url_with_format(row, col, Url::new(s.as_str()), f)?,
                None => ws.write_url(row, col, Url::new(s.as_str()))?,
            };
        }
        V::Str(s) => {
            match fmt {
                Some(f) => ws.write_string_with_format(row, col, s, f)?,
                None => ws.write_string(row, col, s)?,
            };
        }
        V::Int(_) | V::Float(_) => {
            let n = v.num().unwrap_or(0.0);
            match fmt {
                Some(f) => ws.write_number_with_format(row, col, n, f)?,
                None => ws.write_number(row, col, n)?,
            };
        }
        V::Bool(b) => {
            match fmt {
                Some(f) => ws.write_boolean_with_format(row, col, *b, f)?,
                None => ws.write_boolean(row, col, *b)?,
            };
        }
        V::Dt(t) => {
            ws.write_number_with_format(row, col, dt_serial(t), fmt.unwrap_or(date))?;
        }
    }
    Ok(())
}

/// xlsxwriter's `write_string()`: text as text, whatever it reads like.
pub fn write_text(ws: &mut Worksheet, row: u32, col: u16, s: &str, fmt: Option<&Format>) -> Result<()> {
    match fmt {
        Some(f) => ws.write_string_with_format(row, col, s, f)?,
        None => ws.write_string(row, col, s)?,
    };
    Ok(())
}

fn is_url(s: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:(?:ftp|http)s?://|mailto:|(?:in|ex)ternal:)").expect("url regex")
    });
    RE.is_match(s)
}

/// A formula with its saved value.
pub fn formula(ws: &mut Worksheet, row: u32, col: u16, text: &str, fmt: Option<&Format>, value: &V) -> Result<()> {
    let f = Formula::new(text).set_result(result_text(value));
    match fmt {
        Some(x) => ws.write_formula_with_format(row, col, f, x)?,
        None => ws.write_formula(row, col, f)?,
    };
    Ok(())
}

/// A header note (xlsxwriter `write_comment` with its width and height, no author).
pub fn note(ws: &mut Worksheet, row: u32, col: u16, text: &str) -> Result<()> {
    let n = Note::new(text).add_author_prefix(false).set_width(430).set_height(230);
    ws.insert_note(row, col, &n)?;
    Ok(())
}

/// xlsxwriter's column letters (`xl_col_to_name`, A for 0).
pub fn col_name(col: usize) -> String {
    let mut n = col + 1;
    let mut out = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        out.push(b'A' + r as u8);
        n = (n - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------ compare

/// A workbook as text cells: sheet -> (row, col) -> its value, a formula cell as "=formula -> saved value".
pub fn cells(path: &Path) -> Result<BTreeMap<String, BTreeMap<(usize, usize), String>>> {
    let shown = |v: &V| match v {
        V::Float(f) => format!("{f}"),
        // past 2**53 a whole number is the same double in Excel however its digits were written
        // (Python writes 890123456789012352, the Rust writer 890123456789012400): compare them as that double
        V::Int(n) if n.unsigned_abs() > (1u64 << 53) => format!("{}", *n as f64),
        V::Int(n) => format!("{n}"),
        V::Dt(t) => t.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
        other => other.text(),
    };
    let mut out = BTreeMap::new();
    for name in sheet_names(path) {
        let mut sheet = BTreeMap::new();
        for (r, row) in rows(path, Some(&name), false)?.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                if let Some(v) = v {
                    sheet.insert((r, c), shown(v));
                }
            }
        }
        for (r, row) in rows(path, Some(&name), true)?.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                if let Some(V::Str(f)) = v
                    && f.starts_with('=')
                {
                    let value = sheet.get(&(r, c)).cloned().unwrap_or_default();
                    if !value.starts_with('=') || value == *f {
                        sheet.insert((r, c), format!("{f} -> {}", if value == *f { "" } else { &value }));
                    }
                }
            }
        }
        out.insert(name, sheet);
    }
    Ok(out)
}

/// The cells that differ between two workbooks: (sheet, row, col, python, rust), at most `cap`.
pub fn differences(python: &Path, rust: &Path, cap: usize) -> Result<Vec<(String, usize, usize, String, String)>> {
    let (a, b) = (cells(python)?, cells(rust)?);
    let mut out = Vec::new();
    let names: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let empty = BTreeMap::new();
    for name in names {
        let (pa, pb) = (a.get(name).unwrap_or(&empty), b.get(name).unwrap_or(&empty));
        let keys: std::collections::BTreeSet<_> = pa.keys().chain(pb.keys()).collect();
        for k in keys {
            if pa.get(k) != pb.get(k) && out.len() < cap {
                out.push((
                    name.clone(),
                    k.0,
                    k.1,
                    pa.get(k).cloned().unwrap_or_default(),
                    pb.get(k).cloned().unwrap_or_default(),
                ));
            }
        }
    }
    Ok(out)
}

/// What kind of value a compared cell holds, for the public log (never the value itself).
fn cell_kind(v: Option<&String>) -> &'static str {
    match v {
        None => "none",
        Some(t) if t.is_empty() => "empty",
        Some(t) if t.starts_with('=') => "formula",
        Some(t) if t.parse::<i64>().is_ok() => "int",
        Some(t) if t.parse::<f64>().is_ok() => {
            if t.contains('e') || t.contains('E') {
                "exp"
            } else {
                "dec"
            }
        }
        Some(t) if t.len() == 23 && t.as_bytes()[4] == b'-' && t.as_bytes()[10] == b' ' => "date",
        Some(t) if t.trim() != t => "text-spaced",
        Some(_) => "text",
    }
}

/// The sheets and columns of a cell compare that differ, for the public log: names and counts only.
pub fn where_differ(c: &Value) -> String {
    let mut parts = Vec::new();
    for (sheet, v) in c["sheets"].as_object().into_iter().flatten() {
        if v["differ"].as_u64().unwrap_or(0) == 0 {
            continue;
        }
        let cols: Vec<String> = v["columns"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, n)| format!("{k} {n}"))
            .take(12)
            .collect();
        let kinds: Vec<String> = v["kinds"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, n)| format!("{k} {n}"))
            .take(6)
            .collect();
        parts.push(format!("{sheet}: {} [{}]", cols.join(", "), kinds.join(", ")));
    }
    let names = |k: &str| -> Vec<String> {
        c[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    };
    let (py, rs) = (names("python"), names("rust"));
    if py != rs {
        parts.push(format!("sheets python {} / rust {}", py.join("|"), rs.join("|")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join("; "))
    }
}

/// Two workbooks cell by cell: {same, sheets of each, per sheet how many cells differ and in which columns}. Values
/// never leave this (the public log shows counts and column labels only).
pub fn compare(python: &Path, rust: &Path) -> Result<Value> {
    let (a, b) = (cells(python)?, cells(rust)?);
    let mut sheets = serde_json::Map::new();
    let mut same = a.keys().eq(b.keys());
    for (name, pa) in &a {
        let empty = BTreeMap::new();
        let pb = b.get(name).unwrap_or(&empty);
        let keys: std::collections::BTreeSet<_> = pa.keys().chain(pb.keys()).collect();
        let differ = keys.iter().filter(|k| pa.get(**k) != pb.get(**k)).count();
        if differ > 0 {
            same = false;
        }
        // per column (named by Python's first-row label, else its letter): how many cells differ
        let mut by_col: BTreeMap<String, usize> = BTreeMap::new();
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new(); // python kind > rust kind, never the values
        for k in keys.iter().filter(|k| pa.get(**k) != pb.get(**k)) {
            // a header label only: never a formula, a figure or a saved value (a total row above the header
            // would put business figures in the public log), else the column's letter
            let plain = |h: &&String| {
                !h.is_empty()
                    && h.len() <= 40
                    && !h.starts_with('=')
                    && !h.contains("->")
                    && !h.chars().any(|c| c.is_ascii_digit())
            };
            let label = pa
                .get(&(0, k.1))
                .filter(plain)
                .or_else(|| pa.get(&(1, k.1)).filter(plain))
                .cloned()
                .unwrap_or_else(|| format!("column {}", col_name(k.1)));
            *by_col.entry(label).or_default() += 1;
            let pair = format!("{}>{}", cell_kind(pa.get(*k)), cell_kind(pb.get(*k)));
            *kinds.entry(pair).or_default() += 1;
        }
        sheets.insert(
            name.clone(),
            json!({"cells": pa.len(), "differ": differ, "columns": by_col, "kinds": kinds}),
        );
    }
    Ok(
        json!({"same": same, "python": a.keys().collect::<Vec<_>>(), "rust": b.keys().collect::<Vec<_>>(),
              "sheets": sheets}),
    )
}
