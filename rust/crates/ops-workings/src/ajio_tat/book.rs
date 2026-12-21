//! The AJIO TAT master workbook (Python `tat_engine.write_excel`, `summary_rows`, `normalize_master` and the
//! pipeline's `read_master_xlsx`): Summary, TAT Report and Late Orders for people, the hidden `_data` (DATA_COLS, read
//! back by the next run) and `_meta` (the tracking time).

use std::path::Path;

use anyhow::Result;
use chrono::{Datelike, Timelike};
use rust_xlsxwriter::{
    Color, ConditionalFormatCell, ConditionalFormatCellRule, ExcelDateTime, Format, FormatAlign, FormatPattern,
    Workbook, Worksheet,
};
use serde_json::{Value, json};

use super::reports::Summary;
use super::rules::{DATA_COLS, Dt, Row, clean_id, parse_when};

pub const REPORT_COLS: [&str; 21] = [
    "Invoice No",
    "Order ID",
    "Cust Order No",
    "AWB",
    "Courier",
    "Order Time",
    "Dispatch Deadline",
    "Processed Time",
    "RTS Time",
    "Pickup Attempt Time",
    "Pickup Time",
    "Process Status",
    "Pickup Status",
    "TAT Result",
    "OMS Item Status",
    "Courier Status",
    "Label Printed",
    "ERP Label Time",
    "ERP Label By",
    "Pickup Ticket",
    "Last Updated",
];
pub const TIME_COLS: [&str; 8] = [
    "Order Time",
    "Dispatch Deadline",
    "Processed Time",
    "RTS Time",
    "Pickup Attempt Time",
    "Pickup Time",
    "ERP Label Time",
    "Last Updated",
];
const CLOCK_COLS: [&str; 7] = [
    "Order Time",
    "Dispatch Deadline",
    "Processed Time",
    "RTS Time",
    "Pickup Attempt Time",
    "Pickup Time",
    "ERP Label Time",
];
const FILL_COLS: [&str; 4] = ["Process Status", "Pickup Status", "TAT Result", "Label Printed"];
pub const FILLS: [(&str, u32); 15] = [
    ("On Time", 0xC6EFCE),
    ("CORRECT", 0xC6EFCE),
    ("Late", 0xFFC7CE),
    ("Pending Pickup", 0xFFC7CE),
    ("Not Processed", 0xFFC7CE),
    ("NOT CORRECT", 0xFFC7CE),
    ("Picked (Time N/A)", 0xFFEB9C),
    ("CHECK", 0xFFEB9C),
    ("Pending", 0xFFEB9C),
    ("PENDING", 0xFFEB9C),
    ("Next Day Pickup", 0xFFEB9C),
    ("Cancelled", 0xE7E6E6),
    ("CANCELLED", 0xE7E6E6),
    ("YES", 0xC6EFCE),
    ("NO", 0xFFC7CE),
];
const TAT_RESULTS: [&str; 5] = ["CORRECT", "NOT CORRECT", "CHECK", "PENDING", "CANCELLED"];
const PROCESS_RESULTS: [&str; 3] = ["On Time", "Late", "Not Processed"];
const PICKUP_RESULTS: [&str; 6] = [
    "On Time",
    "Late",
    "Pending Pickup",
    "Next Day Pickup",
    "Picked (Time N/A)",
    "Cancelled",
];

/// One cell of a grid: Python's value kinds.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    None,
    Text(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Time(Dt),
}

impl V {
    fn text(s: impl Into<String>) -> Self {
        V::Text(s.into())
    }

    /// The value as JSON (a time "YYYY-MM-DD HH:MM:SS.ffffff").
    pub fn to_json(&self) -> Value {
        match self {
            V::None => Value::Null,
            V::Text(s) => json!(s),
            V::Int(i) => json!(i),
            V::Float(f) => json!(f),
            V::Bool(b) => json!(b),
            V::Time(t) => json!(super::rules::fmt_time(*t)),
        }
    }
}

fn opt_text(v: &Option<String>) -> V {
    v.as_ref().map_or(V::None, |s| V::Text(s.clone()))
}

