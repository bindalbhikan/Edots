//! `ultron run erp-oms-return` (workings/erp_oms_return/pipeline.py, 8 PM daily): a return the ERP booked in its GRN
//! is accepted in OMSGuru as Good the same evening. Every GRN line of the ERP (report 58, with the first label print
//! of its AWB from report 62) goes on Drive AGENT WORK/ERP TO OMSGURU RETURN.xlsx, sheet 2026, with its OMSGuru state,
//! and a SUMMARY of formulas on it; each AWB not yet accepted is tried (`omsguru::accept`, a few sessions side by
//! side, stopped after 40 failures in a row); the text goes to Telegram. The rules are the shadow's
//! (`ultron_workings::erp_oms_return`); this file reads, tries, writes and sends.
//!
//! A rehearsal runs after the Python run has accepted the returns and put its workbook on Drive, so it logs in to
//! the ERP and reads the GRN itself (`lines.*`), merges into the sheet as the Python run read it (bundle `prev`;
//! `sheet read back` checks its own read of the Drive file against the sheet the Python run wrote), puts the Python
//! run's answers on the lines (bundle `results`: trying again would find them accepted) and compares the AWBs to try,
//! the sheet, the SUMMARY figures and the text. It also reads back the order pages of a few AWBs the Python run tried
//! (search and order page only, GET) and compares the order's number, date, channel, status and return AWB with what
//! the Python run read (`order pages read back`). Nothing is accepted, noted, uploaded or sent.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use chrono::Local;
use serde_json::{Map, Value, json};
use ultron_core::config::num;
use ultron_core::drive::{Drive, XLSX, agent_folder};
use ultron_core::xlsx::{Cell, read_grid};
use ultron_portals::erp::Erp;
use ultron_portals::omsguru::accept::{self, Outcome};
use ultron_portals::omsguru::stock::OmsStock;
use ultron_workings::erp_oms_return::{
    Answer, FAILS_IN_A_ROW, Job, Table, answers_of, erp_lines, jobs_of, message, summary_json, table_of, with_known,
    with_results, write_book,
};
use ultron_workings::shadow_kit::{parse_date, py_float};

use crate::run::{Ctx, python_bundle};

const FILE: &str = "ERP TO OMSGURU RETURN.xlsx";
const SHEET: &str = "2026";
const GRN_TEXT: [&str; 9] = [
    "Voucher No.",
    "Stock Type",
    "Barcode",
    "SKU Code",
    "Order Portal Name",
    "Order Tracking Id",
    "Order Item Id",
    "Trans. Remarks",
    "Qty (Pcs.)",
];
/// What the sheet knows of each AWB and GRN line (`last_sheet`'s columns).
const PREV: [&str; 11] = [
    "FWD AWB",
    "SKU",
    "GRN VOUCHER",
    "OMS CHANNEL",
    "ORDER DATE",
    "ORDER ID",
    "SUB ORDER ID",
    "RT AWB",
    "OMS STATUS",
    "ACTION",
    "NOTE IN OMS",
];
/// pandas' missing-value words: a cell holding one reads as missing (core/tables.py NA_WORDS).
const NA_WORDS: [&str; 19] = [
    "", "#N/A", "#N/A N/A", "#NA", "-1.#IND", "-1.#QNAN", "-NaN", "-nan", "1.#IND", "1.#QNAN", "<NA>", "N/A", "NA",
    "NULL", "NaN", "None", "n/a", "nan", "null",
];

fn iso(s: &str) -> bool {
    let b = s.as_bytes();
    s.len() >= 19
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && s[..19]
            .chars()
            .enumerate()
            .all(|(i, c)| [4, 7, 10, 13, 16].contains(&i) || c.is_ascii_digit())
}

/// A report value in a Polars text column (`pl.Series(..., dtype=pl.Utf8, strict=False)`): a number as its text, a
/// time (an ISO text the ERP client read as one) as "YYYY-MM-DD HH:MM:SS".
fn as_text(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::String(s) if iso(s) => json!(s[..19].replacen('T', " ", 1)),
        Value::String(s) => json!(s),
        Value::Bool(b) => json!(if *b { "true" } else { "false" }),
        Value::Number(n) => match n.as_i64().or_else(|| n.as_u64().map(|u| u as i64)) {
            Some(i) if !n.is_f64() => json!(i.to_string()),
            _ => json!(py_float(n.as_f64().unwrap_or(f64::NAN))),
        },
        other => json!(other.to_string()),
    }
}

