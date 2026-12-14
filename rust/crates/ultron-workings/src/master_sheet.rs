//! MasterSheet (`workings/master_sheet/pipeline.py`, `status_sheet.py`, `cost_sheet.py`): the workbook read
//! (MASTER DATA by header, the owner's sheets cell for cell), the Google Sheet's SIMILER and FABRIC CODE tabs put in,
//! the tool's supporting/ files written, the run (`master_steps::update`), STATUS, COST and SIZE, and the workbook
//! written anew. As a shadow it reads the same files the Python run read, writes its workbook to a folder of its own
//! and compares; it uploads and sends nothing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use calamine::{Data, Reader, open_workbook_auto};
use chrono::{Datelike, NaiveDateTime, Timelike};
use rust_xlsxwriter::{Color, ExcelDateTime, Format, FormatBorder, Workbook};
use serde_json::{Value, json};

use crate::master_files::{Book, Mode, dt_of};
use crate::master_map::Input;
use crate::master_rows::Row;
use crate::master_sku::text;
use crate::master_steps::{BASE_COLUMNS, MASTER_COLUMNS, WIDTH, update};
use crate::shadow_kit::{Bundle, Report, as_text, py_float};

pub const FILE: &str = "MasterSheet.xlsx";
pub const SHEET: &str = "MASTER DATA";
const OLD_SHEET: &str = "Master";
const MADE: [&str; 6] = [
    SHEET,
    OLD_SHEET,
    "PORTAL COMBINED",
    "REMOVED LISTINGS",
    "UNMAPPED LISTINGS",
    "NEED DATA",
];
const REMARK: &str = "REMARK";
const STATUS: &str = "STATUS";
const SIZE: &str = "SIZE";
const COST: &str = "COST";
const AFTER_DESIGN: [&str; 3] = [COST, STATUS, SIZE];
const MASTER: &str = "MASTER SKU";
const FABRIC: &str = "FABRIC CODE";
const FABRIC_COLUMNS: [&str; 2] = ["SKU", "FABRCI CODE"];
pub const SIZES: &str = "SIZES";
pub const LAUNCH: &str = "LAUNCH DATE & SIZE COUNT";
const FINAL_MY: usize = 8;
const MY: usize = 5;

/// An owner's sheet: (NAME IN CAPITALS, headers, rows, merged ranges (first row, first col, last row, last col)
/// with the header as row 0).
pub type OwnSheet = (String, Vec<Value>, Vec<Vec<Value>>, Vec<(usize, usize, usize, usize)>);

/// The owner's names for the tool's two FINAL columns.
fn sheet_name_of(c: &str) -> &str {
    match c {
        "FINAL SKU" => "MASTER SKU",
        "FINAL MY SKU" => "MASTER STYLE CODE",
        other => other,
    }
}

fn tool_name_of(c: &str) -> &str {
    match c {
        "MASTER SKU" => "FINAL SKU",
        "MASTER STYLE CODE" => "FINAL MY SKU",
        other => other,
    }
}

/// core/master_sheet.py `sheet_of`: the sheet called `name`, whatever its case or spacing.
pub fn sheet_of<'a>(names: &'a [String], name: &str) -> Option<&'a String> {
    let key = name.to_uppercase().replace(' ', "");
    names.iter().find(|n| n.to_uppercase().replace(' ', "") == key)
}

/// Python's `str()` of a cell (unlike `text`, a string as it is).
pub fn py_cell(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_f64() => py_float(n.as_f64().unwrap_or(f64::NAN)),
        Value::Null => "None".into(),
        other => text(other),
    }
}

fn key(v: &Value) -> String {
    text(v).to_uppercase()
}

