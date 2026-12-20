//! ERP to OMSGuru returns (`python run.py erp-oms-return`, evening; workings/erp_oms_return/pipeline.py): a return the
//! ERP booked in its GRN is accepted in OMSGuru as Good. The shadow starts from what the Python run read, as typed
//! tables (the ERP's GRN and dispatch reports, the sheet of the last run) and what each AWB's try answered, and reruns
//! the rules: the GRN lines with their print date, what the sheet knew, which AWBs to try with which SKUs, the
//! answers on the lines, the SUMMARY figures and the Telegram message. It never logs in to OMSGuru or the ERP and
//! accepts nothing: the tries themselves (accept.py) stay Python's.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, commas, parse_date, parse_time, py_float_of};

pub const DONE: &str = "Accepted";
pub const NO_ID: &str = "No ERP ID";
pub const NO_DATA: &str = "No GRN date, qty or SKU: check";
pub const FAILS_IN_A_ROW: usize = 40;
pub const COLUMNS: [&str; 19] = [
    "GRN DATE",
    "GRN VOUCHER",
    "PORTAL",
    "OMS CHANNEL",
    "ORDER DATE",
    "SHIPPING LABEL PRINT DATE",
    "ORDER ID",
    "ITEM ID",
    "SUB ORDER ID",
    "FWD AWB",
    "RT AWB",
    "SKU",
    "BARCODE",
    "QTY",
    "ERP STATUS",
    "OMS STATUS",
    "ACTION",
    "NOTE IN OMS",
    "ERP REMARK",
];
const KEEP: [&str; 6] = [
    "OMS CHANNEL",
    "ORDER DATE",
    "ORDER ID",
    "SUB ORDER ID",
    "RT AWB",
    "OMS STATUS",
];
const KEEP_LINE: [&str; 2] = ["ACTION", "NOTE IN OMS"];
/// (sheet column, field of the try's answer).
const RESULT_FIELDS: [(&str, &str); 5] = [
    ("ORDER ID", "order_no"),
    ("ORDER DATE", "order_date"),
    ("OMS CHANNEL", "channel"),
    ("RT AWB", "return_awb"),
    ("OMS STATUS", "status"),
];

/// A table as the recorder writes a Polars frame: column -> index, rows of JSON values.
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    pub fn of(v: &Value) -> Result<Self> {
        let columns = v["columns"]
            .as_array()
            .context("a table without columns")?
            .iter()
            .map(|c| c.as_str().unwrap_or("").to_string())
            .collect();
        let rows = v["rows"]
            .as_array()
            .context("a table without rows")?
            .iter()
            .map(|r| r.as_array().cloned().unwrap_or_default())
            .collect();
        Ok(Table { columns, rows })
    }

    pub fn col(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }

    fn need(&self, name: &str) -> Result<usize> {
        self.col(name)
            .with_context(|| format!("the table has no column {name}"))
    }
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// Python's `blank`: stripped text; empty, "-" and missing-value words as "".
pub fn blank(v: &Value) -> String {
    match text(v) {
        None => String::new(),
        Some(s) => {
            let t = s.trim();
            if ["-", "nan", "NaN", "None", "NaT"].contains(&t) {
                String::new()
            } else {
                t.to_string()
            }
        }
    }
}

/// Polars' `> 0` on a float: NaN counts as the largest value.
fn positive(q: Option<f64>) -> bool {
    q.is_some_and(|x| x.is_nan() || x > 0.0)
}

/// One GRN line, the sheet's columns.
#[derive(Clone, Debug, Default)]
pub struct Line {
    pub grn_date: Option<String>,
    pub voucher: Option<String>,
    pub portal: String,
    pub print_date: Option<String>,
    pub item_id: String,
    pub fwd_awb: String,
    pub sku: String,
    pub barcode: Option<String>,
    pub qty: Option<f64>,
    pub erp_status: Option<String>,
    pub remark: String,
    /// OMS CHANNEL, ORDER DATE, ORDER ID, SUB ORDER ID, RT AWB, OMS STATUS, ACTION, NOTE IN OMS
    pub kept: BTreeMap<&'static str, String>,
}

