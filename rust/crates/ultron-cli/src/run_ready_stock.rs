//! `ultron run ready-stock-orders` (workings/ready_stock_orders/pipeline.py, 10:01 AM daily): every OMSGuru order of a
//! ready stock SKU in Drive AGENT WORK/READY STOCK ORDER TRACKING/ORDER SHEET.xlsx, with its status, and the Telegram
//! text. The rules are the shadow's (`ultron_workings::ready_stock`); this file reads, writes and sends.
//!
//! Same reads as Python: READY STOCK MASTER SHEET.xlsx (the only SKU list), ORDER SHEET.xlsx as it is on Drive, and
//! OMSGuru's order list from READY_STOCK_DAYS days back (never before 1 Dec 2026) in one window per warehouse. The
//! workbook is written anew with the same sheets, columns and cells and put back under the same name; the text and,
//! with more than SHOW_SKUS new SKUs, the NEW ORDERS sheet go to Telegram.
//!
//! A rehearsal runs after the Python run has already put its workbook on Drive, so it merges into the sheet as the
//! Python run read it (`in` of its bundle) and checks that its own read of the Drive file gives the sheet the Python
//! run wrote (`rehearsal ready-stock-orders sheet read back: same | differs`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, NaiveDateTime, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::num;
use ultron_core::drive::{Drive, XLSX, agent_folder};
use ultron_core::xlsx::{Cell, Options, Sheet, read_grid, sheet_names, write_sheets};
use ultron_workings::ready_stock::{self, FOLDER, MASTER, ORDERS, Row, SHOW_SKUS};
use ultron_workings::shadow_kit::{parse_date, parse_time, time_text};

use crate::run::{Ctx, omsguru, python_bundle};

/// The sheet's columns, in order.
pub const HEAD: [&str; 8] = [
    "DATE",
    "PACKLOG DATE",
    "PORTAL",
    "ORDER ID",
    "SKU",
    "QTY",
    "STATUS",
    "REMARK",
];
/// A column added later: a sheet written before it gets it blank.
const ADDED: [&str; 1] = ["PACKLOG DATE"];
/// The owner's start (8 Dec 2026): orders are never read from before this day.
const FIRST_DAY: (i32, u32, u32) = (2026, 12, 1);
/// How a date with its time is shown in the sheets (Python's `datetime_format`).
const WHEN_FORMAT: &str = "dd-mm-yyyy hh:mm AM/PM";
/// The formats a DATE cell written as text is read in (Python `as_when`), in order; the date-only ones are midnight.
const TIME_FORMATS: [&str; 3] = ["%d-%m-%Y %I:%M %p", "%d-%m-%Y %H:%M", "%Y-%m-%d %H:%M:%S"];
const DAY_FORMATS: [&str; 4] = ["%d-%m-%Y", "%Y-%m-%d", "%d/%m/%Y", "%d-%b-%Y"];

/// A cell as python-calamine hands it to Python, in the recorder's encoding: empty as "", a number as int or float, a
/// day as "YYYY-MM-DD", a time as "YYYY-MM-DD HH:MM:SS.ffffff".
pub(crate) fn py_value(c: &Cell) -> Value {
    match c {
        Cell::Empty => json!(""),
        Cell::Bool(b) => json!(b),
        Cell::Int(i) => json!(i),
        Cell::Float(f) => json!(f),
        Cell::Text(s) => json!(s),
        Cell::Date(d) => json!(d.format("%Y-%m-%d").to_string()),
        Cell::DateTime(t) => json!(time_text(t)),
    }
}

/// Python `as_when(v) or v`: a DATE / PACKLOG DATE cell as a time (a day alone: midnight; text in one of the known
/// formats: that time); anything else as it was.
fn as_when(c: &Cell) -> Value {
    let when = match c {
        Cell::DateTime(t) => Some(*t),
        Cell::Date(d) => d.and_hms_opt(0, 0, 0),
        Cell::Text(s) => {
            let s = s.trim();
            TIME_FORMATS
                .iter()
                .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
                .or_else(|| {
                    DAY_FORMATS
                        .iter()
                        .find_map(|f| NaiveDate::parse_from_str(s, f).ok())
                        .and_then(|d| d.and_hms_opt(0, 0, 0))
                })
        }
        _ => None,
    };
    when.map_or_else(|| py_value(c), |t| json!(time_text(&t)))
}