fn opt_time(v: &Option<Dt>) -> V {
    v.map_or(V::None, V::Time)
}

/// A row's value of a report or data column.
pub fn value(r: &Row, col: &str) -> V {
    match col {
        "Invoice No" => opt_text(&r.invoice_no),
        "Order ID" => opt_text(&r.order_id),
        "Cust Order No" => opt_text(&r.cust_order_no),
        "AWB" => opt_text(&r.awb),
        "Courier" => opt_text(&r.courier),
        "Order Time" => opt_time(&r.order_time),
        "Dispatch Deadline" => opt_time(&r.dispatch_deadline),
        "Processed Time" => opt_time(&r.processed_time),
        "RTS Time" => opt_time(&r.rts_time),
        "RTS Exact" => r.rts_exact.map_or(V::None, V::Bool),
        "Pickup Attempt Time" => opt_time(&r.pickup_attempt_time),
        "Pickup Time" => opt_time(&r.pickup_time),
        "Process Status" => opt_text(&r.process_status),
        "Pickup Status" => opt_text(&r.pickup_status),
        "TAT Result" => opt_text(&r.tat_result),
        "OMS Item Status" => opt_text(&r.oms_item_status),
        "Courier Status" => opt_text(&r.courier_status),
        "Label Printed" => opt_text(&r.label_printed),
        "ERP Label Time" => opt_time(&r.erp_label_time),
        "ERP Label By" => opt_text(&r.erp_label_by),
        "Pickup Ticket" => opt_text(&r.pickup_ticket),
        "Last Updated" => opt_time(&r.last_updated),
        _ => V::None,
    }
}

// ------------------------------------------------------------------ reading the master back

/// `_id`: an id cell; "nan", "None", "" or "NaT" is empty, a sheet number's ".0" goes.
fn id(v: Option<&String>) -> Option<String> {
    let t = v?;
    if ["nan", "None", "", "NaT"].contains(&t.as_str()) {
        None
    } else {
        Some(clean_id(t))
    }
}

/// `normalize_master` of a master read as text (`read_excel_text` of its `_data` sheet): DATA_COLS typed, rows
/// without an invoice left out. `head` / `body`: the sheet's header and text rows.
pub fn normalize(head: &[String], body: &[Vec<Option<String>>]) -> Vec<Row> {
    let at = |name: &str| head.iter().position(|h| h == name);
    let idx: Vec<Option<usize>> = DATA_COLS.iter().map(|c| at(c)).collect();
    let mut out = Vec::new();
    for r in body {
        let get = |c: &str| -> Option<&String> {
            let i = DATA_COLS.iter().position(|x| *x == c)?;
            idx[i].and_then(|j| r.get(j)).and_then(Option::as_ref)
        };
        let time = |c: &str| parse_when(get(c).map(String::as_str));
        let text = |c: &str| get(c).cloned();
        let exact = get("RTS Exact").and_then(|t| {
            let t = t.trim();
            (!t.is_empty()).then(|| ["TRUE", "1", "YES"].contains(&t.to_uppercase().as_str()))
        });
        let row = Row {
            invoice_no: id(get("Invoice No")),
            order_id: id(get("Order ID")),
            cust_order_no: id(get("Cust Order No")),
            awb: id(get("AWB")),
            courier: text("Courier"),
            order_time: time("Order Time"),
            dispatch_deadline: time("Dispatch Deadline"),
            processed_time: time("Processed Time"),
            rts_time: time("RTS Time"),
            rts_exact: exact,
            pickup_attempt_time: time("Pickup Attempt Time"),
            pickup_time: time("Pickup Time"),
            oms_item_status: text("OMS Item Status"),
            courier_status: text("Courier Status"),
            erp_label_time: time("ERP Label Time"),
            erp_label_by: text("ERP Label By"),
            pickup_ticket: id(get("Pickup Ticket")),
            last_updated: time("Last Updated"),
            ..Row::default()
        };
        if row.invoice_no.is_some() {
            out.push(row);
        }
    }
    out
}

// ------------------------------------------------------------------ the Summary tab