impl Line {
    fn get(&self, c: &str) -> &str {
        self.kept.get(c).map_or("", String::as_str)
    }

    fn set(&mut self, c: &'static str, v: String) {
        self.kept.insert(c, v);
    }

    fn key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.fwd_awb,
            self.sku.to_uppercase(),
            blank(&json!(self.voucher))
        )
    }

    fn complete(&self) -> bool {
        self.grn_date.is_some() && positive(self.qty) && !self.sku.is_empty()
    }

    fn pending(&self) -> bool {
        !self.fwd_awb.is_empty() && self.complete() && self.get("ACTION") != DONE
    }

    pub fn to_json(&self) -> Vec<Value> {
        let o = |v: &Option<String>| v.clone().map_or(Value::Null, Value::String);
        COLUMNS
            .iter()
            .map(|c| match *c {
                "GRN DATE" => o(&self.grn_date),
                "GRN VOUCHER" => o(&self.voucher),
                "PORTAL" => json!(self.portal),
                "SHIPPING LABEL PRINT DATE" => o(&self.print_date),
                "ITEM ID" => json!(self.item_id),
                "FWD AWB" => json!(self.fwd_awb),
                "SKU" => json!(self.sku),
                "BARCODE" => o(&self.barcode),
                "QTY" => self.qty.map_or(Value::Null, |q| json!(q)),
                "ERP STATUS" => o(&self.erp_status),
                "ERP REMARK" => json!(self.remark),
                other => json!(self.get(other)),
            })
            .collect()
    }
}

fn empty_kept() -> BTreeMap<&'static str, String> {
    KEEP.iter()
        .chain(KEEP_LINE.iter())
        .map(|c| (*c, String::new()))
        .collect()
}

/// `erp_lines` on the typed tables: every GRN line, the AWB in capitals, the first label print date of its AWB.
pub fn erp_lines(grn: &Table, dispatch: &Table) -> Result<Vec<Line>> {
    if grn.rows.is_empty() {
        bail!("the ERP's GRN report has no lines");
    }
    let (o, w) = (dispatch.need("Order ID")?, dispatch.need("Voucher Date")?);
    let mut printed: HashMap<Option<String>, Option<String>> = HashMap::new();
    for r in &dispatch.rows {
        let awb = text(&r[o]).map(|s| s.trim().to_uppercase());
        let when = text(&r[w]);
        let e = printed.entry(awb).or_insert(None);
        if let Some(t) = when
            && e.as_ref().is_none_or(|m| t < *m)
        {
            *e = Some(t);
        }
    }
    let c = |n: &str| grn.need(n);
    let (date, no, stock, bar, sku, portal, track, item, remark, qty) = (
        c("Voucher Date")?,
        c("Voucher No.")?,
        c("Stock Type")?,
        c("Barcode")?,
        c("SKU Code")?,
        c("Order Portal Name")?,
        c("Order Tracking Id")?,
        c("Order Item Id")?,
        c("Trans. Remarks")?,
        c("Qty (Pcs.)")?,
    );
    Ok(grn
        .rows
        .iter()
        .map(|r| {
            let fwd = blank(&r[track]).to_uppercase();
            let p = blank(&r[portal]);
            Line {
                grn_date: text(&r[date]),
                voucher: text(&r[no]),
                portal: if p.is_empty() { "No Portal".into() } else { p },
                print_date: printed.get(&Some(fwd.clone())).cloned().flatten(),
                item_id: blank(&r[item]),
                sku: blank(&r[sku]),
                barcode: text(&r[bar]),
                qty: text(&r[qty]).and_then(|s| polars_float(s.trim())),
                erp_status: text(&r[stock]).map(|s| format!("GRN {}", s.trim())),
                remark: blank(&r[remark]),
                fwd_awb: fwd,
                kept: empty_kept(),
            }
        })
        .collect())
}

/// Polars' text to Float64 cast (strict=False): a number Rust reads, "inf" / "nan" too; anything else is null.
fn polars_float(s: &str) -> Option<f64> {
    if s.is_empty() || s.contains(',') {
        return None;
    }
    s.parse::<f64>().ok()
}