/// A report value in a Polars datetime column: the time as the recorder writes it, or missing.
fn as_time(v: &Value) -> Result<Value> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::String(s) if iso(s) => Ok(json!(format!("{}.000000", s[..19].replacen('T', " ", 1)))),
        _ => bail!(
            "expected duration or datetime, got {}",
            if v.is_string() { "str" } else { "a number" }
        ),
    }
}

/// `report_table`: an ERP report's rows as the typed table the rules start from (the `text` fields as text, the
/// `when` fields as times).
fn report_table(rows: &[Map<String, Value>], text: &[&str], when: &[&str]) -> Result<Table> {
    let columns: Vec<String> = text.iter().chain(when).map(|c| (*c).to_string()).collect();
    let rows = rows
        .iter()
        .map(|r| {
            let mut out: Vec<Value> = text
                .iter()
                .map(|c| as_text(r.get(*c).unwrap_or(&Value::Null)))
                .collect();
            for c in when {
                out.push(as_time(r.get(*c).unwrap_or(&Value::Null))?);
            }
            Ok(out)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Table { columns, rows })
}

/// core/tables.py `_cell_text`: a cell as the text pandas' read_excel(dtype=str) gave, or missing.
fn cell_text(c: &Cell) -> Option<String> {
    match c {
        Cell::Empty => None,
        Cell::Text(s) if NA_WORDS.contains(&s.as_str()) => None,
        Cell::Text(s) => Some(s.clone()),
        Cell::Bool(b) => Some(if *b { "True" } else { "False" }.into()),
        Cell::Int(i) => Some(i.to_string()),
        Cell::Float(f) if f.is_finite() && f.fract() == 0.0 => Some(format!("{f:.0}")),
        Cell::Float(f) => Some(py_float(*f)),
        Cell::DateTime(t) => Some(t.format("%Y-%m-%d %H:%M:%S").to_string()),
        Cell::Date(d) => Some(format!("{} 00:00:00", d.format("%Y-%m-%d"))),
    }
}

/// A sheet's rows as text cells (None: missing).
pub(crate) type TextRows = Vec<Vec<Option<String>>>;

/// `read_excel_text`: a sheet as text columns (the first row the header, repeated names numbered ".1", ".2" ...,
/// empty rows inside kept, trailing empty rows and columns left out).
pub(crate) fn read_excel_text(path: &Path, sheet: &str) -> Result<(Vec<String>, TextRows)> {
    let mut cells: Vec<Vec<Option<String>>> = read_grid(path, sheet)?
        .iter()
        .map(|r| r.iter().map(cell_text).collect())
        .collect();
    while cells.last().is_some_and(|r| r.iter().all(Option::is_none)) {
        cells.pop();
    }
    let mut width = cells.iter().map(Vec::len).max().unwrap_or(0);
    while width > 0 && cells.iter().all(|r| r.len() < width || r[width - 1].is_none()) {
        width -= 1;
    }
    if cells.is_empty() {
        return Ok((vec![], vec![]));
    }
    let mut head = vec![];
    let mut seen: HashMap<String, usize> = HashMap::new();
    for i in 0..width {
        let h = cells[0]
            .get(i)
            .cloned()
            .flatten()
            .unwrap_or_else(|| format!("Unnamed: {i}"));
        let n = seen.entry(h.clone()).or_insert(0);
        head.push(if *n == 0 { h.clone() } else { format!("{h}.{n}") });
        *n += 1;
    }
    let body = cells
        .into_iter()
        .skip(1)
        .map(|mut r| {
            r.resize(width, None);
            r
        })
        .collect();
    Ok((head, body))
}

/// The prev table from a sheet's text rows: what it knows per AWB and GRN line, the AWB stripped in capitals, rows
/// without an AWB left out.
fn prev_of(head: &[String], body: &[Vec<Option<String>>]) -> Table {
    let columns: Vec<String> = PREV.iter().map(|c| (*c).to_string()).collect();
    let Some(_) = head.iter().position(|h| h == "FWD AWB") else {
        return Table { columns, rows: vec![] };
    };
    let idx: Vec<Option<usize>> = PREV.iter().map(|c| head.iter().position(|h| h == c)).collect();
    let rows = body
        .iter()
        .filter_map(|r| {
            let mut row: Vec<Value> = idx
                .iter()
                .map(|i| json!(i.and_then(|i| r[i].clone()).unwrap_or_default()))
                .collect();
            let awb = row[0].as_str().unwrap_or("").trim().to_uppercase();
            if awb.is_empty() {
                return None;
            }
            row[0] = json!(awb);
            Some(row)
        })
        .collect();
    Table { columns, rows }
}

/// `last_sheet`: what the sheet on Drive knows already; an empty table on a first run.
fn last_sheet(folder: &ultron_core::drive::DriveFolder<'_>, work: &Path) -> Result<Table> {
    let Some(path) = folder.download(FILE, &work.join("in").join(FILE))? else {
        return Ok(prev_of(&[], &[]));
    };
    let (head, body) = read_excel_text(&path, SHEET)?;
    Ok(prev_of(&head, &body))
}

/// What the sheet the Python run wrote (bundle `out`) reads back as on the next run (its prev table).
fn prev_from_out(out: &Value) -> Table {
    let cols: Vec<String> = out["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| c.as_str().unwrap_or("").to_string())
        .collect();
    let body: Vec<Vec<Option<String>>> = out["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            r.as_array()
                .into_iter()
                .flatten()
                .map(|v| match v {
                    Value::String(s) if NA_WORDS.contains(&s.as_str()) => None,
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect()
        })
        .collect();
    prev_of(&cols, &body)
}

fn table_value(t: &Table) -> Value {
    json!({"columns": t.columns, "rows": t.rows})
}

/// The answers of `results` as the rules read them.
fn answers(results: &[(String, Option<Outcome>)]) -> Vec<(String, Option<Answer>)> {
    answers_of(&json!(
        results
            .iter()
            .map(|(awb, r)| json!([awb, r.as_ref().map(Outcome::to_json)]))
            .collect::<Vec<_>>()
    ))
}

/// One logged-in session in the first warehouse, with the warehouses (id, name) the forms are matched on.
fn session() -> Result<(OmsStock, Vec<(String, String)>)> {
    let s = OmsStock::live().context("OMSGuru")?;
    s.login().context("OMSGuru login")?;
    let warehouses = s.warehouse_list()?;
    let first = warehouses.first().context("OMSGuru lists no warehouse")?.0.clone();
    s.set_warehouse(&first)?;
    Ok((s, warehouses))
}

/// `work_returns`: every AWB tried, side by side on a few OMSGuru sessions; (results in the order they came, stopped
/// after FAILS_IN_A_ROW failures in a row). A try that fails is that AWB's failure, never the end of the run.
fn work_returns(ctx: &Ctx, jobs: &[Job], dry_run: bool) -> (Vec<(String, Option<Outcome>)>, bool) {
    let results: Mutex<Vec<(String, Option<Outcome>)>> = Mutex::new(vec![]);
    let (next, row, stop) = (AtomicUsize::new(0), Mutex::new(0usize), AtomicBool::new(false));
    let workers = usize::try_from(num("ERP_OMS_WORKERS", 4)).unwrap_or(4).max(1);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(jobs.len().max(1)) {
            scope.spawn(|| {
                let mut mine: Option<(OmsStock, Vec<(String, String)>)> = None;
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(job) = jobs.get(i) else { break };
                    if stop.load(Ordering::SeqCst) {
                        continue;
                    }
                    let res = (|| -> Result<Outcome> {
                        if mine.is_none() {
                            mine = Some(session()?);
                        }
                        let (s, warehouses) = mine.as_ref().context("session")?;
                        if !dry_run {
                            ctx.outward();
                        }
                        let note = format!("Return accepted in ERP {}", job.day);
                        Ok(accept::accept(
                            s,
                            &job.awb,
                            &job.skus,
                            &note,
                            warehouses,
                            dry_run,
                            job.kind.as_deref(),
                        )?)
                    })();
                    let res = match res {
                        Ok(r) => Some(r),
                        Err(e) => {
                            let short: String = format!("{e:#}").chars().take(80).collect();
                            eprintln!("WARNING AWB failed: {short}");
                            None
                        }
                    };
                    let failed = res.as_ref().is_none_or(|r| r.outcome == "Failed");
                    let mut done = results.lock().expect("results");
                    done.push((job.awb.clone(), res));
                    let mut row = row.lock().expect("row");
                    *row = if failed { *row + 1 } else { 0 };
                    if *row >= FAILS_IN_A_ROW {
                        stop.store(true, Ordering::SeqCst);
                    }
                    if done.len().is_multiple_of(200) {
                        eprintln!("INFO {} of {} AWBs done", done.len(), jobs.len());
                    }
                }
            });
        }
    });
    (results.into_inner().expect("results"), stop.load(Ordering::SeqCst))
}

