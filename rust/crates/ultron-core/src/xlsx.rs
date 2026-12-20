//! xlsx files: new ones written with rust_xlsxwriter (Python: `ultron/workings/core/xlsx.py`, xlsxwriter), and
//! any workbook read with calamine (Python: python-calamine).
//!
//! Writing keeps Python's promises: dates and times come out as Excel dates (yyyy-mm-dd hh:mm:ss), empty cells
//! stay empty, text is never turned into a number, a formula or a link, and a sheet name loses the characters Excel
//! refuses, is cut to 31 characters and made unique in the workbook ([`sheet_name`], the same names as Python).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use calamine::{Data, Reader, open_workbook_auto};
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use polars::prelude::{Column, DataFrame};
/// The writer itself, for a working whose workbook needs more than [`write_sheets`] (formulas, tables, names).
pub use rust_xlsxwriter;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};

const BAD: [char; 7] = ['\\', '/', '*', '?', ':', '[', ']'];

/// One cell's value, read or to be written.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Date(NaiveDate),
    DateTime(NaiveDateTime),
}

impl Cell {
    /// The value as Python's `str()` would show it (for column widths and text frames).
    pub fn text(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Cell::Int(i) => i.to_string(),
            Cell::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 => format!("{f:.1}"),
            Cell::Float(f) => f.to_string(),
            Cell::Text(s) => s.clone(),
            Cell::Date(d) => d.format("%Y-%m-%d").to_string(),
            Cell::DateTime(t) => t.format("%Y-%m-%d %H:%M:%S").to_string(),
        }
    }

    fn blank(&self) -> bool {
        matches!(self, Cell::Empty) || matches!(self, Cell::Float(f) if f.is_nan())
    }
}

impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        Cell::Text(s.to_string())
    }
}

/// An Excel sheet name for `name`: refused characters out, 31 characters, unique in the workbook (any case).
pub fn sheet_name(name: &str, taken: &HashSet<String>) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if BAD.contains(&c) { '-' } else { c })
        .take(31)
        .collect();
    let base = if cleaned.is_empty() {
        "Sheet".to_string()
    } else {
        cleaned
    };
    let taken: HashSet<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    let (mut out, mut n) = (base.clone(), 2);
    while taken.contains(&out.to_lowercase()) {
        out = format!("{} {n}", base.chars().take(28).collect::<String>());
        n += 1;
    }
    out
}

/// A sheet to write: its name, header row and rows.
pub struct Sheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

/// How to write ([`write_sheets`]); the defaults match Python's keyword defaults.
#[derive(Clone, Debug)]
pub struct Options {
    pub bold_header: bool,
    pub freeze: bool,
    pub auto_width: bool,
    pub max_width: usize,
    pub autofilter: bool,
    /// The number format of a date with its time (Python's `datetime_format`); None: yyyy-mm-dd hh:mm:ss.
    pub datetime_format: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            bold_header: false,
            freeze: false,
            auto_width: false,
            max_width: 60,
            autofilter: false,
            datetime_format: None,
        }
    }
}

fn excel_datetime(t: &NaiveDateTime) -> Result<ExcelDateTime> {
    Ok(
        ExcelDateTime::from_ymd(t.year() as u16, t.month() as u8, t.day() as u8)?.and_hms(
            t.hour() as u16,
            t.minute() as u8,
            f64::from(t.second()) + f64::from(t.nanosecond()) / 1e9,
        )?,
    )
}