/// `with_known`: what the last sheet knew, per AWB (KEEP) and per GRN line (KEEP_LINE); lines with no id, or with no
/// date, qty or SKU, say so.
pub fn with_known(mut lines: Vec<Line>, prev: &Table) -> Result<Vec<Line>> {
    let fwd = prev.need("FWD AWB")?;
    let cell = |r: &Vec<Value>, c: &str| prev.col(c).and_then(|i| text(&r[i])).unwrap_or_default();
    let mut by_awb: HashMap<String, &Vec<Value>> = HashMap::new();
    let mut by_line: HashMap<String, &Vec<Value>> = HashMap::new();
    for r in &prev.rows {
        let awb = text(&r[fwd]).unwrap_or_default();
        let key = format!(
            "{awb}|{}|{}",
            blank(&json!(cell(r, "SKU"))).to_uppercase(),
            blank(&json!(cell(r, "GRN VOUCHER")))
        );
        by_awb.insert(awb, r);
        by_line.insert(key, r);
    }
    for l in &mut lines {
        let has_id = !l.fwd_awb.is_empty();
        if has_id {
            let a = by_awb.get(&l.fwd_awb).copied();
            for c in KEEP {
                l.set(c, a.map(|r| cell(r, c)).unwrap_or_default());
            }
            let k = by_line.get(&l.key()).copied();
            for c in KEEP_LINE {
                l.set(c, k.map(|r| cell(r, c)).unwrap_or_default());
            }
        }
        if !has_id {
            l.set("ACTION", NO_ID.into());
        } else if !l.complete() && l.get("ACTION") != DONE {
            l.set("ACTION", NO_DATA.into());
        }
    }
    Ok(lines)
}

/// One AWB to try: its SKUs (upper case, A to Z) and units, the last GRN day, the GRN type.
#[derive(Clone, Debug)]
pub struct Job {
    pub awb: String,
    pub skus: Vec<(String, i64)>,
    pub day: String,
    pub kind: Option<String>,
}

impl Job {
    pub fn to_json(&self) -> Value {
        let skus: serde_json::Map<String, Value> = self.skus.iter().map(|(k, q)| (k.clone(), json!(q))).collect();
        json!({"awb": self.awb, "skus": skus, "day": self.day, "type": self.kind})
    }
}

/// `jobs_of`: one job per AWB with lines to accept, AWBs A to Z.
pub fn jobs_of(lines: &[Line]) -> Result<Vec<Job>> {
    /// SKU -> units, the last GRN day, the GRN type of the last line.
    type Todo = (BTreeMap<String, f64>, Option<String>, Option<String>);
    let mut by: BTreeMap<String, Todo> = BTreeMap::new();
    for l in lines.iter().filter(|l| l.pending()) {
        let e = by.entry(l.fwd_awb.clone()).or_default();
        *e.0.entry(l.sku.to_uppercase()).or_insert(0.0) += l.qty.unwrap_or(0.0);
        if let Some(d) = &l.grn_date
            && e.1.as_ref().is_none_or(|m| d > m)
        {
            e.1 = Some(d.clone());
        }
        e.2 = l.erp_status.clone();
    }
    by.into_iter()
        .map(|(awb, (skus, day, kind))| {
            let day = day
                .as_deref()
                .and_then(parse_date)
                .with_context(|| format!("AWB {awb}: no GRN day"))?
                .format("%d-%m-%Y")
                .to_string();
            Ok(Job {
                awb,
                skus: skus.into_iter().map(|(k, q)| (k, q.trunc() as i64)).collect(),
                day,
                kind,
            })
        })
        .collect()
}

/// What one AWB's try answered (None: the try failed).
#[derive(Clone, Debug)]
pub struct Answer {
    pub outcome: String,
    pub detail: String,
    pub done: Vec<String>,
    pub note: bool,
    pub fields: BTreeMap<String, String>,
}