/// `master_rows`: MASTER DATA (or Master) in MASTER_COLUMNS order, read by header, values as openpyxl had them.
pub fn master_rows(path: &Path) -> Result<Vec<Row>> {
    let mut book = Book::open(path)?;
    let name = sheet_of(&book.names, SHEET)
        .or_else(|| sheet_of(&book.names, OLD_SHEET))
        .cloned()
        .ok_or_else(|| anyhow!("{FILE} has no {SHEET} sheet (sheets: {})", book.names.join(", ")))?;
    let grid = book.grid(&name, Mode::Xlsx)?;
    let headers: Vec<String> = grid
        .first()
        .map(|r| r.iter().map(|v| tool_name_of(&text(v)).to_string()).collect())
        .unwrap_or_default();
    let missing: Vec<&str> = BASE_COLUMNS
        .iter()
        .copied()
        .filter(|c| !headers.iter().any(|h| h == c))
        .collect();
    let twice: Vec<&str> = MASTER_COLUMNS
        .iter()
        .copied()
        .filter(|c| headers.iter().filter(|h| h == c).count() > 1)
        .collect();
    if !missing.is_empty() || !twice.is_empty() {
        bail!("Unexpected {name} columns: missing {missing:?}, twice {twice:?} in {headers:?}");
    }
    let moves: Vec<(usize, usize)> = headers
        .iter()
        .enumerate()
        .filter_map(|(s, n)| MASTER_COLUMNS.iter().position(|c| c == n).map(|d| (s, d)))
        .collect();
    Ok(grid
        .iter()
        .skip(1)
        .map(|values| {
            let mut row = vec![Value::Null; WIDTH];
            for &(s, d) in &moves {
                if let Some(v) = values.get(s) {
                    row[d] = v.clone();
                }
            }
            row
        })
        .collect())
}

/// `default_columns`: MASTER DATA's columns when the sheet has no order of its own.
pub fn default_columns() -> Vec<String> {
    let names: Vec<String> = MASTER_COLUMNS.iter().map(|c| sheet_name_of(c).to_string()).collect();
    let at = names.iter().position(|n| n == "DESIGN-NO").map_or(0, |i| i + 1);
    let mut out: Vec<String> = names[..at].to_vec();
    out.extend(AFTER_DESIGN.iter().map(|s| s.to_string()));
    out.extend(names[at..].iter().cloned());
    out.push(REMARK.into());
    out
}

/// `column_order`: (MASTER DATA's columns in the sheet's order, the sheet's columns the run does not know).
pub fn column_order(path: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let mut book = Book::open(path)?;
    let first = match sheet_of(&book.names, SHEET).cloned() {
        Some(name) => book.grid(&name, Mode::Raw)?.into_iter().next().unwrap_or_default(),
        None => vec![],
    };
    let known = default_columns();
    let heads: Vec<String> = first.iter().map(|v| sheet_name_of(&text(v)).to_string()).collect();
    let mut order: Vec<String> = vec![];
    for h in &heads {
        if known.contains(h) && !order.contains(h) {
            order.push(h.clone());
        }
    }
    for (i, c) in known.iter().enumerate() {
        if !order.contains(c) {
            let at = if i == 0 {
                0
            } else {
                order.iter().position(|o| *o == known[i - 1]).map_or(0, |p| p + 1)
            };
            order.insert(at, c.clone());
        }
    }
    Ok((
        order,
        heads
            .into_iter()
            .filter(|h| !h.is_empty() && !known.contains(h))
            .collect(),
    ))
}

fn blank(v: &Value) -> bool {
    v.is_null() || v.as_str() == Some("")
}