/// The text Python's `str()` gives a cell, stripped and in upper case (`norm`).
fn norm_cell(c: &Cell) -> String {
    ready_stock::norm(&py_value(c))
}

/// The first sheet's name.
fn first_sheet(path: &Path) -> Result<String> {
    sheet_names(path)?
        .into_iter()
        .next()
        .with_context(|| format!("{MASTER} has no sheet"))
}

/// `read_master`: the SKUs of the master's first sheet (its SKU column), sorted.
fn read_master(path: &Path) -> Result<Vec<String>> {
    let rows = read_grid(path, &first_sheet(path)?)?;
    let head: Vec<String> = rows
        .first()
        .map(|r| r.iter().map(norm_cell).collect())
        .unwrap_or_default();
    let Some(s) = head.iter().position(|h| h == "SKU") else {
        bail!("{MASTER} needs a SKU column");
    };
    let skus: BTreeSet<String> = rows
        .iter()
        .skip(1)
        .map(|r| r.get(s).map(norm_cell).unwrap_or_default())
        .filter(|k| !k.is_empty())
        .collect();
    if skus.is_empty() {
        bail!("{MASTER} lists no SKU");
    }
    Ok(skus.into_iter().collect())
}

/// The order sheets as read: their names in order, each sheet's rows in HEAD's order in the recorder's encoding (with
/// one more cell at the end: the row's place in `cells`), and every row's own cells (HEAD's order) to write back.
struct Read {
    names: Vec<String>,
    sheets: Vec<(String, Vec<Row>)>,
    cells: Vec<Vec<Cell>>,
}

/// `read_orders`: every sheet with a header row; a sheet without HEAD's columns stops the run (nothing of the team's
/// is lost); a row with no value is left out.
fn read_orders(path: Option<&Path>) -> Result<Read> {
    let mut out = Read {
        names: Vec::new(),
        sheets: Vec::new(),
        cells: Vec::new(),
    };
    let Some(path) = path else { return Ok(out) };
    for name in sheet_names(path)? {
        let rows = read_grid(path, &name)?;
        let head: Vec<String> = rows
            .first()
            .map(|r| r.iter().map(norm_cell).collect())
            .unwrap_or_default();
        if head.is_empty() {
            continue;
        }
        let missing: Vec<&str> = HEAD
            .iter()
            .filter(|h| !head.iter().any(|x| x == *h) && !ADDED.contains(h))
            .copied()
            .collect();
        if !missing.is_empty() {
            bail!(
                "{ORDERS} sheet {name} has no column {}: nothing changed",
                missing.join(", ")
            );
        }
        let idx: Vec<Option<usize>> = HEAD.iter().map(|h| head.iter().position(|x| x == h)).collect();
        let mut body = Vec::new();
        for r in rows.iter().skip(1) {
            let cells: Vec<Cell> = idx
                .iter()
                .map(|i| i.and_then(|i| r.get(i).cloned()).unwrap_or(Cell::Empty))
                .collect();
            let filled = cells.iter().any(|c| match c {
                Cell::Empty => false,
                Cell::Text(s) => !s.trim().is_empty(),
                _ => true,
            });
            if !filled {
                continue;
            }
            let mut row: Row = cells.iter().map(py_value).collect();
            row[0] = as_when(&cells[0]);
            row[1] = as_when(&cells[1]);
            row.push(json!(out.cells.len()));
            out.cells.push(cells);
            body.push(row);
        }
        out.names.push(name.clone());
        out.sheets.push((name, body));
    }
    Ok(out)
}

/// A row without the place mark `read_orders` added (the row as Python holds it).
fn plain(row: &Row) -> Row {
    row.iter().take(HEAD.len()).cloned().collect()
}

fn sheets_json(sheets: &[(String, Vec<Row>)]) -> Value {
    Value::Array(
        sheets
            .iter()
            .map(|(n, rows)| json!([n, rows.iter().map(plain).collect::<Vec<_>>()]))
            .collect(),
    )
}