pub fn answers_of(v: &Value) -> Vec<(String, Option<Answer>)> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let awb = p[0].as_str().unwrap_or("").to_string();
            let a = &p[1];
            let answer = (!a.is_null()).then(|| Answer {
                outcome: a["outcome"].as_str().unwrap_or("").to_string(),
                detail: a["detail"].as_str().unwrap_or("").to_string(),
                done: a["done"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect(),
                note: a["note"].as_bool().unwrap_or(false),
                fields: RESULT_FIELDS
                    .iter()
                    .map(|(_, f)| (f.to_string(), a[*f].as_str().unwrap_or("").to_string()))
                    .collect(),
            });
            (awb, answer)
        })
        .collect()
}

/// `action_of`: what an AWB's answer means for its pending lines.
pub fn action_of(res: Option<&Answer>) -> String {
    let Some(res) = res else {
        return "Not accepted: failed".into();
    };
    match res.outcome.as_str() {
        "Accepted" | "Already accepted" => DONE.into(),
        "SKU not on the form" => "ERP and OMS SKU differ: check".into(),
        "Qty above sent" => "ERP qty above sent: check".into(),
        "OMS shows cancelled" => "OMS shows cancelled: check".into(),
        "Partly received in OMS" => "OMS shows part received: check".into(),
        "Not found in OMS" => res.outcome.clone(),
        "Would accept" => "To accept".into(),
        _ => {
            let why = if res.detail.is_empty() {
                &res.outcome
            } else {
                &res.detail
            };
            format!("Not accepted: {why}").chars().take(60).collect()
        }
    }
}

/// `with_results`: the answers on their lines, then sorted by GRN DATE, GRN VOUCHER (nulls last, stable).
pub fn with_results(mut lines: Vec<Line>, answers: &[(String, Option<Answer>)], jobs: &[Job]) -> Vec<Line> {
    let day_of: HashMap<&str, &str> = jobs.iter().map(|j| (j.awb.as_str(), j.day.as_str())).collect();
    let by: HashMap<&str, Option<&Answer>> = answers.iter().map(|(a, r)| (a.as_str(), r.as_ref())).collect();
    for l in &mut lines {
        let pending = l.pending();
        let Some(res) = by.get(l.fwd_awb.as_str()).copied() else {
            if l.get("ACTION").is_empty() {
                l.set("ACTION", "To accept".into());
            }
            continue;
        };
        let action = action_of(res);
        if pending {
            let done = res.is_some_and(|r| r.done.contains(&l.sku.to_uppercase()));
            l.set("ACTION", if done { DONE.into() } else { action });
        }
        if let Some(r) = res {
            for (c, f) in RESULT_FIELDS {
                let v = &r.fields[f];
                if !v.is_empty() {
                    l.set(c, v.clone());
                }
            }
        }
        if pending && res.is_some_and(|r| r.note) && l.get("ACTION") == DONE {
            let day = day_of.get(l.fwd_awb.as_str()).copied().unwrap_or("");
            l.set("NOTE IN OMS", format!("Return accepted in ERP {day}"));
        }
        if l.get("ACTION").is_empty() {
            l.set("ACTION", "To accept".into());
        }
    }
    lines.sort_by(|a, b| {
        let key = |v: &Option<String>| (v.is_none(), v.clone().unwrap_or_default());
        key(&a.grn_date)
            .cmp(&key(&b.grn_date))
            .then_with(|| key(&a.voucher).cmp(&key(&b.voucher)))
    });
    lines
}

/// SUMMARY's figures: months with a GRN (first day, as recorded), portals by qty (most first, equal qty A to Z),
/// (month, portal, accepted) -> qty.
pub type Sums = BTreeMap<(Option<String>, String, bool), f64>;

pub fn summary_of(lines: &[Line]) -> (Vec<String>, Vec<String>, Sums) {
    let month = |d: &Option<String>| {
        d.as_deref()
            .and_then(parse_time)
            .map(|t| format!("{}-01 00:00:00.000000", t.format("%Y-%m")))
    };
    let mut sums: Sums = BTreeMap::new();
    let mut portal: BTreeMap<String, f64> = BTreeMap::new();
    for l in lines {
        let q = l.qty.unwrap_or(0.0);
        *sums
            .entry((month(&l.grn_date), l.portal.clone(), l.get("ACTION") == DONE))
            .or_insert(0.0) += q;
        *portal.entry(l.portal.clone()).or_insert(0.0) += q;
    }
    let months: BTreeSet<String> = sums.keys().filter_map(|(m, _, _)| m.clone()).collect();
    let mut portals: Vec<(String, f64)> = portal.into_iter().collect();
    portals.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    (
        months.into_iter().collect(),
        portals.into_iter().map(|(p, _)| p).collect(),
        sums,
    )
}