/// `own_sheets`: every sheet the run does not make, cell for cell.
pub fn own_sheets(path: &Path) -> Result<Vec<OwnSheet>> {
    let mut book = Book::open(path)?;
    let mut out = vec![];
    for name in book.names.clone() {
        if MADE.iter().any(|m| sheet_of(std::slice::from_ref(&name), m).is_some()) {
            continue;
        }
        let mut raw = book.grid(&name, Mode::Raw)?;
        while raw.last().is_some_and(|r| r.iter().all(blank)) {
            raw.pop();
        }
        let headers: Vec<Value> = raw
            .first()
            .map(|r| {
                r.iter()
                    .map(|v| {
                        if v.is_null() {
                            Value::String(String::new())
                        } else {
                            v.clone()
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let merges = book.merges(&name);
        let rows = if raw.is_empty() { vec![] } else { raw[1..].to_vec() };
        out.push((name.to_uppercase(), headers, rows, merges));
    }
    Ok(out)
}

/// status_sheet.py `master_sku_sheet`: MASTER SKU as the Google Sheet's SIMILER tab has it.
pub fn master_sku_sheet(sheets: Vec<OwnSheet>, similar: (Vec<Value>, Vec<Vec<Value>>)) -> Vec<OwnSheet> {
    let at = sheets.iter().position(|s| s.0 == MASTER).unwrap_or(0);
    let mut out: Vec<OwnSheet> = sheets[..at].iter().filter(|s| s.0 != MASTER).cloned().collect();
    out.push((MASTER.into(), similar.0, similar.1, vec![]));
    out.extend(sheets[at..].iter().filter(|s| s.0 != MASTER).cloned());
    out
}

/// status_sheet.py `fabric_sheet`: FABRIC CODE from the Google Sheet, a SKU only the workbook has keeping its code.
pub fn fabric_sheet(sheets: Vec<OwnSheet>, fabric: &[(String, String)]) -> Result<(Vec<OwnSheet>, usize)> {
    let mut out = vec![];
    let mut old: Vec<Vec<Value>> = vec![];
    let mut at = sheets.len();
    let codes: HashSet<&str> = fabric.iter().map(|(k, _)| k.as_str()).collect();
    for (i, (name, headers, rows, merges)) in sheets.into_iter().enumerate() {
        if name != FABRIC {
            out.push((name, headers, rows, merges));
            continue;
        }
        at = i;
        let mut rows = rows;
        for &(r0, c0, r1, c1) in &merges {
            let top = rows
                .get(r0.max(1) - 1)
                .and_then(|r| r.get(c0))
                .cloned()
                .unwrap_or(Value::Null);
            for r in r0.max(1)..=r1 {
                for c in c0..=c1 {
                    if let Some(v) = rows.get_mut(r - 1).and_then(|row| row.get_mut(c)) {
                        *v = top.clone();
                    }
                }
            }
        }
        let head: Vec<String> = headers.iter().map(key).collect();
        let sku = head
            .iter()
            .position(|h| h == "SKU")
            .context("FABRIC CODE has no SKU column")?;
        let code = ["FABRCI CODE", "FABRIC CODE"]
            .iter()
            .find_map(|n| head.iter().position(|h| h == n))
            .context("FABRIC CODE has no fabric code column")?;
        let cell = |r: &Vec<Value>, i: usize| r.get(i).cloned().unwrap_or(Value::Null);
        old = rows
            .iter()
            .filter(|r| {
                let k = key(&cell(r, sku));
                !codes.contains(k.as_str()) && !k.is_empty() && !text(&cell(r, code)).is_empty()
            })
            .map(|r| vec![Value::String(key(&cell(r, sku))), Value::String(text(&cell(r, code)))])
            .collect();
    }
    let mut rows: Vec<Vec<Value>> = fabric
        .iter()
        .map(|(k, v)| vec![Value::String(k.clone()), Value::String(v.clone())])
        .collect();
    let n = old.len();
    rows.extend(old);
    let headers = FABRIC_COLUMNS.iter().map(|h| Value::String(h.to_string())).collect();
    out.insert(at.min(out.len()), (FABRIC.into(), headers, rows, vec![]));
    Ok((out, n))
}

/// The supporting/ files' names and their header renames.
fn supporting(name: &str) -> Option<(&'static str, &'static [(&'static str, &'static str)])> {
    match name {
        "MASTER SKU" => Some((
            "Final Sku Sheet.xlsx",
            &[
                ("MASTER SKU", "FINAL SIZE SKU"),
                ("MASTER STYLE CODE", "FINAL MY SKU"),
                ("NEW SKU", "SIZE SKU"),
                ("NEW STYLE", "MY SKU"),
                ("MASTER STYLE", "FINAL MY SKU"),
            ],
        )),
        "FABRIC CODE" => Some(("Fabric Code.xlsx", &[])),
        "LAUNCH DATE & SIZE COUNT" => Some(("Launch Dates.xlsx", &[])),
        _ => None,
    }
}

/// `supporting_files`: the owner's MASTER SKU / FABRIC CODE / LAUNCH DATE sheets as the tool's supporting/ files.
pub fn supporting_files(sheets: &[OwnSheet], folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    for name in ["MASTER SKU", "FABRIC CODE", "LAUNCH DATE & SIZE COUNT"] {
        let Some((file, rename)) = supporting(name) else {
            continue;
        };
        let Some((_, headers, rows, merges)) = sheets.iter().find(|s| s.0 == name) else {
            continue;
        };
        let headers: Vec<Value> = headers
            .iter()
            .map(|h| {
                let k = py_cell(h).trim().to_uppercase();
                rename
                    .iter()
                    .find(|(a, _)| *a == k)
                    .map_or(h.clone(), |(_, b)| Value::String(b.to_string()))
            })
            .collect();
        let sheet = WriteSheet {
            name: "Sheet1".into(),
            headers,
            rows: rows.clone(),
            merges: merges.clone(),
        };
        write_book(&folder.join(file), &[sheet], &Look::default())?;
    }
    Ok(())
}

/// A sheet to write: headers, rows, merged ranges (the header is row 0).
pub struct WriteSheet {
    pub name: String,
    pub headers: Vec<Value>,
    pub rows: Vec<Vec<Value>>,
    pub merges: Vec<(usize, usize, usize, usize)>,
}

/// core/xlsx.py `write_sheets`' options as MasterSheet uses them.
#[derive(Default)]
pub struct Look {
    pub accent_header: bool,
    pub freeze: bool,
    pub autofilter: bool,
    pub width: Option<f64>,
    pub date_format: Option<&'static str>,
}

fn excel_time(t: &NaiveDateTime) -> Result<ExcelDateTime> {
    Ok(
        ExcelDateTime::from_ymd(t.year() as u16, t.month() as u8, t.day() as u8)?.and_hms(
            t.hour() as u16,
            t.minute() as u8,
            f64::from(t.second()) + f64::from(t.nanosecond()) / 1e9,
        )?,
    )
}

fn put(ws: &mut rust_xlsxwriter::Worksheet, r: u32, c: u16, v: &Value, when: &Format, day: &Format) -> Result<()> {
    match v {
        Value::Null => {}
        Value::Bool(b) => {
            ws.write_boolean(r, c, *b)?;
        }
        Value::Number(n) => {
            ws.write_number(r, c, n.as_f64().unwrap_or(f64::NAN))?;
        }
        Value::String(s) => {
            if !s.is_empty() {
                ws.write_string(r, c, s)?;
            }
        }
        Value::Object(m) if m.contains_key("dt") => {
            let t = dt_of(v).ok_or_else(|| anyhow!("bad date {v}"))?;
            let f = if m.get("day").and_then(Value::as_bool) == Some(true) {
                day
            } else {
                when
            };
            ws.write_datetime_with_format(r, c, excel_time(&t)?, f)?;
        }
        other => {
            ws.write_string(r, c, other.to_string())?;
        }
    }
    Ok(())
}

/// Writes the sheets into one xlsx, as core/xlsx.py `write_sheets` does.
pub fn write_book(path: &Path, sheets: &[WriteSheet], look: &Look) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut wb = Workbook::new();
    let head = if look.accent_header {
        Some(
            Format::new()
                .set_bold()
                .set_font_color(Color::RGB(0xFFFFFF))
                .set_background_color(Color::RGB(0xC0504D))
                .set_border(FormatBorder::Thin),
        )
    } else {
        None
    };
    let when = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss");
    let day = Format::new().set_num_format(look.date_format.unwrap_or("yyyy-mm-dd"));
    let mut taken = HashSet::new();
    for sheet in sheets {
        let ws = wb.add_worksheet();
        let name = ultron_core::xlsx::sheet_name(&sheet.name, &taken);
        ws.set_name(&name)?;
        taken.insert(name);
        for (c, h) in sheet.headers.iter().enumerate() {
            let h = py_cell(h);
            match &head {
                Some(f) => ws.write_string_with_format(0, c as u16, &h, f)?,
                None => ws.write_string(0, c as u16, &h)?,
            };
        }
        let mut last = 0u32;
        for (r, row) in sheet.rows.iter().enumerate() {
            let r = r as u32 + 1;
            last = r;
            for (c, v) in row.iter().enumerate() {
                put(ws, r, c as u16, v, &when, &day)?;
            }
        }
        if look.freeze {
            ws.set_freeze_panes(1, 0)?;
        }
        if look.autofilter && !sheet.headers.is_empty() {
            ws.autofilter(0, 0, last, sheet.headers.len() as u16 - 1)?;
        }
        if let Some(w) = look.width
            && !sheet.headers.is_empty()
        {
            for c in 0..sheet.headers.len() as u16 {
                ws.set_column_width(c, w)?;
            }
        }
        for &(r0, c0, r1, c1) in &sheet.merges {
            let value = if r0 == 0 {
                sheet.headers.get(c0).cloned()
            } else {
                sheet.rows.get(r0 - 1).and_then(|r| r.get(c0)).cloned()
            }
            .unwrap_or(Value::Null);
            if (r0, c0) != (r1, c1) {
                ws.merge_range(r0 as u32, c0 as u16, r1 as u32, c1 as u16, "", &Format::new())?;
            }
            put(ws, r0 as u32, c0 as u16, &value, &when, &day)?;
        }
    }
    wb.save(path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// status_sheet.py `_size`: the sizes in capitals, blanks out.
fn size_text(v: &Value) -> String {
    key(v)
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

/// status_sheet.py `size_pairs`: style -> sizes from each SIZE column and the style column on its left.
pub fn size_pairs(head: &[Value], rows: &[Vec<Value>]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for at in (1..head.len())
        .filter(|&i| ["SIZE", "SIZES"].contains(&key(&head[i]).as_str()) && !key(&head[i - 1]).is_empty())
    {
        for r in rows {
            let sku = r.get(at - 1).map(key).unwrap_or_default();
            let size = r.get(at).map(size_text).unwrap_or_default();
            if !sku.is_empty() && !size.is_empty() && !sku.starts_with('#') && !size.starts_with('#') {
                out.insert(sku, size);
            }
        }
    }
    out
}

/// `statuses_of`: STATUS of a row's MY SKU, else of its MASTER STYLE CODE.
pub fn statuses_of(rows: &[Row], status: &HashMap<String, String>) -> Vec<String> {
    rows.iter()
        .map(|r| {
            status
                .get(&key(&r[MY]))
                .filter(|s| !s.is_empty())
                .or_else(|| status.get(&key(&r[FINAL_MY])))
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

/// cost_sheet.py `costs_of`: one style, one cost.
pub fn costs_of(rows: &[Row], costs: &HashMap<String, Value>) -> Vec<Value> {
    rows.iter()
        .map(|r| costs.get(&key(&r[FINAL_MY])).cloned().unwrap_or(Value::Null))
        .collect()
}

/// `sizes_of`: SIZE of a row from the SIZES tab, else from the LAUNCH DATE & SIZE COUNT sheet; where each came from.
pub fn sizes_of(
    rows: &[Row],
    size: &HashMap<String, String>,
    sheets: &[OwnSheet],
) -> (Vec<String>, BTreeMap<String, i64>) {
    let mut default = HashMap::new();
    for (name, headers, rows, _) in sheets {
        if name == LAUNCH {
            default = size_pairs(headers, rows);
        }
    }
    let (mut out, mut where_) = (vec![], BTreeMap::new());
    for r in rows {
        let keys = [key(&r[MY]), key(&r[FINAL_MY])];
        let mut got = keys.iter().find_map(|k| size.get(k)).cloned().unwrap_or_default();
        let mut source = if got.is_empty() { "" } else { SIZES };
        if got.is_empty() {
            got = keys.iter().find_map(|k| default.get(k)).cloned().unwrap_or_default();
            source = if got.is_empty() { "" } else { LAUNCH };
        }
        out.push(got);
        *where_.entry(source.to_string()).or_insert(0) += 1;
    }
    (out, where_)
}

/// `write`: MASTER DATA in the owner's column order, then the owner's sheets.
pub fn write(path: &Path, rows: &[Row], parts: &Parts, sheets: &[OwnSheet], order: &[String]) -> Result<()> {
    let mut made: Vec<String> = MASTER_COLUMNS.iter().map(|c| sheet_name_of(c).to_string()).collect();
    made.extend([COST, REMARK, STATUS, SIZE].iter().map(|s| s.to_string()));
    let (mut a, mut b) = (order.to_vec(), made.clone());
    a.sort();
    b.sort();
    if a != b {
        bail!("MASTER DATA column order is not the run's columns: {order:?}");
    }
    let at: Vec<usize> = order
        .iter()
        .map(|h| made.iter().position(|m| m == h).unwrap_or(0))
        .collect();
    let or_none = |s: &str| {
        if s.is_empty() {
            Value::Null
        } else {
            Value::String(s.to_string())
        }
    };
    let data: Vec<Vec<Value>> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut full = row.clone();
            full.push(parts.costs[i].clone());
            full.push(or_none(&parts.remarks[i]));
            full.push(or_none(&parts.statuses[i]));
            full.push(or_none(&parts.sizes[i]));
            at.iter().map(|&j| full[j].clone()).collect()
        })
        .collect();
    let mut out = vec![WriteSheet {
        name: SHEET.into(),
        headers: order.iter().map(|h| Value::String(h.clone())).collect(),
        rows: data,
        merges: vec![],
    }];
    out.extend(sheets.iter().map(|(name, h, rows, m)| WriteSheet {
        name: name.clone(),
        headers: h.clone(),
        rows: rows.clone(),
        merges: m.clone(),
    }));
    let look = Look {
        accent_header: true,
        freeze: true,
        autofilter: true,
        width: Some(20.0),
        date_format: Some("mm-dd-yy"),
    };
    write_book(path, &out, &look)
}

/// STATUS, COST, SIZE and REMARK per row.
pub struct Parts {
    pub remarks: Vec<String>,
    pub statuses: Vec<String>,
    pub costs: Vec<Value>,
    pub sizes: Vec<String>,
}

/// A workbook's cells, sheet by sheet, as calamine reads them back (an empty text is an empty cell).
pub fn read_back(path: &Path) -> Result<Vec<(String, Vec<Vec<Value>>)>> {
    let mut wb = open_workbook_auto(path).with_context(|| format!("opening {}", path.display()))?;
    let mut out = vec![];
    for name in wb.sheet_names().to_vec() {
        let range = wb.worksheet_range(&name).map_err(|e| anyhow!("{name}: {e}"))?;
        let (r0, c0) = range.start().map_or((0, 0), |(r, c)| (r as usize, c as usize));
        let mut grid = vec![vec![Value::Null; c0 + range.width()]; r0 + range.height()];
        for (r, c, d) in range.cells() {
            grid[r0 + r][c0 + c] = match d {
                Data::Empty | Data::Error(_) => Value::Null,
                Data::String(s) if s.is_empty() => Value::Null,
                Data::String(s) => Value::String(s.clone()),
                Data::Bool(b) => Value::Bool(*b),
                Data::Int(i) => json!(*i as f64),
                Data::Float(f) => json!(f),
                Data::DateTime(t) => json!(t.as_f64()),
                Data::DateTimeIso(s) | Data::DurationIso(s) => Value::String(s.clone()),
            };
        }
        for row in grid.iter_mut() {
            while row.last().is_some_and(Value::is_null) {
                row.pop();
            }
        }
        while grid.last().is_some_and(Vec::is_empty) {
            grid.pop();
        }
        out.push((name, grid));
    }
    Ok(out)
}

/// A recorded cell table: a datetime came as {"dt": ...} (the hook's `cells`).
fn table(v: &Value) -> Vec<Vec<Value>> {
    v.as_array()
        .map(|rows| rows.iter().map(|r| r.as_array().cloned().unwrap_or_default()).collect())
        .unwrap_or_default()
}

fn text_map(v: &Value) -> HashMap<String, String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((as_text(p.get(0)?), as_text(p.get(1)?))))
                .collect()
        })
        .unwrap_or_default()
}

fn pairs_of(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((as_text(p.get(0)?), as_text(p.get(1)?))))
                .collect()
        })
        .unwrap_or_default()
}

fn inputs_of(v: &Value) -> Vec<Input> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let t = t.as_array()?;
                    Some((
                        t.first().and_then(Value::as_i64).unwrap_or(0) as usize,
                        as_text(t.get(1)?),
                        as_text(t.get(2)?),
                        as_text(t.get(3)?),
                        as_text(t.get(4)?),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What the whole run gives: rows, REMARK, STATUS, COST, SIZE and the counts (as Python's `counts`).
pub struct Run {
    pub rows: Vec<Row>,
    pub parts: Parts,
    pub counts: Value,
    pub sheets: Vec<OwnSheet>,
    pub order: Vec<String>,
}

/// The run from the workbook, the Google Sheet's data and the portal folder (`pipeline.run` without the downloads,
/// the message and the upload).
#[allow(clippy::too_many_arguments)]
pub fn run(
    base: &Path,
    src: &Path,
    sheets_path: &Path,
    inputs: &Path,
    work: &Path,
    google: &Google,
    costs: &HashMap<String, Value>,
    disabled: &HashSet<String>,
    unmanaged: &[Input],
) -> Result<Run> {
    let existing = master_rows(base)?;
    let (order, _) = column_order(src)?;
    let sheets = own_sheets(sheets_path)?;
    let (sheets, own_codes) = fabric_sheet(master_sku_sheet(sheets, google.similar.clone()), &google.fabric)?;
    let supporting = work.join("supporting");
    supporting_files(&sheets, &supporting)?;
    let up = update(existing, inputs, &supporting, disabled, unmanaged)?;
    let statuses = statuses_of(&up.rows, &google.status);
    let costs = costs_of(&up.rows, costs);
    let (sizes, size_from) = sizes_of(&up.rows, &google.size, &sheets);
    let mut counts = up.counts;
    let mut no_cost: Vec<String> = up
        .rows
        .iter()
        .zip(&costs)
        .zip(&statuses)
        .filter(|((_, c), s)| c.is_null() && *s == "ACTIVE")
        .map(|((r, _), _)| text(&r[FINAL_MY]))
        .filter(|s| !s.is_empty())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    no_cost.sort();
    let mut status: BTreeMap<String, i64> = BTreeMap::new();
    for s in &statuses {
        *status.entry(s.clone()).or_insert(0) += 1;
    }
    let o = counts.as_object_mut().context("counts")?;
    o.insert("costed".into(), json!(costs.iter().filter(|c| !c.is_null()).count()));
    o.insert("no_cost".into(), json!(no_cost));
    o.insert("status".into(), json!(status));
    o.insert("fabric".into(), json!(google.fabric.len()));
    o.insert("own_codes".into(), json!(own_codes));
    o.insert("similar".into(), json!(google.similar.1.len()));
    o.insert("size_from".into(), json!(size_from));
    let parts = Parts {
        remarks: up.remarks,
        statuses,
        costs,
        sizes,
    };
    Ok(Run {
        rows: up.rows,
        parts,
        counts,
        sheets,
        order,
    })
}

/// The Google Sheet ACTIVE INACTIVE SHEET as the run read it.
pub struct Google {
    pub status: HashMap<String, String>,
    pub size: HashMap<String, String>,
    pub similar: (Vec<Value>, Vec<Vec<Value>>),
    pub fabric: Vec<(String, String)>,
}

/// The shadow: the Python run's inputs, the same run in Rust, the workbook written locally and compared cell for cell.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("master-sheet");
    let path = |k: &str| -> Result<PathBuf> { Ok(PathBuf::from(b.text(k)?)) };
    let google = Google {
        status: text_map(b.get("status")?),
        size: text_map(b.get("size")?),
        similar: (
            b.get("similar_head")?.as_array().cloned().unwrap_or_default(),
            table(b.get("similar_rows")?),
        ),
        fabric: pairs_of(b.get("fabric")?),
    };
    let costs: HashMap<String, Value> = b
        .get("costs")?
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((as_text(p.get(0)?), p.get(1)?.clone())))
                .collect()
        })
        .unwrap_or_default();
    let disabled: HashSet<String> = b
        .get("disabled")?
        .as_array()
        .map(|a| a.iter().map(as_text).collect())
        .unwrap_or_default();
    let unmanaged = inputs_of(b.get("unmanaged")?);
    let work = std::env::temp_dir().join(format!("ultron-shadow-master-sheet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let got = run(
        &path("base")?,
        &path("src")?,
        &path("sheets_path")?,
        &path("inputs")?,
        &work,
        &google,
        &costs,
        &disabled,
        &unmanaged,
    );
    let got = match got {
        Ok(g) => g,
        Err(e) => {
            r.failed("master sheet run", &e);
            return Ok(r);
        }
    };
    r.same_value(
        "MASTER DATA rows",
        b.get("rows")?,
        &Value::Array(got.rows.iter().map(|x| Value::Array(x.clone())).collect()),
    );
    r.same_value("REMARK", b.get("remarks")?, &json!(got.parts.remarks));
    r.same_value("STATUS", b.get("statuses")?, &json!(got.parts.statuses));
    r.same_value("COST", b.get("cost_list")?, &Value::Array(got.parts.costs.clone()));
    r.same_value("SIZE", b.get("sizes")?, &json!(got.parts.sizes));
    r.same_value("counts", b.get("counts")?, &got.counts);
    r.same_value("column order", b.get("order")?, &json!(got.order));
    let out = work.join(FILE);
    match write(&out, &got.rows, &got.parts, &got.sheets, &got.order) {
        Err(e) => r.failed("workbook written", &e),
        Ok(()) => {
            let cells = |p: &Path| -> Value {
                read_back(p)
                    .map(|s| Value::Array(s.into_iter().map(|(n, g)| json!([n, g])).collect()))
                    .unwrap_or_else(|e| json!(e.to_string()))
            };
            if b.has("out_cells") {
                r.same_value("workbook cells", b.value("out_cells"), &cells(&out));
            } else if let Ok(py) = path("out")
                && py.is_file()
            {
                r.same_value("workbook cells", &cells(&py), &cells(&out));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    Ok(r)
}

/// Writes the made-up fixture of rust/fixtures/master_sheet.json (tools/master_sheet_fixtures.py) under `root`: text
/// files row by row, workbooks cell by cell with their merges (the repo keeps no xlsx or csv).
pub fn write_fixture(spec: &Value, root: &Path) -> Result<()> {
    for f in spec["files"].as_array().context("files")? {
        let path = root.join(f["path"].as_str().context("path")?);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if f["kind"] == "text" {
            let delim = f["delimiter"].as_str().unwrap_or(",");
            let body: String = f["rows"]
                .as_array()
                .context("rows")?
                .iter()
                .map(|r| {
                    let cells: Vec<String> = r.as_array().into_iter().flatten().map(as_text).collect();
                    cells.join(delim) + "\n"
                })
                .collect();
            std::fs::write(&path, body)?;
            continue;
        }
        let mut wb = Workbook::new();
        let day = Format::new().set_num_format("yyyy-mm-dd");
        for sheet in f["sheets"].as_array().context("sheets")? {
            let ws = wb.add_worksheet();
            ws.set_name(sheet["name"].as_str().context("name")?)?;
            for (r, row) in sheet["rows"].as_array().context("rows")?.iter().enumerate() {
                for (c, v) in row.as_array().into_iter().flatten().enumerate() {
                    put(ws, r as u32, c as u16, v, &day, &day)?;
                }
            }
            for m in sheet["merges"].as_array().into_iter().flatten() {
                let n: Vec<u32> = m
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .map(|x| x as u32)
                    .collect();
                let rows = sheet["rows"].as_array().context("rows")?;
                let top = rows
                    .get(n[0] as usize)
                    .and_then(|r| r.get(n[1] as usize))
                    .map(as_text)
                    .unwrap_or_default();
                ws.merge_range(n[0], n[1] as u16, n[2], n[3] as u16, &top, &Format::new())?;
            }
        }
        wb.save(&path).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}