/// Writes the sheets into one xlsx at `path` (its folder made); the path.
pub fn write_sheets(path: &Path, sheets: &[Sheet], opts: &Options) -> Result<PathBuf> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut wb = Workbook::new();
    let head = Format::new().set_bold();
    let when = Format::new().set_num_format(opts.datetime_format.as_deref().unwrap_or("yyyy-mm-dd hh:mm:ss"));
    let day = Format::new().set_num_format("yyyy-mm-dd");
    let mut taken = HashSet::new();
    for sheet in sheets {
        let ws = wb.add_worksheet();
        let name = sheet_name(&sheet.name, &taken);
        ws.set_name(&name)?;
        taken.insert(name);
        let mut widths: Vec<usize> = sheet.headers.iter().map(|h| h.chars().count()).collect();
        for (c, h) in sheet.headers.iter().enumerate() {
            if opts.bold_header {
                ws.write_string_with_format(0, c as u16, h, &head)?;
            } else {
                ws.write_string(0, c as u16, h)?;
            }
        }
        let mut last = 0u32;
        for (r, row) in sheet.rows.iter().enumerate() {
            let r = r as u32 + 1;
            last = r;
            for (c, v) in row.iter().enumerate() {
                if v.blank() {
                    continue;
                }
                let col = c as u16;
                match v {
                    Cell::DateTime(t) => {
                        ws.write_datetime_with_format(r, col, excel_datetime(t)?, &when)?;
                    }
                    Cell::Date(d) => {
                        let t = d.and_hms_opt(0, 0, 0).ok_or_else(|| anyhow!("bad date"))?;
                        ws.write_datetime_with_format(r, col, excel_datetime(&t)?, &day)?;
                    }
                    Cell::Bool(b) => {
                        ws.write_boolean(r, col, *b)?;
                    }
                    Cell::Int(i) => {
                        ws.write_number(r, col, *i as f64)?;
                    }
                    Cell::Float(f) => {
                        ws.write_number(r, col, *f)?;
                    }
                    Cell::Text(s) => {
                        ws.write_string(r, col, s)?;
                    }
                    Cell::Empty => {}
                }
                if opts.auto_width && c < widths.len() {
                    widths[c] = widths[c].max(v.text().chars().count());
                }
            }
        }
        if opts.freeze {
            ws.set_freeze_panes(1, 0)?;
        }
        if opts.autofilter && !sheet.headers.is_empty() {
            ws.autofilter(0, 0, last, sheet.headers.len() as u16 - 1)?;
        }
        if opts.auto_width {
            for (c, w) in widths.iter().enumerate() {
                ws.set_column_width(c as u16, (w + 2).min(opts.max_width) as f64)?;
            }
        }
    }
    wb.save(path).with_context(|| format!("writing {}", path.display()))?;
    Ok(path.to_path_buf())
}

fn excel_serial(serial: f64) -> Option<NaiveDateTime> {
    // Excel's day 0 is 1899-12-30 (the 1900 leap-year bug folded in), as calamine and openpyxl read it
    let base = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let millis = (serial * 86_400_000.0).round() as i64;
    base.checked_add_signed(chrono::TimeDelta::milliseconds(millis))
}