/// The Telegram message.
pub fn message(
    lines: &[Line],
    answers: &[(String, Option<Answer>)],
    jobs: usize,
    stopped: bool,
    test: bool,
    today: chrono::NaiveDate,
) -> String {
    let mut qty: BTreeMap<String, f64> = BTreeMap::new();
    for l in lines {
        *qty.entry(l.get("ACTION").to_string()).or_insert(0.0) += l.qty.unwrap_or(0.0);
    }
    let total: f64 = lines.iter().map(|l| l.qty.unwrap_or(0.0)).sum();
    let (done, total) = (qty.get(DONE).copied().unwrap_or(0.0) as i64, total as i64);
    let mut others: Vec<(String, i64)> = qty
        .iter()
        .filter(|(k, _)| k.as_str() != DONE && k.as_str() != NO_ID)
        .map(|(k, v)| (k.clone(), *v as i64))
        .collect();
    others.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let accepted_now = answers
        .iter()
        .filter(|(_, r)| r.as_ref().is_some_and(|r| r.outcome == "Accepted"))
        .count();
    let no_qty = lines.iter().filter(|l| l.qty.is_none()).count();
    let mut out = vec![
        "↩️ <b>ERP to OMSGuru returns</b>".to_string(),
        format!("<i>{}</i>", today.format("%d %b %Y")),
        String::new(),
        format!(
            "Accepted today: <b>{}</b> of {} AWBs tried",
            commas(accepted_now as i64),
            commas(jobs as i64)
        ),
        format!(
            "ERP returns {}, OMS accepted {}, pending {}",
            commas(total),
            commas(done),
            commas(total - done)
        ),
        format!(
            "No id in the ERP: {}",
            commas(qty.get(NO_ID).copied().unwrap_or(0.0) as i64)
        ),
    ];
    if no_qty > 0 {
        out.push(format!(
            "GRN lines with no qty (left out of the totals): {}",
            commas(no_qty as i64)
        ));
    }
    for (k, v) in others.iter().take(6) {
        out.push(format!(
            "{}: {}",
            esc(&k.chars().take(44).collect::<String>()),
            commas(*v)
        ));
    }
    if stopped {
        out.push(format!(
            "\n❌ Stopped after {FAILS_IN_A_ROW} failures in a row: the next run goes on"
        ));
    }
    if test {
        out.push("\n<i>test run: nothing accepted, Drive not changed</i>".into());
    }
    out.join("\n")
}

fn table_json(lines: &[Line]) -> Value {
    json!({"columns": COLUMNS, "rows": lines.iter().map(Line::to_json).collect::<Vec<_>>()})
}

fn without_dtypes(v: &Value) -> Value {
    json!({"columns": v["columns"], "rows": v["rows"]})
}

