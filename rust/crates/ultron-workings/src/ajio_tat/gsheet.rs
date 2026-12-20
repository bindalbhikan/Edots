//! The Google Sheet master (Python `ajio_tat/sheets.py`, gspread on the Sheets API v4): every report tab rewritten
//! each run (Summary, TAT Report, Late Orders, the hidden `_data` and `_meta`), one Run Log line appended, and the
//! tabs' look (header colours, frozen panes, the filter, time formats, status colours, Summary first).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use ultron_core::wire::{Session, Wire};

use super::book::{REPORT_COLS, TIME_COLS, V, summary_rows, value};
use super::reports::Summary;
use super::rules::{DATA_COLS, Dt, Row};

pub const SCOPE: &str = "https://www.googleapis.com/auth/spreadsheets";
const API: &str = "https://sheets.googleapis.com/v4/spreadsheets";
pub const TABS: [&str; 6] = ["Summary", "TAT Report", "Late Orders", "Run Log", "_data", "_meta"];
pub const RUN_LOG_HEADER: [&str; 13] = [
    "Run At",
    "Mode",
    "Orders Fetched",
    "AWBs Tracked",
    "Master Orders",
    "New",
    "Updated",
    "CORRECT",
    "NOT CORRECT",
    "PENDING",
    "CHECK",
    "TAT %",
    "Errors",
];

/// sheets.py's colours (its own rounded values).
fn fill_color(text: &str) -> Option<Value> {
    let green = json!({"red": 0.776, "green": 0.937, "blue": 0.808});
    let red = json!({"red": 1.0, "green": 0.780, "blue": 0.808});
    let amber = json!({"red": 1.0, "green": 0.922, "blue": 0.612});
    let grey = json!({"red": 0.906, "green": 0.902, "blue": 0.902});
    Some(match text {
        "On Time" | "CORRECT" => green,
        "Late" | "Pending Pickup" | "Not Processed" | "NOT CORRECT" => red,
        "Picked (Time N/A)" | "CHECK" | "PENDING" | "Next Day Pickup" => amber,
        "Cancelled" | "CANCELLED" => grey,
        _ => return None,
    })
}

/// sheets.py FILLS, in its order.
const SHEET_FILLS: [&str; 12] = [
    "On Time",
    "CORRECT",
    "Late",
    "Pending Pickup",
    "Not Processed",
    "NOT CORRECT",
    "Picked (Time N/A)",
    "CHECK",
    "PENDING",
    "Next Day Pickup",
    "Cancelled",
    "CANCELLED",
];

fn head() -> Value {
    json!({"red": 0.122, "green": 0.306, "blue": 0.471})
}

/// sheets.py `_cell`: a time as "YYYY-MM-DD HH:MM:SS", a flag TRUE / FALSE, an empty value "".
pub fn cell(v: &V) -> Value {
    match v {
        V::None => json!(""),
        V::Text(s) => json!(s),
        V::Int(i) => json!(i),
        V::Float(f) if f.is_nan() => json!(""),
        V::Float(f) => json!(f),
        V::Bool(b) => json!(if *b { "TRUE" } else { "FALSE" }),
        V::Time(t) => json!(t.format("%Y-%m-%d %H:%M:%S").to_string()),
    }
}

/// A grid of rows (`_grid`): the header, then each row's cells.
fn grid(rows: &[&Row], cols: &[&str]) -> Vec<Vec<Value>> {
    let mut out = vec![cols.iter().map(|c| json!(c)).collect::<Vec<_>>()];
    out.extend(rows.iter().map(|r| cols.iter().map(|c| cell(&value(r, c))).collect()));
    out
}

/// gspread's `absolute_range_name`: the tab's name quoted, then the range.
fn range(title: &str, a1: Option<&str>) -> String {
    let t = format!("'{}'", title.replace('\'', "''"));
    match a1 {
        Some(r) => format!("{t}!{r}"),
        None => t,
    }
}

/// A range in a URL path: every byte but letters and digits percent-encoded.
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The Summary tab's parts, found in its grid (`summary_layout`).
fn layout(g: &[Vec<V>]) -> Result<(usize, usize, usize)> {
    let first = |name: &str| {
        g.iter()
            .position(|r| matches!(r.first(), Some(V::Text(t)) if t == name))
            .with_context(|| format!("Summary grid has no {name} row"))
    };
    Ok((first("TAT Result")?, first("TAT %")?, first("Courier")?))
}