/// The Summary tab's title and rule line of the AJIO master (another portal's master gives its own: Flipkart TAT).
pub const AJIO_TITLE: &str = "AJIO Dispatch TAT Summary";
pub const AJIO_RULE: &str = "Rule (10:10): order before 10 AM -> dispatch same day; 10 AM or later -> next day. By the \
                             courier pickup time (XB / BlueDart 12:00 PM, Shadowfax / Delhivery 12:30 PM) from 29 Jul \
                             2026, 11:59 PM before.";

/// `summary_rows`: the Summary tab as a plain grid (shared by the workbook and the Google Sheet).
pub fn summary_rows(s: &Summary, as_of: Option<Dt>, note: &str) -> Vec<Vec<V>> {
    summary_rows_titled(s, as_of, note, AJIO_TITLE, AJIO_RULE)
}

/// `summary_rows` with another portal's title and rule (Python's `title` / `rule`, Flipkart TAT).
pub fn summary_rows_titled(s: &Summary, as_of: Option<Dt>, note: &str, title: &str, rule: &str) -> Vec<Vec<V>> {
    let mut rows: Vec<Vec<V>> = vec![
        vec![V::text(title)],
        vec![V::text(rule)],
        vec![V::text(match as_of {
            Some(t) => format!("Tracking as of {}  |  {note}", t.format("%d-%b-%Y %I:%M %p")),
            None => format!("Tracking time not known  |  {note}"),
        })],
        vec![],
        ["TAT Result", "Orders", "Process", "Orders", "Pickup", "Orders"]
            .iter()
            .map(|t| V::text(*t))
            .collect(),
    ];
    let get = |m: &std::collections::BTreeMap<String, usize>, k: &str| m.get(k).copied().unwrap_or(0) as i64;
    for i in 0..TAT_RESULTS.len().max(PICKUP_RESULTS.len()) {
        let mut row = Vec::new();
        for (list, counts) in [
            (&TAT_RESULTS[..], &s.tat),
            (&PROCESS_RESULTS[..], &s.process),
            (&PICKUP_RESULTS[..], &s.pickup),
        ] {
            match list.get(i) {
                Some(k) => {
                    row.push(V::text(*k));
                    row.push(V::Int(get(counts, k)));
                }
                None => {
                    row.push(V::text(""));
                    row.push(V::text(""));
                }
            }
        }
        rows.push(row);
    }
    rows.push(vec![]);
    rows.push(vec![V::text("Total"), V::Int(s.total as i64)]);
    rows.push(vec![
        V::text("TAT %"),
        V::Float(s.tat_pct),
        V::text("Pickup On Time %"),
        V::Float(s.pickup_pct),
    ]);
    rows.push(vec![]);
    rows.push(
        [
            "Courier",
            "Orders",
            "Pickup On Time",
            "Pickup Late",
            "Pending Pickup",
            "Picked (Time N/A)",
            "On Time %",
        ]
        .iter()
        .map(|t| V::text(*t))
        .collect(),
    );
    for c in &s.couriers {
        rows.push(vec![
            V::text(c.courier.clone()),
            V::Int(c.orders as i64),
            V::Int(c.on_time as i64),
            V::Int(c.late as i64),
            V::Int(c.pending as i64),
            V::Int(c.picked_na as i64),
            V::Float(c.on_time_pct),
        ]);
    }
    rows.push(vec![]);
    rows.push(vec![V::text(
        "Picked (Time N/A) / CHECK = courier shows shipment moved or delivered but has no pickup scan (Shadowfax, \
         Delhivery). RTS shown as date only = time not available in OMS.",
    )]);
    rows.push(vec![V::text(
        "Next Day Pickup = processed today after 12:00 PM, courier collects it tomorrow; not counted as Pending Pickup.",
    )]);
    rows
}

// ------------------------------------------------------------------ writing

fn excel_time(t: &Dt) -> Result<ExcelDateTime> {
    Ok(
        ExcelDateTime::from_ymd(t.year() as u16, t.month() as u8, t.day() as u8)?.and_hms(
            t.hour() as u16,
            t.minute() as u8,
            f64::from(t.second()) + f64::from(t.nanosecond()) / 1e9,
        )?,
    )
}