/// The shadow compare of one run's bundle.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("erp-oms-return");
    let lines = match erp_lines(&Table::of(b.get("grn")?)?, &Table::of(b.get("dispatch")?)?) {
        Ok(l) => l,
        Err(e) => {
            r.failed("GRN lines", &e);
            return Ok(r);
        }
    };
    r.same_value("GRN lines", &without_dtypes(b.get("lines")?), &table_json(&lines));
    let lines = with_known(lines, &Table::of(b.get("prev")?)?)?;
    let mut jobs = jobs_of(&lines)?;
    let limit = b.value("limit").as_u64().unwrap_or(0) as usize;
    if limit > 0 {
        jobs.truncate(limit);
    }
    r.same_value(
        "AWBs to try",
        b.get("jobs")?,
        &Value::Array(jobs.iter().map(Job::to_json).collect()),
    );
    let answers = answers_of(b.get("results")?);
    let lines = with_results(lines, &answers, &jobs);
    r.same_value("sheet 2026", &without_dtypes(b.get("out")?), &table_json(&lines));

    let (months, portals, sums) = summary_of(&lines);
    let s = b.get("summary")?;
    r.same_value("summary months", &s["months"], &json!(months));
    r.same_value("summary portals", &s["portals"], &json!(portals));
    let key = |m: &Value, p: &Value, a: &Value| {
        (
            m.as_str().map(String::from),
            p.as_str().unwrap_or("").to_string(),
            a.as_bool().unwrap_or(false),
        )
    };
    let python: BTreeMap<_, f64> = s["sums"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| (key(&x[0], &x[1], &x[2]), py_float_of(&x[3]).unwrap_or(f64::NAN)))
        .collect();
    let as_json = |m: &BTreeMap<(Option<String>, String, bool), f64>| {
        Value::Array(m.iter().map(|((mm, p, a), q)| json!([mm, p, a, q])).collect())
    };
    r.same_value("summary sums", &as_json(&python), &as_json(&sums));

    let today = b.date("today")?;
    let stopped = b.value("stopped").as_bool().unwrap_or(false);
    let test = b.value("test").as_bool().unwrap_or(false);
    r.same_text(
        "telegram text",
        &b.text("text")?,
        &message(&lines, &answers, jobs.len(), stopped, test, today),
    );
    Ok(r)
}

/// The GRN lines as the recorder writes the sheet's table (`lines`, `out`): the columns, one row per line.
pub fn table_of(lines: &[Line]) -> Value {
    table_json(lines)
}

/// `summary_of` as the Python run records it: the months, the portals, and [month, portal, accepted, qty] sorted as
/// Python sorts them (months in order, no month last, then portal, then not accepted before accepted).
pub fn summary_json(lines: &[Line]) -> Value {
    let (months, portals, sums) = summary_of(lines);
    let mut rows: Vec<_> = sums.iter().collect();
    rows.sort_by(|a, b| {
        let key =
            |k: &(Option<String>, String, bool)| (k.0.is_none(), k.0.clone().unwrap_or_default(), k.1.clone(), k.2);
        key(a.0).cmp(&key(b.0))
    });
    json!({
        "months": months,
        "portals": portals,
        "sums": rows.into_iter().map(|((m, p, a), q)| json!([m, p, a, q])).collect::<Vec<_>>(),
    })
}

/// A cell's A1 name (`xl_rowcol_to_cell`), `$` before the row and / or the column when asked.
fn rc(row: u32, col: u16, row_abs: bool, col_abs: bool) -> String {
    let mut name = String::new();
    let mut n = u32::from(col) + 1;
    while n > 0 {
        let r = (n - 1) % 26;
        name.insert(0, char::from(b'A' + r as u8));
        n = (n - 1) / 26;
    }
    format!(
        "{}{name}{}{}",
        if col_abs { "$" } else { "" },
        if row_abs { "$" } else { "" },
        row + 1
    )
}

fn excel_time(t: &chrono::NaiveDateTime) -> Result<rust_xlsxwriter::ExcelDateTime> {
    use chrono::{Datelike, Timelike};
    Ok(
        rust_xlsxwriter::ExcelDateTime::from_ymd(t.year() as u16, t.month() as u8, t.day() as u8)?.and_hms(
            t.hour() as u16,
            t.minute() as u8,
            f64::from(t.second()) + f64::from(t.nanosecond()) / 1e9,
        )?,
    )
}