/// A value in the recorder's encoding as the cell Python's write_sheets writes ("" and None empty).
fn value_cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Empty,
        Value::Bool(b) => Cell::Bool(*b),
        Value::Number(n) if !n.is_f64() => n.as_i64().map_or(Cell::Empty, Cell::Int),
        Value::Number(n) => Cell::Float(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) if s.is_empty() => Cell::Empty,
        Value::String(s) => match parse_time(s) {
            Some(t) if s.len() == 26 => Cell::DateTime(t),
            _ => Cell::Text(s.clone()),
        },
        other => Cell::Text(other.to_string()),
    }
}

/// A sheet row as written: DATE, PACKLOG DATE, QTY and STATUS as the rules left them; a row read from the sheet keeps
/// its own cells in the other columns (a day the team typed in REMARK stays a day).
fn row_cells(row: &Row, cells: &[Vec<Cell>]) -> Vec<Cell> {
    let own = row
        .get(HEAD.len())
        .and_then(Value::as_u64)
        .and_then(|i| cells.get(i as usize));
    (0..HEAD.len())
        .map(|c| match own {
            Some(own) if ![0, 1, 5, 6].contains(&c) => match &own[c] {
                Cell::Text(s) if s.is_empty() => Cell::Empty,
                other => other.clone(),
            },
            _ => row.get(c).map_or(Cell::Empty, value_cell),
        })
        .collect()
}

fn sheet_options() -> Options {
    Options {
        bold_header: true,
        freeze: true,
        autofilter: true,
        auto_width: true,
        datetime_format: Some(WHEN_FORMAT.into()),
        ..Options::default()
    }
}

/// Numbers as floats, so a sheet read back (QTY 3.0) and the sheet the Python run wrote (QTY 3) compare by value.
fn by_value(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(a) => Value::Array(a.iter().map(by_value).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), by_value(v))).collect()),
        other => other.clone(),
    }
}

fn sheets_of(v: &Value) -> Vec<(String, Vec<Row>)> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let rows = p[1]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| r.as_array().cloned().unwrap_or_default())
                .collect();
            (p[0].as_str().unwrap_or("").to_string(), rows)
        })
        .collect()
}