/// xlsxwriter's `_write`: an empty value is a blank (styled only when a format is given).
fn put(ws: &mut Worksheet, r: u32, c: u16, v: &V, f: Option<&Format>) -> Result<()> {
    match (v, f) {
        (V::None, Some(f)) => {
            ws.write_blank(r, c, f)?;
        }
        (V::Text(s), Some(f)) if s.is_empty() => {
            ws.write_blank(r, c, f)?;
        }
        (V::None, None) => {}
        (V::Text(s), None) if s.is_empty() => {}
        (V::Float(x), Some(f)) if x.is_nan() => {
            ws.write_blank(r, c, f)?;
        }
        (V::Float(x), None) if x.is_nan() => {}
        (V::Bool(b), Some(f)) => {
            ws.write_boolean_with_format(r, c, *b, f)?;
        }
        (V::Bool(b), None) => {
            ws.write_boolean(r, c, *b)?;
        }
        (V::Time(t), Some(f)) => {
            ws.write_datetime_with_format(r, c, excel_time(t)?, f)?;
        }
        (V::Time(t), None) => {
            ws.write_datetime(r, c, excel_time(t)?)?;
        }
        (V::Int(i), Some(f)) => {
            ws.write_number_with_format(r, c, *i as f64, f)?;
        }
        (V::Int(i), None) => {
            ws.write_number(r, c, *i as f64)?;
        }
        (V::Float(x), Some(f)) => {
            ws.write_number_with_format(r, c, *x, f)?;
        }
        (V::Float(x), None) => {
            ws.write_number(r, c, *x)?;
        }
        (V::Text(s), Some(f)) => {
            ws.write_string_with_format(r, c, s, f)?;
        }
        (V::Text(s), None) => {
            ws.write_string(r, c, s)?;
        }
    }
    Ok(())
}

fn width(col: &str) -> f64 {
    match col {
        "Invoice No" => 11.0,
        "Order ID" => 13.0,
        "AWB" => 18.0,
        "Courier" => 12.0,
        "Process Status" => 14.0,
        "Pickup Status" => 13.0,
        "TAT Result" => 14.0,
        _ => 20.0,
    }
}

fn arial() -> Format {
    Format::new().set_font_name("Arial").set_font_size(10)
}

/// `write_excel`: the master workbook. `note`: the source note of the Summary tab.
pub fn write(rows: &[Row], path: &Path, note: &str, as_of: Option<Dt>, summary: &Summary) -> Result<()> {
    write_titled(rows, path, note, as_of, summary, AJIO_TITLE, AJIO_RULE)
}