fn result_text(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

/// pipeline.py `write`: sheet 2026 (every GRN line) and a SUMMARY of formulas on it, with their values: month, then
/// portal and month: ERP Return, OMS Accepted, Pending (qty, by GRN date). The same cells, formats and formulas as
/// Python's xlsxwriter workbook.
pub fn write_book(lines: &[Line], path: &std::path::Path) -> Result<()> {
    use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Formula, Workbook};
    let sheet = "2026";
    let letter = |c: &str| {
        let i = COLUMNS.iter().position(|x| *x == c).unwrap_or(0);
        char::from(b'A' + i as u8)
    };
    let rng = |c: &str| format!("'{sheet}'!${0}:${0}", letter(c));
    let (months, portals, sums) = summary_of(lines);
    let value = |m: Option<&String>, p: Option<&String>, accepted: bool| -> f64 {
        sums.iter()
            .filter(|((mm, pp, aa), _)| {
                m.is_none_or(|m| mm.as_ref() == Some(m)) && p.is_none_or(|p| pp == p) && (*aa || !accepted)
            })
            .map(|(_, q)| q)
            .sum()
    };
    let formula = |m: Option<&str>, p: Option<&str>, accepted: bool| -> String {
        let mut crit = vec![];
        if let Some(m) = m {
            crit.push(format!("{},\">=\"&{m}", rng("GRN DATE")));
            crit.push(format!("{},\"<\"&EDATE({m},1)", rng("GRN DATE")));
        }
        if let Some(p) = p {
            crit.push(format!("{},{p}", rng("PORTAL")));
        }
        if accepted {
            crit.push(format!("{},\"{DONE}\"", rng("ACTION")));
        }
        format!("=SUMIFS({},{})", rng("QTY"), crit.join(","))
    };
    let f = |v: f64, text: String| Formula::new(text).set_result(result_text(v));

    let base = Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(0xBFBFBF));
    let hdr = base
        .clone()
        .set_bold()
        .set_background_color(Color::RGB(0xFFC000))
        .set_align(FormatAlign::Center);
    let sub = base
        .clone()
        .set_bold()
        .set_background_color(Color::RGB(0xFFE699))
        .set_align(FormatAlign::Center);
    let ttl = base
        .clone()
        .set_bold()
        .set_font_size(12)
        .set_background_color(Color::RGB(0xFFF2CC));
    let txt = base.clone();
    let n = base.clone().set_num_format("#,##0");
    let mon = base.clone().set_num_format("mmm-yy").set_align(FormatAlign::Left);
    let tt = base.clone().set_bold().set_background_color(Color::RGB(0xFFE699));
    let tn = tt.clone().set_num_format("#,##0");
    let mh = hdr.clone().set_num_format("mmm-yy");
    let day = Format::new().set_num_format("dd-mmm-yy");

    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name(sheet)?;
    for (j, c) in COLUMNS.iter().enumerate() {
        let j = j as u16;
        ws.write_string_with_format(0, j, *c, &hdr)?;
        let narrow = if c.contains("AWB") || c.contains("ID") { 14 } else { 11 };
        ws.set_column_width(j, (c.len() + 3).max(narrow) as f64)?;
    }
    for (i, l) in lines.iter().enumerate() {
        let r = i as u32 + 1;
        for (j, v) in l.to_json().into_iter().enumerate() {
            let j = j as u16;
            let col = COLUMNS[j as usize];
            match v {
                Value::Null => {}
                Value::String(s) if s.is_empty() => {}
                Value::String(s) if col == "GRN DATE" || col == "SHIPPING LABEL PRINT DATE" => {
                    match parse_time(&s) {
                        Some(t) => ws.write_datetime_with_format(r, j, excel_time(&t)?, &day)?,
                        None => ws.write_string(r, j, &s)?,
                    };
                }
                Value::String(s) => {
                    ws.write_string(r, j, &s)?;
                }
                Value::Number(x) => {
                    let x = x.as_f64().unwrap_or(f64::NAN);
                    if !x.is_nan() {
                        ws.write_number(r, j, x)?;
                    }
                }
                other => {
                    ws.write_string(r, j, other.to_string())?;
                }
            }
        }
    }
    ws.set_freeze_panes(1, 0)?;
    ws.autofilter(0, 0, lines.len() as u32, COLUMNS.len() as u16 - 1)?;

    let s = wb.add_worksheet();
    s.set_name("SUMMARY")?;
    s.merge_range(0, 0, 0, 3, "RETURNS BY MONTH (QTY, BY GRN DATE)", &ttl)?;
    for (j, h) in ["Month", "ERP Return", "OMS Accepted", "Pending"].iter().enumerate() {
        s.write_string_with_format(1, j as u16, *h, &hdr)?;
    }
    let month_time = |m: &String| parse_time(m).context("a month that is no time");
    let mut r: u32 = 2;
    for m in &months {
        s.write_datetime_with_format(r, 0, excel_time(&month_time(m)?)?, &mon)?;
        let (e, a) = (value(Some(m), None, false), value(Some(m), None, true));
        let at = rc(r, 0, false, false);
        s.write_formula_with_format(r, 1, f(e, formula(Some(&at), None, false)), &n)?;
        s.write_formula_with_format(r, 2, f(a, formula(Some(&at), None, true)), &n)?;
        s.write_formula_with_format(
            r,
            3,
            f(e - a, format!("={}-{}", rc(r, 1, false, false), rc(r, 2, false, false))),
            &n,
        )?;
        r += 1;
    }
    s.write_string_with_format(r, 0, "Total", &tt)?;
    let (all, acc) = (value(None, None, false), value(None, None, true));
    for (j, v) in [(1u16, all), (2, acc), (3, all - acc)] {
        let text = format!(
            "=SUM({}:{})",
            rc(2, j, false, false),
            rc(r.saturating_sub(1), j, false, false)
        );
        s.write_formula_with_format(r, j, f(v, text), &tn)?;
    }
    r += 3;
    let width = 1 + 3 * (months.len() as u16 + 1);
    s.merge_range(
        r,
        0,
        r,
        width - 1,
        "RETURNS BY PORTAL AND MONTH (QTY, BY GRN DATE)",
        &ttl,
    )?;
    r += 1;
    s.merge_range(r, 0, r + 1, 0, "Portal", &hdr)?;
    for (i, m) in months.iter().enumerate() {
        let c = 1 + 3 * i as u16;
        s.merge_range(r, c, r, c + 2, "", &mh)?;
        s.write_datetime_with_format(r, c, excel_time(&month_time(m)?)?, &mh)?;
    }
    let c = 1 + 3 * months.len() as u16;
    s.merge_range(r, c, r, c + 2, "Total", &hdr)?;
    for i in 0..=months.len() as u16 {
        for (j, h) in ["ERP Return", "OMS Accepted", "Pending"].iter().enumerate() {
            s.write_string_with_format(r + 1, 1 + 3 * i + j as u16, *h, &sub)?;
        }
    }
    let (head, top) = (r, r + 2);
    r = top;
    for p in &portals {
        s.write_string_with_format(r, 0, p, &txt)?;
        for (i, m) in months.iter().enumerate() {
            let c = 1 + 3 * i as u16;
            let (e, a) = (value(Some(m), Some(p), false), value(Some(m), Some(p), true));
            let (mc, pc) = (rc(head, c, true, true), rc(r, 0, false, true));
            s.write_formula_with_format(r, c, f(e, formula(Some(&mc), Some(&pc), false)), &n)?;
            s.write_formula_with_format(r, c + 1, f(a, formula(Some(&mc), Some(&pc), true)), &n)?;
            s.write_formula_with_format(
                r,
                c + 2,
                f(
                    e - a,
                    format!("={}-{}", rc(r, c, false, false), rc(r, c + 1, false, false)),
                ),
                &n,
            )?;
        }
        let c = 1 + 3 * months.len() as u16;
        let (e, a) = (value(None, Some(p), false), value(None, Some(p), true));
        for (k, v) in [e, a, e - a].into_iter().enumerate() {
            let cells: Vec<String> = (0..months.len() as u16)
                .map(|i| rc(r, 1 + 3 * i + k as u16, false, false))
                .collect();
            s.write_formula_with_format(r, c + k as u16, f(v, format!("={}", cells.join("+"))), &n)?;
        }
        r += 1;
    }
    s.write_string_with_format(r, 0, "Total", &tt)?;
    for c in 1..width {
        let (i, k) = ((c - 1) / 3, (c - 1) % 3);
        let m = months.get(i as usize);
        let (e, a) = (value(m, None, false), value(m, None, true));
        let v = [e, a, e - a][k as usize];
        let text = format!(
            "=SUM({}:{})",
            rc(top, c, false, false),
            rc(r.saturating_sub(1), c, false, false)
        );
        s.write_formula_with_format(r, c, f(v, text), &tn)?;
    }
    s.set_column_width(0, 14)?;
    for c in 1..width {
        s.set_column_width(c, 12)?;
    }
    s.set_freeze_panes(0, 1)?;
    s.set_active(true);
    wb.save(path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}