/// One spreadsheet, its tabs by name with their ids.
pub struct MasterSheet {
    s: Session,
    id: String,
    pub url: String,
    tabs: Vec<(String, i64)>,
}

impl MasterSheet {
    /// `MasterSheet(sheet_id)` read side: the spreadsheet and its tabs (nothing written).
    pub fn open(wire: &Arc<dyn Wire>, token: &str, sheet_id: &str) -> Result<Self> {
        let s = Session::new(wire.clone(), Duration::from_secs(120));
        s.set_header("authorization", &format!("Bearer {token}"));
        let mut me = Self {
            s,
            id: sheet_id.to_string(),
            url: format!("https://docs.google.com/spreadsheets/d/{sheet_id}"),
            tabs: Vec::new(),
        };
        me.tabs = me
            .metadata()?
            .get("sheets")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|x| {
                        (
                            x["properties"]["title"].as_str().unwrap_or("").to_string(),
                            x["properties"]["sheetId"].as_i64().unwrap_or(0),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(me)
    }

    fn check(r: &ultron_core::wire::Resp, what: &str) -> Result<Value> {
        if !r.ok() {
            bail!(
                "Google Sheet {what}: HTTP {} {}",
                r.status,
                r.text().chars().take(200).collect::<String>()
            );
        }
        Ok(r.json().unwrap_or(Value::Null))
    }

    fn metadata(&self) -> Result<Value> {
        let r = self
            .s
            .get(&format!("{API}/{}", self.id))
            .query(&[("includeGridData", "false")])
            .send()?;
        Self::check(&r, "read")
    }

    fn batch(&self, requests: Vec<Value>) -> Result<Value> {
        let r = self
            .s
            .post(&format!("{API}/{}:batchUpdate", self.id))
            .json(json!({"requests": requests}))
            .send()?;
        Self::check(&r, "update")
    }

    fn sheet_id(&self, name: &str) -> Result<i64> {
        self.tabs
            .iter()
            .find(|(t, _)| t == name)
            .map(|(_, i)| *i)
            .with_context(|| format!("Google Sheet has no tab {name}"))
    }

    /// The tabs `__init__` makes when missing (100 rows, 20 columns) and the Run Log's header.
    pub fn ensure_tabs(&mut self) -> Result<()> {
        for name in TABS {
            if self.tabs.iter().any(|(t, _)| t == name) {
                continue;
            }
            let ans = self.batch(vec![json!({"addSheet": {"properties": {
                "title": name, "sheetType": "GRID", "gridProperties": {"rowCount": 100, "columnCount": 20}}}})])?;
            let id = ans["replies"][0]["addSheet"]["properties"]["sheetId"]
                .as_i64()
                .context("new tab without an id")?;
            self.tabs.push((name.to_string(), id));
        }
        let r = self
            .s
            .get(&format!(
                "{API}/{}/values/{}",
                self.id,
                enc(&range("Run Log", Some("A1:1")))
            ))
            .send()?;
        let first = Self::check(&r, "read")?;
        let empty = first["values"]
            .as_array()
            .is_none_or(|v| v.first().and_then(Value::as_array).is_none_or(Vec::is_empty));
        if empty {
            self.update("Run Log", &[RUN_LOG_HEADER.iter().map(|h| json!(h)).collect()], true)?;
        }
        Ok(())
    }

    fn update(&self, name: &str, g: &[Vec<Value>], raw: bool) -> Result<()> {
        let r = self
            .s
            .request(
                "PUT",
                &format!("{API}/{}/values/{}", self.id, enc(&range(name, Some("A1")))),
            )
            .query(&[("valueInputOption", if raw { "RAW" } else { "USER_ENTERED" })])
            .json(json!({"values": g, "majorDimension": "ROWS"}))
            .send()?;
        Self::check(&r, "write").map(|_| ())
    }

    /// `_replace`: the tab cleared, sized to the grid and written.
    fn replace(&self, name: &str, g: &[Vec<Value>], raw: bool) -> Result<()> {
        let rows = g.len().max(2);
        let cols = g.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let r = self
            .s
            .post(&format!("{API}/{}/values/{}:clear", self.id, enc(&range(name, None))))
            .json(json!({}))
            .send()?;
        Self::check(&r, "clear")?;
        self.batch(vec![json!({"updateSheetProperties": {"properties": {
            "sheetId": self.sheet_id(name)?, "gridProperties": {"rowCount": rows, "columnCount": cols}},
            "fields": "gridProperties/rowCount,gridProperties/columnCount"}})])?;
        if !g.is_empty() {
            self.update(name, g, raw)?;
        }
        Ok(())
    }

    /// `write_all`: the state first (`_data`, `_meta`), then the tabs people read, then their look.
    pub fn write_all(&self, rows: &[Row], as_of: Dt, note: &str, summary: &Summary) -> Result<()> {
        let all: Vec<&Row> = rows.iter().collect();
        let late: Vec<&Row> = rows
            .iter()
            .filter(|r| r.tat_result.as_deref() == Some("NOT CORRECT"))
            .collect();
        self.replace("_data", &grid(&all, &DATA_COLS), true)?;
        self.replace("_meta", &[vec![json!("as_of")], vec![cell(&V::Time(as_of))]], true)?;
        self.replace("TAT Report", &grid(&all, &REPORT_COLS), false)?;
        self.replace("Late Orders", &grid(&late, &REPORT_COLS), false)?;
        let g = summary_rows(summary, Some(as_of), note);
        let shown: Vec<Vec<Value>> = g.iter().map(|r| r.iter().map(cell).collect()).collect();
        self.replace("Summary", &shown, false)?;
        self.format(all.len() + 1, late.len() + 1, summary.couriers.len(), layout(&g)?)
    }

    /// `append_run_log`.
    pub fn append_run_log(&self, row: &[V]) -> Result<()> {
        let r = self
            .s
            .post(&format!(
                "{API}/{}/values/{}:append",
                self.id,
                enc(&range("Run Log", None))
            ))
            .query(&[("valueInputOption", "USER_ENTERED")])
            .json(json!({"values": [row.iter().map(cell).collect::<Vec<_>>()]}))
            .send()?;
        Self::check(&r, "append").map(|_| ())
    }

    fn format(&self, report_rows: usize, late_rows: usize, couriers: usize, at: (usize, usize, usize)) -> Result<()> {
        let meta = self.metadata()?;
        let rules_of = |sid: i64| -> usize {
            meta["sheets"]
                .as_array()
                .and_then(|a| a.iter().find(|x| x["properties"]["sheetId"].as_i64() == Some(sid)))
                .and_then(|x| x.get("conditionalFormats").and_then(Value::as_array))
                .map_or(0, Vec::len)
        };
        let white = json!({"red": 1, "green": 1, "blue": 1});
        let mut req = Vec::new();
        for name in ["_data", "_meta"] {
            req.push(
                json!({"updateSheetProperties": {"properties": {"sheetId": self.sheet_id(name)?, "hidden": true},
                                                      "fields": "hidden"}}),
            );
        }
        let ncol = REPORT_COLS.len();
        for (name, nrows) in [("TAT Report", report_rows), ("Late Orders", late_rows)] {
            let sid = self.sheet_id(name)?;
            for i in (0..rules_of(sid)).rev() {
                req.push(json!({"deleteConditionalFormatRule": {"sheetId": sid, "index": i}}));
            }
            req.push(
                json!({"updateSheetProperties": {"properties": {"sheetId": sid, "gridProperties": {
                "frozenRowCount": 1, "frozenColumnCount": 1}},
                "fields": "gridProperties.frozenRowCount,gridProperties.frozenColumnCount"}}),
            );
            req.push(
                json!({"repeatCell": {"range": {"sheetId": sid, "startRowIndex": 0, "endRowIndex": 1},
                "cell": {"userEnteredFormat": {"backgroundColor": head(), "wrapStrategy": "WRAP",
                    "horizontalAlignment": "CENTER", "verticalAlignment": "MIDDLE",
                    "textFormat": {"bold": true, "foregroundColor": white}}},
                "fields": "userEnteredFormat"}}),
            );
            req.push(
                json!({"setBasicFilter": {"filter": {"range": {"sheetId": sid, "startRowIndex": 0,
                "endRowIndex": nrows.max(2), "startColumnIndex": 0, "endColumnIndex": ncol}}}}),
            );
            for c in TIME_COLS {
                let j = REPORT_COLS.iter().position(|x| *x == c).unwrap_or(0);
                let pattern = if c == "Last Updated" {
                    "dd-mmm-yy"
                } else {
                    "dd-mmm-yy hh:mm AM/PM"
                };
                req.push(json!({"repeatCell": {
                    "range": {"sheetId": sid, "startRowIndex": 1, "startColumnIndex": j, "endColumnIndex": j + 1},
                    "cell": {"userEnteredFormat": {"numberFormat": {"type": "DATE_TIME", "pattern": pattern}}},
                    "fields": "userEnteredFormat.numberFormat"}}));
            }
            for c in ["Process Status", "Pickup Status", "TAT Result"] {
                let j = REPORT_COLS.iter().position(|x| *x == c).unwrap_or(0);
                for txt in SHEET_FILLS {
                    let Some(color) = fill_color(txt) else { continue };
                    req.push(json!({"addConditionalFormatRule": {"index": 0, "rule": {
                        "ranges": [{"sheetId": sid, "startRowIndex": 1, "startColumnIndex": j, "endColumnIndex": j + 1}],
                        "booleanRule": {"condition": {"type": "TEXT_EQ", "values": [{"userEnteredValue": txt}]},
                                        "format": {"backgroundColor": color}}}}}));
                }
            }
            req.push(json!({"autoResizeDimensions": {"dimensions": {
                "sheetId": sid, "dimension": "COLUMNS", "startIndex": 0, "endIndex": ncol}}}));
        }
        let sid = self.sheet_id("Summary")?;
        let (counts_head, pct_row, courier_head) = at;
        req.push(
            json!({"repeatCell": {"range": {"sheetId": sid, "startRowIndex": 0, "endRowIndex": 1,
                                                  "startColumnIndex": 0, "endColumnIndex": 1},
                        "cell": {"userEnteredFormat": {"textFormat": {"bold": true, "fontSize": 14}}},
                        "fields": "userEnteredFormat.textFormat"}}),
        );
        req.push(
            json!({"repeatCell": {"range": {"sheetId": sid, "startRowIndex": pct_row, "endRowIndex": pct_row + 1,
                                                  "startColumnIndex": 1, "endColumnIndex": 4},
                        "cell": {"userEnteredFormat": {"numberFormat": {"type": "PERCENT", "pattern": "0.0%"}}},
                        "fields": "userEnteredFormat.numberFormat"}}),
        );
        for r0 in [counts_head, courier_head] {
            req.push(
                json!({"repeatCell": {"range": {"sheetId": sid, "startRowIndex": r0, "endRowIndex": r0 + 1,
                                                      "startColumnIndex": 0, "endColumnIndex": 7},
                            "cell": {"userEnteredFormat": {"backgroundColor": head(), "textFormat": {
                                "bold": true, "foregroundColor": white}}},
                            "fields": "userEnteredFormat(backgroundColor,textFormat)"}}),
            );
        }
        if couriers > 0 {
            req.push(
                json!({"repeatCell": {"range": {"sheetId": sid, "startRowIndex": courier_head + 1,
                                                      "endRowIndex": courier_head + 1 + couriers,
                                                      "startColumnIndex": 6, "endColumnIndex": 7},
                            "cell": {"userEnteredFormat": {"numberFormat": {"type": "PERCENT", "pattern": "0.0%"}}},
                            "fields": "userEnteredFormat.numberFormat"}}),
            );
        }
        req.push(json!({"updateSheetProperties": {"properties": {"sheetId": sid, "index": 0}, "fields": "index"}}));
        self.batch(req).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_like_gspread() {
        assert_eq!(range("Run Log", Some("A1")), "'Run Log'!A1");
        assert_eq!(range("it's", None), "'it''s'");
    }

    #[test]
    fn cells_like_sheets_py() {
        let t = chrono::NaiveDateTime::parse_from_str("2026-12-14 18:05:00.5", "%Y-%m-%d %H:%M:%S%.f").expect("t");
        assert_eq!(cell(&V::Time(t)), json!("2026-12-14 18:05:00"));
        assert_eq!(cell(&V::Bool(true)), json!("TRUE"));
        assert_eq!(cell(&V::None), json!(""));
        assert!(fill_color("CHECK").is_some() && fill_color("YES").is_none());
    }
}