fn cell_of(d: &Data) -> Cell {
    match d {
        Data::Empty | Data::Error(_) => Cell::Empty,
        Data::Bool(b) => Cell::Bool(*b),
        Data::Int(i) => Cell::Int(*i),
        Data::Float(f) => Cell::Float(*f),
        Data::String(s) => Cell::Text(s.clone()),
        Data::DateTime(t) => match excel_serial(t.as_f64()) {
            Some(dt) if dt.time() == chrono::NaiveTime::MIN => Cell::Date(dt.date()),
            Some(dt) => Cell::DateTime(dt),
            None => Cell::Float(t.as_f64()),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => Cell::Text(s.clone()),
    }
}

/// The sheet names of a workbook, in order.
pub fn sheet_names(path: &Path) -> Result<Vec<String>> {
    let wb = open_workbook_auto(path).with_context(|| format!("opening {}", path.display()))?;
    Ok(wb.sheet_names().to_vec())
}

/// Every row of one sheet (the first when `sheet` is None) as typed cells, the header row included.
pub fn read_rows(path: &Path, sheet: Option<&str>) -> Result<Vec<Vec<Cell>>> {
    let mut wb = open_workbook_auto(path).with_context(|| format!("opening {}", path.display()))?;
    let name = match sheet {
        Some(s) => s.to_string(),
        None => wb
            .sheet_names()
            .first()
            .cloned()
            .ok_or_else(|| anyhow!("{} has no sheets", path.display()))?,
    };
    let range = wb
        .worksheet_range(&name)
        .with_context(|| format!("sheet {name} of {}", path.display()))?;
    Ok(range.rows().map(|row| row.iter().map(cell_of).collect()).collect())
}

/// Every row of one sheet from cell A1 (python-calamine's `to_python(skip_empty_area=False)`): empty rows and
/// columns before the first value are kept, so a row's cells stand at their column; every row has the sheet's width.
pub fn read_grid(path: &Path, sheet: &str) -> Result<Vec<Vec<Cell>>> {
    let mut wb = open_workbook_auto(path).with_context(|| format!("opening {}", path.display()))?;
    let range = wb
        .worksheet_range(sheet)
        .with_context(|| format!("sheet {sheet} of {}", path.display()))?;
    let Some(end) = range.end() else {
        return Ok(Vec::new());
    };
    let range = range.range((0, 0), end);
    Ok(range.rows().map(|row| row.iter().map(cell_of).collect()).collect())
}

/// One sheet as a DataFrame of text columns (the first row is the header; a missing or repeated header gets a
/// unique name). Every value is kept as its text, as the workings read the portals' files: the calculation decides
/// what is a number.
pub fn read_frame(path: &Path, sheet: Option<&str>) -> Result<DataFrame> {
    let rows = read_rows(path, sheet)?;
    let Some((header, body)) = rows.split_first() else {
        return Ok(DataFrame::empty());
    };
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = HashSet::new();
    let mut columns = Vec::with_capacity(width);
    for c in 0..width {
        let mut name = header.get(c).map(Cell::text).unwrap_or_default().trim().to_string();
        if name.is_empty() {
            name = format!("column_{}", c + 1);
        }
        let (base, mut n) = (name.clone(), 2);
        while !seen.insert(name.clone()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        let values: Vec<Option<String>> = body
            .iter()
            .map(|r| r.get(c).filter(|v| !v.blank()).map(Cell::text))
            .collect();
        columns.push(Column::new(name.into(), values));
    }
    Ok(DataFrame::new_infer_height(columns)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_names_like_python() {
        let mut taken = HashSet::new();
        assert_eq!(sheet_name("a/b:c", &taken), "a-b-c");
        assert_eq!(sheet_name("", &taken), "Sheet");
        let long = "x".repeat(40);
        assert_eq!(sheet_name(&long, &taken).chars().count(), 31);
        taken.insert("List".to_string());
        assert_eq!(sheet_name("list", &taken), "list 2");
        taken.insert("list 2".to_string());
        assert_eq!(sheet_name("LIST", &taken), "LIST 3");
    }

    #[test]
    fn write_then_read_back() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("out/report.xlsx");
        let when = NaiveDate::from_ymd_opt(2026, 12, 14)
            .and_then(|d| d.and_hms_opt(9, 40, 0))
            .expect("date");
        let rows = vec![
            vec![Cell::from("00123"), Cell::Int(5), Cell::DateTime(when)],
            vec![Cell::from("=1+1"), Cell::Float(f64::NAN), Cell::Date(when.date())],
        ];
        let sheets = [
            Sheet {
                name: "Orders".into(),
                headers: vec!["SKU".into(), "Qty".into(), "When".into()],
                rows,
            },
            Sheet {
                name: "orders".into(),
                headers: vec!["x".into()],
                rows: vec![],
            },
        ];
        let opts = Options {
            bold_header: true,
            freeze: true,
            auto_width: true,
            ..Options::default()
        };
        write_sheets(&path, &sheets, &opts).expect("write");

        assert_eq!(sheet_names(&path).expect("names"), ["Orders", "orders 2"]);
        let back = read_rows(&path, Some("Orders")).expect("read");
        assert_eq!(back[1][0], Cell::from("00123")); // text stays text
        assert_eq!(back[1][1], Cell::Float(5.0));
        assert_eq!(back[1][2], Cell::DateTime(when));
        assert_eq!(back[2][0], Cell::from("=1+1")); // never a formula
        assert_eq!(back[2][1], Cell::Empty); // NaN is an empty cell
        assert_eq!(back[2][2], Cell::Date(when.date()));

        let frame = read_frame(&path, None).expect("frame");
        assert_eq!(frame.shape(), (2, 3));
        assert_eq!(
            frame.get_column_names().iter().map(|n| n.as_str()).collect::<Vec<_>>(),
            ["SKU", "Qty", "When"]
        );
    }
}