/// `write_excel` with another portal's Summary title and rule (Python's `title` / `rule`, Flipkart TAT).
pub fn write_titled(
    rows: &[Row],
    path: &Path,
    note: &str,
    as_of: Option<Dt>,
    summary: &Summary,
    title: &str,
    rule: &str,
) -> Result<()> {
    let mut wb = Workbook::new();
    let head = arial()
        .set_bold()
        .set_font_color(Color::RGB(0xFFFFFF))
        .set_background_color(Color::RGB(0x1F4E78))
        .set_pattern(FormatPattern::Solid)
        .set_text_wrap()
        .set_align(FormatAlign::VerticalCenter)
        .set_align(FormatAlign::Center);
    let plain = arial();
    let clock = arial().set_num_format("DD-MMM-YY hh:mm AM/PM");
    let day = arial().set_num_format("DD-MMM-YY");
    let pct = arial().set_num_format("0.0%");
    let raw_when = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss");
    let big = Format::new().set_font_name("Arial").set_font_size(14).set_bold();

    wb.add_worksheet().set_name("Summary")?;
    let late: Vec<&Row> = rows
        .iter()
        .filter(|r| r.tat_result.as_deref() == Some("NOT CORRECT"))
        .collect();
    let all: Vec<&Row> = rows.iter().collect();
    for (name, part) in [("TAT Report", &all), ("Late Orders", &late)] {
        let ws = wb.add_worksheet();
        ws.set_name(name)?;
        for (j, c) in REPORT_COLS.iter().enumerate() {
            let j = j as u16;
            ws.write_string_with_format(0, j, *c, &head)?;
            ws.set_column_width(j, width(c))?;
        }
        for (i, r) in part.iter().enumerate() {
            let i = i as u32 + 1;
            let exact = r.rts_exact.unwrap_or(true);
            for (j, c) in REPORT_COLS.iter().enumerate() {
                let f = if *c == "Last Updated" || (*c == "RTS Time" && !exact) {
                    &day
                } else if CLOCK_COLS.contains(c) {
                    &clock
                } else {
                    &plain
                };
                put(ws, i, j as u16, &value(r, c), Some(f))?;
            }
        }
        ws.set_row_height(0, 30)?;
        ws.set_freeze_panes(1, 1)?;
        ws.autofilter(0, 0, part.len().max(1) as u32, REPORT_COLS.len() as u16 - 1)?;
        let last = (part.len() + 1).max(2) as u32;
        for c in FILL_COLS {
            let j = REPORT_COLS.iter().position(|x| *x == c).unwrap_or(0) as u16;
            for (text, rgb) in FILLS {
                let fill = Format::new()
                    .set_background_color(Color::RGB(rgb))
                    .set_pattern(FormatPattern::Solid);
                let cf = ConditionalFormatCell::new()
                    .set_rule(ConditionalFormatCellRule::EqualTo(text))
                    .set_format(fill);
                ws.add_conditional_format(1, j, last - 1, j, &cf)?;
            }
        }
    }

    let ws = wb.add_worksheet();
    ws.set_name("_data")?;
    for (j, c) in DATA_COLS.iter().enumerate() {
        ws.write_string(0, j as u16, *c)?;
    }
    for (i, r) in rows.iter().enumerate() {
        for (j, c) in DATA_COLS.iter().enumerate() {
            let v = value(r, c);
            let f = matches!(v, V::Time(_)).then_some(&raw_when);
            put(ws, i as u32 + 1, j as u16, &v, f)?;
        }
    }
    ws.set_hidden(true);
    let ws = wb.add_worksheet();
    ws.set_name("_meta")?;
    ws.write_string(0, 0, "as_of")?;
    if let Some(t) = as_of {
        put(ws, 1, 0, &V::Time(t), Some(&raw_when))?;
    }
    ws.set_hidden(true);

    let ws = wb.worksheet_from_name("Summary")?;
    for (r, row) in summary_rows_titled(summary, as_of, note, title, rule)
        .iter()
        .enumerate()
    {
        for (j, v) in row.iter().enumerate() {
            if matches!(v, V::None) || matches!(v, V::Text(s) if s.is_empty()) {
                continue;
            }
            let f = if (r, j) == (0, 0) {
                &big
            } else if matches!(v, V::Float(x) if (0.0..=1.0).contains(x)) && j > 0 {
                &pct
            } else {
                &plain
            };
            put(ws, r as u32, j as u16, v, Some(f))?;
        }
    }
    for (j, w) in [18.0, 10.0, 16.0, 10.0, 16.0, 10.0, 12.0].iter().enumerate() {
        ws.set_column_width(j as u16, *w)?;
    }
    ws.set_active(true);
    wb.save(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_types_ids_and_flags() {
        let head: Vec<String> = ["Invoice No", "Order ID", "RTS Exact", "Order Time", "Pickup Ticket"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let body = vec![
            vec![
                Some("INV-1".into()),
                Some("300001.0".into()),
                Some("True".into()),
                Some("2026-12-05 09:30:00".into()),
                None,
            ],
            vec![None, Some("300002".into()), None, None, None],
            vec![
                Some("INV-3".into()),
                Some("nan".into()),
                Some("False".into()),
                None,
                Some("TK-1".into()),
            ],
        ];
        let rows = normalize(&head, &body);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].order_id.as_deref(), Some("300001"));
        assert_eq!(rows[0].rts_exact, Some(true));
        assert!(rows[0].order_time.is_some());
        assert_eq!(rows[1].order_id, None);
        assert_eq!(rows[1].rts_exact, Some(false));
        assert_eq!(rows[1].pickup_ticket.as_deref(), Some("TK-1"));
    }
}