/// A rehearsal's read-back of a few AWBs the Python run tried: the search and the order page (GET only), the order's
/// number, date, channel, status and return AWB against what the Python run read. (same, read).
fn pages_read_back(results: &Value, limit: usize) -> Result<(usize, usize)> {
    let tried: Vec<(&str, &Value)> = results
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p[0].as_str()?, &p[1])))
        .filter(|(_, r)| r.is_object() && r["outcome"] != "Not found in OMS")
        .take(limit)
        .collect();
    if tried.is_empty() {
        return Ok((0, 0));
    }
    let (s, _) = session()?;
    let mut same = 0;
    for (awb, theirs) in &tried {
        let mut mine = Outcome::default();
        let ids = s.search(awb, "AWB")?;
        if let Some(first) = ids.first() {
            let (html, statuses, tracker) = accept::read_order(&s, first)?;
            accept::details(&mut mine, &html);
            mine.status = statuses.first().cloned().unwrap_or_default();
            mine.return_awb = tracker;
        }
        let fields = ["order_no", "order_date", "channel", "status", "return_awb"];
        let m = mine.to_json();
        if fields.iter().all(|f| m[*f] == theirs[*f]) {
            same += 1;
        }
    }
    Ok((same, tried.len()))
}

/// workings/erp_oms_return/pipeline.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    if ctx.rehearse && bundle.is_none() {
        println!("rehearsal {}: no Python bundle: only the reads are made", ctx.bot);
    }
    let today = bundle
        .as_ref()
        .and_then(|b| b["today"].as_str().and_then(parse_date))
        .unwrap_or_else(|| Local::now().date_naive());
    let test = ctx.dry_run || ctx.no_upload;
    let work = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;

    let drive = Drive::connect().context("Drive")?;
    let folder = agent_folder(&drive, &[], false)?.context("AGENT WORK not found")?;
    let mut erp = Erp::live()?;
    erp.login().context("ERP login")?;
    let grn = erp.grn()?;
    if grn.is_empty() {
        bail!("the ERP's GRN report has no lines");
    }
    let g = report_table(&grn, &GRN_TEXT, &["Voucher Date"])?;
    let d = report_table(&erp.dispatch()?, &["Order ID"], &["Voucher Date"])?;
    let lines = erp_lines(&g, &d)?;
    let read = last_sheet(&folder, &work)?;
    let lines_json = table_of(&lines);
    ctx.fact("lines.columns", lines_json["columns"].clone());
    ctx.fact_private("lines.rows", lines_json["rows"].clone());

    // what the merge starts from: the sheet as read, or in a rehearsal after an upload the sheet as Python read it
    let prev = match &bundle {
        Some(b) if b["test"] != true && b.get("prev").is_some() => {
            if let Some(out) = b.get("out") {
                let same = table_value(&read) == table_value(&prev_from_out(out));
                println!(
                    "rehearsal {} sheet read back: {}",
                    ctx.bot,
                    if same { "same" } else { "differs" }
                );
                ctx.fact("read_back", json!({"same": same}));
            }
            Table::of(&b["prev"])?
        }
        _ => {
            ctx.fact("prev.columns", json!(read.columns));
            ctx.fact_private("prev.rows", json!(read.rows));
            read
        }
    };
    let out = with_known(lines, &prev)?;
    let mut jobs = jobs_of(&out)?;
    if ctx.limit > 0 {
        jobs.truncate(ctx.limit);
    }
    ctx.fact("limit", json!(ctx.limit));
    ctx.fact_private("jobs", Value::Array(jobs.iter().map(Job::to_json).collect()));
    println!("GRN lines {}, AWBs to try {}", out.len(), jobs.len());

    let (answers, stopped) = match &bundle {
        Some(b) => {
            let reads = usize::try_from(num("ERP_OMS_REHEARSAL_READS", 20)).unwrap_or(20);
            match pages_read_back(&b["results"], reads) {
                Ok((same, n)) => println!(
                    "rehearsal {} order pages read back: {} ({same} of {n} same)",
                    ctx.bot,
                    if same == n { "same" } else { "differs" }
                ),
                Err(e) => eprintln!("WARNING order pages not read back: {e:#}"),
            }
            (answers_of(&b["results"]), b["stopped"].as_bool().unwrap_or(false))
        }
        None if ctx.rehearse => return Ok(0),
        None => {
            let (results, stopped) = work_returns(ctx, &jobs, test);
            ctx.fact_private(
                "results",
                json!(
                    results
                        .iter()
                        .map(|(a, r)| json!([a, r.as_ref().map(Outcome::to_json)]))
                        .collect::<Vec<_>>()
                ),
            );
            (answers(&results), stopped)
        }
    };
    let out = with_results(out, &answers, &jobs);

    let path = work.join(FILE);
    write_book(&out, &path)?;
    if !test {
        ctx.put_drive(&folder, &path, XLSX, "AGENT WORK")?;
    }
    let text = message(&out, &answers, jobs.len(), stopped, test, today);
    let out_json = table_of(&out);
    ctx.fact("out.columns", out_json["columns"].clone());
    ctx.fact_private("out.rows", out_json["rows"].clone());
    let summary = summary_json(&out);
    for k in ["months", "portals", "sums"] {
        ctx.fact(&format!("summary.{k}"), summary[k].clone());
    }
    ctx.fact("stopped", json!(stopped));
    ctx.fact("test", json!(test));
    ctx.fact("text", json!(text));
    ctx.send(&text)?;
    Ok(u8::from(stopped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_core::xlsx::sheet_names;
    use ultron_workings::erp_oms_return::COLUMNS;

    fn golden(name: &str) -> Value {
        let path = ultron_core::config::project_root()
            .join("rust/fixtures/golden/shadow")
            .join(format!("{name}.json"));
        serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
    }

    #[test]
    fn report_values_typed_as_polars_types_them() {
        assert_eq!(as_text(&json!(12)), json!("12"));
        assert_eq!(as_text(&json!(2.0)), json!("2.0"));
        assert_eq!(as_text(&json!(1.5)), json!("1.5"));
        assert_eq!(as_text(&json!(true)), json!("true"));
        assert_eq!(as_text(&json!("2026-01-02T03:04:05")), json!("2026-01-02 03:04:05"));
        assert_eq!(as_text(&Value::Null), Value::Null);
        assert_eq!(
            as_time(&json!("2026-01-02T03:04:05")).expect("time"),
            json!("2026-01-02 03:04:05.000000")
        );
        assert!(as_time(&json!("soon")).is_err());
    }

    /// The golden runs' sheet, written and read back, gives the prev table the next run starts from; the SUMMARY
    /// figures and the workbook's sheets are Python's.
    #[test]
    fn the_sheet_reads_back_as_the_next_run_reads_it() {
        let b = golden("erp_oms_return");
        let lines = erp_lines(
            &Table::of(&b["grn"]).expect("grn"),
            &Table::of(&b["dispatch"]).expect("dispatch"),
        )
        .expect("lines");
        let lines = with_known(lines, &Table::of(&b["prev"]).expect("prev")).expect("known");
        let mut jobs = jobs_of(&lines).expect("jobs");
        let limit = b["limit"].as_u64().unwrap_or(0) as usize;
        if limit > 0 {
            jobs.truncate(limit);
        }
        let answers = answers_of(&b["results"]);
        let out = with_results(lines, &answers, &jobs);
        let summary = summary_json(&out);
        assert_eq!(summary, b["summary"]);
        let dir = std::env::temp_dir().join(format!("ultron-erp-oms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(FILE);
        write_book(&out, &path).expect("write");
        assert_eq!(sheet_names(&path).expect("names"), vec!["2026", "SUMMARY"]);
        let (head, body) = read_excel_text(&path, SHEET).expect("read");
        assert_eq!(head, COLUMNS.to_vec());
        let read = prev_of(&head, &body);
        assert!(!read.rows.is_empty());
        assert_eq!(table_value(&read), table_value(&prev_from_out(&b["out"])));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_text_table_reads_as_pandas_reads_it() {
        let dir = std::env::temp_dir().join(format!("ultron-erp-oms-text-{}", std::process::id()));
        let path = dir.join("t.xlsx");
        let sheet = ultron_core::xlsx::Sheet {
            name: SHEET.into(),
            headers: vec!["FWD AWB".into(), "SKU".into(), "SKU".into(), String::new()],
            rows: vec![
                vec![Cell::Text(" ab12 ".into()), Cell::Float(5.0), Cell::Text("NA".into())],
                vec![Cell::Empty, Cell::Float(1.5)],
                vec![Cell::Float(12345.0), Cell::Text("X".into())],
                vec![],
            ],
        };
        ultron_core::xlsx::write_sheets(&path, &[sheet], &ultron_core::xlsx::Options::default()).expect("write");
        let (head, body) = read_excel_text(&path, SHEET).expect("read");
        assert_eq!(head, vec!["FWD AWB", "SKU", "SKU.1"]);
        assert_eq!(body.len(), 3);
        assert_eq!(body[0], vec![Some(" ab12 ".to_string()), Some("5".to_string()), None]);
        assert_eq!(body[1][1].as_deref(), Some("1.5"));
        let prev = prev_of(&head, &body);
        assert_eq!(prev.rows.len(), 2);
        assert_eq!(prev.rows[0][0], json!("AB12"));
        assert_eq!(prev.rows[1][0], json!("12345"));
        assert_eq!(prev.rows[1][3], json!(""));
        std::fs::remove_dir_all(dir).ok();
    }
}