/// workings/ready_stock_orders/pipeline.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    // a rehearsal takes the Python run's day, so the same window is read
    let today = bundle
        .as_ref()
        .and_then(|b| b["today"].as_str().and_then(parse_date))
        .unwrap_or_else(|| Local::now().date_naive());
    let start = NaiveDate::from_ymd_opt(FIRST_DAY.0, FIRST_DAY.1, FIRST_DAY.2).context("first day")?;
    let first = match &ctx.since {
        Some(s) => start.max(NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").context("--since YYYY-MM-DD")?),
        None => start.max(today - TimeDelta::days(num("READY_STOCK_DAYS", 45))),
    };
    let work: PathBuf = ctx.dir.join("work");
    std::fs::create_dir_all(work.join("in"))?;

    let drive = Drive::connect().context("Drive")?;
    let root = agent_folder(&drive, &[FOLDER], false)?;
    let master = match &root {
        Some(r) => r.download(MASTER, &work.join(MASTER))?,
        None => None,
    };
    let (Some(root), Some(master)) = (root, master) else {
        bail!("AGENT WORK/{FOLDER}/{MASTER} not found: nothing changed");
    };
    let skus = read_master(&master)?;
    let drive_sheet = root.download(ORDERS, &work.join("in").join(ORDERS))?;
    let read = read_orders(drive_sheet.as_deref())?;

    let client = omsguru()?;
    let lines = client.order_lines_range(first, today, &[], 80)?;
    let portals: serde_json::Map<String, Value> = client
        .channel_names()?
        .into_iter()
        .map(|(k, v)| (k, json!(v)))
        .collect();
    let lines: Vec<Value> = lines
        .iter()
        .map(|l| {
            json!({
                "order": l.order,
                "ordered": time_text(&l.ordered),
                "packed": l.packed.as_ref().map(time_text),
                "channel": l.channel,
                "status": l.status,
                "skus": l.skus.iter().map(|(s, q)| json!([s, q])).collect::<Vec<_>>(),
            })
        })
        .collect();
    let found = ready_stock::ready_lines(&lines, &skus, &portals);
    println!(
        "{} OMSGuru order lines {first}..{today}, {} of ready stock SKUs",
        lines.len(),
        found.len()
    );
    ctx.fact("today", json!(today.format("%Y-%m-%d").to_string()));
    ctx.fact("first", json!(first.format("%Y-%m-%d").to_string()));
    ctx.fact("skus", json!(skus));
    ctx.fact("portals", Value::Object(portals.clone()));
    ctx.fact(
        "found",
        Value::Array(found.iter().map(|((o, s), row)| json!([[o, s], row])).collect()),
    );

    // what the merge starts from: the sheet as read, or in a rehearsal the sheet as the Python run read it
    let before = bundle.as_ref().and_then(|b| b.get("in"));
    let (names, sheets) = match before {
        Some(inp) => {
            let theirs = bundle.as_ref().map(|b| &b["out"]).filter(|o| !o.is_null());
            if let Some(out) = theirs {
                let mine = json!({"names": read.names, "sheets": sheets_json(&read.sheets)});
                let wrote = json!({"names": out["names"], "sheets": out["sheets"]});
                let same = by_value(&mine) == by_value(&wrote);
                println!(
                    "rehearsal {} sheet read back: {}",
                    ctx.bot,
                    if same { "same" } else { "differs" }
                );
                ctx.fact("read_back", json!({"same": same}));
            }
            let names: Vec<String> = inp["names"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|n| n.as_str().unwrap_or("").to_string())
                .collect();
            (names, sheets_of(&inp["sheets"]))
        }
        None => {
            if ctx.rehearse {
                println!(
                    "rehearsal {}: no Python bundle, merged into the sheet as it is on Drive now",
                    ctx.bot
                );
            }
            ctx.fact("in", json!({"names": read.names, "sheets": sheets_json(&read.sheets)}));
            (read.names.clone(), read.sheets.clone())
        }
    };
    let merged = ready_stock::merge(names, sheets, &found, &skus)?;

    let out_path = work.join(ORDERS);
    let written: Vec<Sheet> = merged
        .names
        .iter()
        .filter_map(|n| merged.sheets.iter().find(|(m, _)| m == n))
        .map(|(n, rows)| Sheet {
            name: n.clone(),
            headers: HEAD.iter().map(|h| (*h).to_string()).collect(),
            rows: rows.iter().map(|r| row_cells(r, &read.cells)).collect(),
        })
        .collect();
    write_sheets(&out_path, &written, &sheet_options())?;
    let shown = format!("AGENT WORK / {FOLDER}");
    ctx.put_drive(&root, &out_path, XLSX, &shown)?;

    let total: usize = merged.sheets.iter().map(|(_, r)| r.len()).sum();
    let units = ready_stock::new_units(&merged.added);
    let text = ready_stock::message(today, first, found.len(), &merged, &units);
    ctx.fact(
        "out",
        json!({
            "names": merged.names,
            "sheets": sheets_json(&merged.sheets),
            "added": merged.added,
            "changed": merged.changed,
            "removed": merged.removed,
            "total": total,
            "units": units.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "text": text,
        }),
    );
    ctx.send(&text)?;

    let listed = !units.is_empty() && units.len() <= SHOW_SKUS;
    if !units.is_empty() && !listed {
        let path = work.join(format!("NEW ORDERS {}.xlsx", today.format("%d-%m-%Y")));
        let sheets = [
            Sheet {
                name: "BY SKU".into(),
                headers: vec!["SKU".into(), "QTY".into()],
                rows: units
                    .iter()
                    .map(|(k, v)| vec![Cell::Text(k.clone()), Cell::Int(*v)])
                    .collect(),
            },
            Sheet {
                name: "NEW ORDERS".into(),
                headers: HEAD[..7].iter().map(|h| (*h).to_string()).collect(),
                rows: merged
                    .added
                    .iter()
                    .map(|r| r.iter().take(7).map(value_cell).collect())
                    .collect(),
            },
        ];
        write_sheets(&path, &sheets, &sheet_options())?;
        ctx.send_file(
            &path,
            &format!(
                "Ready stock new orders · {}: {} SKUs",
                today.format("%d %b %Y"),
                units.len()
            ),
        )?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Value {
        json!(s)
    }

    #[test]
    fn as_when_reads_what_python_reads() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 8).expect("test value");
        assert_eq!(as_when(&Cell::Date(d)), t("2026-12-08 00:00:00.000000"));
        assert_eq!(
            as_when(&Cell::Text("08-12-2026 10:30 AM".into())),
            t("2026-12-08 10:30:00.000000")
        );
        assert_eq!(
            as_when(&Cell::Text(" 08-12-2026 14:05 ".into())),
            t("2026-12-08 14:05:00.000000")
        );
        assert_eq!(
            as_when(&Cell::Text("08/12/2026".into())),
            t("2026-12-08 00:00:00.000000")
        );
        assert_eq!(
            as_when(&Cell::Text("08-Dec-2026".into())),
            t("2026-12-08 00:00:00.000000")
        );
        assert_eq!(as_when(&Cell::Text("soon".into())), t("soon"));
        assert_eq!(as_when(&Cell::Empty), t(""));
        assert_eq!(as_when(&Cell::Float(45999.0)), json!(45999.0));
    }

    #[test]
    fn written_rows_keep_the_teams_cells() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 1).expect("test value");
        let cells = vec![vec![
            Cell::Text("x".into()),
            Cell::Empty,
            Cell::Text("Myntra".into()),
            Cell::Text("123".into()),
            Cell::Text("A-B-L".into()),
            Cell::Float(3.0),
            Cell::Text("Shipped".into()),
            Cell::Date(d),
        ]];
        let row: Row = vec![
            t("2026-12-08 10:30:00.000000"),
            t(""),
            t("Myntra"),
            t("123"),
            t("A-B-L"),
            json!(4),
            t("Delivered"),
            t("2026-12-01"),
            json!(0),
        ];
        let out = row_cells(&row, &cells);
        assert_eq!(
            out[0],
            Cell::DateTime(
                NaiveDate::from_ymd_opt(2026, 12, 8)
                    .expect("test value")
                    .and_hms_opt(10, 30, 0)
                    .expect("test value")
            )
        );
        assert_eq!(out[1], Cell::Empty);
        assert_eq!(out[5], Cell::Int(4));
        assert_eq!(out[6], Cell::Text("Delivered".into()));
        assert_eq!(out[7], Cell::Date(d));
        // a new row (no place mark): every cell from the rules
        let new: Row = row[..7].iter().cloned().chain([t("")]).collect();
        let out = row_cells(&new, &cells);
        assert_eq!(out[7], Cell::Empty);
        assert_eq!(out[3], Cell::Text("123".into()));
    }

    #[test]
    fn a_sheet_reads_back_as_written() {
        let dir = std::env::temp_dir().join(format!("ultron-ready-stock-{}", std::process::id()));
        let path = dir.join(ORDERS);
        let when = NaiveDate::from_ymd_opt(2026, 12, 8)
            .expect("test value")
            .and_hms_opt(10, 30, 0)
            .expect("test value");
        let sheet = Sheet {
            name: "DEC-26".into(),
            headers: HEAD.iter().map(|h| (*h).to_string()).collect(),
            rows: vec![
                vec![
                    Cell::DateTime(when),
                    Cell::Empty,
                    Cell::Text("Myntra".into()),
                    Cell::Text("123".into()),
                    Cell::Text("A-B-L".into()),
                    Cell::Int(3),
                    Cell::Text("Shipped".into()),
                    Cell::Empty,
                ],
                vec![Cell::Empty; 8],
            ],
        };
        write_sheets(&path, &[sheet], &sheet_options()).expect("test value");
        let read = read_orders(Some(&path)).expect("test value");
        assert_eq!(read.names, vec!["DEC-26".to_string()]);
        assert_eq!(
            sheets_json(&read.sheets),
            json!([[
                "DEC-26",
                [[
                    "2026-12-08 10:30:00.000000",
                    "",
                    "Myntra",
                    "123",
                    "A-B-L",
                    3.0,
                    "Shipped",
                    ""
                ]]
            ]])
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_sheet_without_the_columns_stops_the_run() {
        let dir = std::env::temp_dir().join(format!("ultron-ready-stock-cols-{}", std::process::id()));
        let path = dir.join(ORDERS);
        let sheet = Sheet {
            name: "NOV-26".into(),
            headers: vec!["DATE".into(), "SKU".into()],
            rows: vec![],
        };
        write_sheets(&path, &[sheet], &sheet_options()).expect("test value");
        let err = read_orders(Some(&path)).err().expect("test value").to_string();
        assert!(
            err.contains("has no column PORTAL, ORDER ID, QTY, STATUS, REMARK"),
            "{err}"
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
