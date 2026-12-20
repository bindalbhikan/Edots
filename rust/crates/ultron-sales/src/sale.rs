//! Daily sale report (Python `src/ultron/workings/sale/`): OMSGuru's units per order day and report block
//! (`oms_sales.py`), the Myntra SJIT counts from the Seller_Orders_Report (`sjit.parse`), RETURN from the team's
//! Daily OTP sheet (`returns.py`), CANCEL from the ERP's cancelled pieces (`erp_cancel.py`), the zero fill of the
//! report days (`SaleWorkbook.zero_fill`) and the Telegram report (`pipeline.telegram_report`). FBF, Slikk and the
//! Myntra live count are taken as Python read them (their cells are in the recorded sheet).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::Result;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use serde_json::{Value, json};
use ultron_core::telegram::esc;
use ultron_workings::ajio_tat::bundle::Bundle;

use crate::compare::{Grid, Report};
use crate::py::{date, head};

const IGNORE: &str = "-";
const CHANNEL_RULES: [(&str, &str); 8] = [
    ("cocoblu", "COCOBLU"),
    ("amazon", "AZ/FX/FBA"),
    ("meesho", "MEESHO"),
    ("ajio", "AJIO B2C"),
    ("flipkart", "FLIPKART"),
    ("myntra", "MYNTRA"),
    ("nykaa", "NYKAA"),
    ("snapdeal", IGNORE),
];
const MYNTRA_TOGETHER: [&str; 4] = [
    "myntra",
    "myntra ppmp",
    "myntra dressberry cc",
    "myntra fashfun murcia cc",
];
const REPORT_ORDER: [&str; 9] = [
    "AZ/FX/FBA",
    "COCOBLU",
    "MEESHO",
    "AJIO B2C",
    "FLIPKART",
    "FBF",
    "MYNTRA",
    "SJIT",
    "NYKAA",
];
const NOT_ERP: [&str; 3] = ["FBF", "SJIT", "SLIKK"];
const METRICS: [&str; 3] = ["GROSS", "RETURN", "CANCEL"];
const STAMP_COLUMNS: [&str; 10] = [
    "created on",
    "packed on",
    "fmpu date",
    "inscanned on",
    "shipped on",
    "delivered on",
    "cancelled on",
    "rto creation date",
    "lost date",
    "return creation date",
];

/// The sale sheet's blocks under OMSGuru's rule blocks (`OMS_BLOCKS`: sorted, Snapdeal left out).
fn oms_blocks() -> Vec<String> {
    let set: BTreeSet<&str> = CHANNEL_RULES.iter().map(|(_, b)| *b).filter(|b| *b != IGNORE).collect();
    set.into_iter().map(str::to_string).collect()
}

/// Python's `" ".join(s.split())`.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `oms_sales.block_for`: a channel name's report block (None: not a sale channel).
fn block_for(channel: &str) -> Option<String> {
    let label = match channel.split_once(" - ") {
        Some((_, market)) => squash(market),
        None => squash(channel),
    }
    .to_uppercase();
    let name = label.to_lowercase();
    for (keyword, block) in CHANNEL_RULES {
        if name.contains(keyword) {
            let own = block == "MYNTRA" && name.starts_with("myntra ") && !MYNTRA_TOGETHER.contains(&name.as_str());
            return Some(if own { label } else { block.to_string() });
        }
    }
    if label.is_empty() || label == "-" {
        return None;
    }
    if ["TOTAL", "SJIT", "FBF", "AZ/FX/FBA", "AMAZON/FLEX/FBA"].contains(&label.as_str()) || label.starts_with('=') {
        return Some(format!("OMS {label}"));
    }
    Some(label)
}

/// Python truthiness of a recorded value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn arr(v: Option<&Value>) -> Vec<Value> {
    v.and_then(Value::as_array).cloned().unwrap_or_default()
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    arr(v).iter().map(s).collect()
}

fn dates(v: Option<&Value>) -> Vec<NaiveDate> {
    arr(v).iter().filter_map(date).collect()
}

fn i(v: &Value) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    v.as_i64().unwrap_or_else(|| v.as_f64().unwrap_or(0.0) as i64)
}

/// `[[day, block, n], ...]` as text lines.
fn day_block_lines(list: &[(NaiveDate, String, i64)]) -> Vec<String> {
    list.iter().map(|(d, b, n)| format!("{d} | {b} | {n}")).collect()
}

// ------------------------------------------------------------------ OMSGuru

struct Oms {
    gross: Vec<(NaiveDate, String, i64)>,
    unmapped: Vec<(Value, i64)>,
    blocks: Vec<String>,
}

/// `blocks_of` + `report_blocks` on the recorded units and channel names.
fn oms(e: &Value) -> Oms {
    let names: Vec<(Value, Value)> = arr(e.get("names"))
        .iter()
        .filter_map(|p| {
            let p = p.as_array()?;
            Some((p.first()?.clone(), p.get(1).cloned().unwrap_or(Value::Null)))
        })
        .collect();
    let name_of = |chid: &Value| names.iter().find(|(k, _)| k == chid).map(|(_, v)| v.clone());
    let mut gross: BTreeMap<(NaiveDate, String), i64> = BTreeMap::new();
    let mut unmapped: Vec<(Value, i64)> = Vec::new();
    for u in arr(e.get("units")) {
        let u = u.as_array().cloned().unwrap_or_default();
        let (Some(day), Some(chid)) = (u.first().and_then(date), u.get(1)) else {
            continue;
        };
        let q = u.get(2).map(i).unwrap_or(0);
        let known = name_of(chid);
        let name = known.clone().unwrap_or_else(|| {
            if truthy(chid) {
                chid.clone()
            } else {
                Value::from("(blank)")
            }
        });
        let block = match &known {
            Some(n) if truthy(n) && truthy(chid) => block_for(&s(n)),
            _ => None,
        };
        match block.as_deref() {
            Some(IGNORE) => {}
            Some(b) => *gross.entry((day, b.to_string())).or_default() += q,
            None => match unmapped.iter_mut().find(|(k, _)| *k == name) {
                Some((_, n)) => *n += q,
                None => unmapped.push((name, q)),
            },
        }
    }
    let base = oms_blocks();
    let found: BTreeSet<String> = names
        .iter()
        .filter(|(c, n)| truthy(c) && truthy(n))
        .filter_map(|(_, n)| block_for(&s(n)))
        .filter(|b| b != IGNORE && !base.contains(b))
        .collect();
    let mut blocks = base;
    blocks.extend(found);
    Oms {
        gross: gross.into_iter().map(|((d, b), n)| (d, b, n)).collect(),
        unmapped,
        blocks,
    }
}

/// The GROSS values written per day (Cocoblu inside Amazon on a sheet without its block).
fn oms_written(o: &Oms, days: &[NaiveDate], cocoblu: &HashSet<NaiveDate>) -> Value {
    let by: HashMap<(NaiveDate, &str), i64> = o.gross.iter().map(|(d, b, n)| ((*d, b.as_str()), *n)).collect();
    let mut out = Vec::new();
    for d in days {
        let mut values: Vec<(String, i64)> = o
            .blocks
            .iter()
            .map(|b| (b.clone(), by.get(&(*d, b.as_str())).copied().unwrap_or(0)))
            .collect();
        if !cocoblu.contains(d) {
            let coco = values
                .iter()
                .position(|(b, _)| b == "COCOBLU")
                .map(|at| values.remove(at).1)
                .unwrap_or(0);
            if let Some((_, v)) = values.iter_mut().find(|(b, _)| b == "AZ/FX/FBA") {
                *v += coco;
            }
        }
        out.push(json!([
            d.to_string(),
            values.into_iter().map(|(b, v)| json!([b, v])).collect::<Vec<_>>()
        ]));
    }
    Value::Array(out)
}

// ------------------------------------------------------------------ SJIT

/// `portals.myntra.report_time`.
fn report_time(v: Option<&Value>) -> Option<NaiveDateTime> {
    let t = v.map(s).unwrap_or_default();
    let t = t.trim();
    ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(t, f).ok())
}

/// `portals.myntra.data_through`: the last day a report with that data time holds in full.
fn data_through(stamp: Option<NaiveDateTime>, today: NaiveDate) -> Option<NaiveDate> {
    let stamp = stamp?;
    if stamp.hour() >= 6 && stamp.date() < today {
        return Some(stamp.date());
    }
    Some(stamp.date().min(today) - Duration::days(1))
}

/// Units per day.
pub type Counts = BTreeMap<NaiveDate, i64>;

/// `sjit.parse` on the recorded report lines (`{"today", "texts"}`: each file's rows as the sale bot records them,
/// `ultron_workings::sjit_files::texts`): (gross per day, cancel per day, days held in full). The morning report's
/// whole Rust run counts its report files with it too.
pub fn sjit(e: &Value) -> (Counts, Counts, BTreeSet<NaiveDate>) {
    let today = e.get("today").and_then(date).unwrap_or_default();
    let texts: Vec<Vec<serde_json::Map<String, Value>>> = arr(e.get("texts"))
        .iter()
        .map(|t| arr(Some(t)).iter().filter_map(|r| r.as_object().cloned()).collect())
        .collect();
    let mut stamped: Vec<(Option<NaiveDateTime>, usize)> = texts
        .iter()
        .enumerate()
        .map(|(n, rows)| {
            let newest = rows
                .iter()
                .flat_map(|r| STAMP_COLUMNS.iter().filter_map(|c| report_time(r.get(*c))))
                .max();
            (newest, n)
        })
        .collect();
    // newest data first; equal stamps keep the order the files came in
    stamped.sort_by(|a, b| {
        b.0.unwrap_or(NaiveDateTime::MIN)
            .cmp(&a.0.unwrap_or(NaiveDateTime::MIN))
            .then(a.1.cmp(&b.1))
    });
    let mut lines: HashMap<String, &serde_json::Map<String, Value>> = HashMap::new();
    let mut covered = BTreeSet::new();
    for (stamp, n) in stamped {
        let through = data_through(stamp, today);
        for row in &texts[n] {
            let created = report_time(row.get("created on"));
            if let (Some(c), Some(t)) = (created, through)
                && c.date() <= t
            {
                covered.insert(c.date());
            }
            let po = row.get("po_type").map(s).unwrap_or_default().trim().to_lowercase();
            if po != "sjit" && po != "fbm" {
                continue;
            }
            let key = row.get("order line id").map(s).unwrap_or_default().trim().to_string();
            if !key.is_empty() {
                lines.entry(key).or_insert(row);
            }
        }
    }
    let (mut gross, mut cancel) = (Counts::new(), Counts::new());
    for row in lines.values() {
        let Some(created) = report_time(row.get("created on")) else {
            continue;
        };
        *gross.entry(created.date()).or_default() += 1;
        if row.get("order status").map(s).unwrap_or_default().trim().to_lowercase() == "f" {
            let at = report_time(row.get("cancelled on")).unwrap_or(created);
            *cancel.entry(at.date()).or_default() += 1;
        }
    }
    (gross, cancel, covered)
}

fn day_counts(v: Option<&Value>) -> Vec<String> {
    arr(v)
        .iter()
        .filter_map(|p| {
            let p = p.as_array()?;
            Some(format!("{} | {}", date(p.first()?)?, i(p.get(1)?)))
        })
        .collect()
}

// ------------------------------------------------------------------ the sheet

/// The recorded cells of some days: per day the blocks in sheet order with their GROSS / RETURN / CANCEL cells (None:
/// the sheet has no row for the day).
/// A day's blocks in sheet order, each with its cells by metric.
type Blocks = Vec<(String, BTreeMap<String, Value>)>;

#[derive(Clone)]
struct Sheet {
    days: Vec<(NaiveDate, Option<Blocks>)>,
}

impl Sheet {
    fn read(v: Option<&Value>) -> Self {
        let days = arr(v)
            .iter()
            .filter_map(|e| {
                let e = e.as_array()?;
                let d = date(e.first()?)?;
                let blocks = e.get(1).and_then(Value::as_array).map(|bs| {
                    bs.iter()
                        .filter_map(|b| {
                            let b = b.as_array()?;
                            let cells = b
                                .get(1)?
                                .as_object()?
                                .iter()
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect();
                            Some((s(b.first()?), cells))
                        })
                        .collect()
                });
                Some((d, blocks))
            })
            .collect();
        Self { days }
    }

    fn day(&self, d: NaiveDate) -> Option<&Blocks> {
        self.days.iter().find(|(x, _)| *x == d).and_then(|(_, b)| b.as_ref())
    }

    fn day_mut(&mut self, d: NaiveDate) -> Option<&mut Blocks> {
        self.days
            .iter_mut()
            .find(|(x, _)| *x == d)
            .and_then(|(_, b)| b.as_mut())
    }

    fn has_block(&self, d: NaiveDate, block: &str) -> bool {
        self.day(d).is_some_and(|bs| bs.iter().any(|(b, _)| b == block))
    }

    fn cell(&self, d: NaiveDate, block: &str, metric: &str) -> Option<&Value> {
        self.day(d)?.iter().find(|(b, _)| b == block)?.1.get(metric)
    }

    /// `SaleWorkbook.read`: a number cut to a whole one, else None.
    fn value(&self, d: NaiveDate, block: &str, metric: &str) -> Option<i64> {
        match self.cell(d, block, metric)? {
            Value::Number(n) => Some(i(&Value::Number(n.clone()))),
            _ => None,
        }
    }

    fn set(&mut self, d: NaiveDate, block: &str, metric: &str, v: i64) -> Result<()> {
        let cells = self
            .day_mut(d)
            .and_then(|bs| bs.iter_mut().find(|(b, _)| b == block))
            .map(|(_, c)| c)
            .filter(|c| c.contains_key(metric))
            .ok_or_else(|| anyhow::anyhow!("no {block} {metric} cell for {d}"))?;
        cells.insert(metric.into(), Value::from(v));
        Ok(())
    }

    fn myntra_blocks(&self, days: &[NaiveDate]) -> Vec<String> {
        let set: BTreeSet<String> = days
            .iter()
            .filter_map(|d| self.day(*d))
            .flatten()
            .filter(|(b, _)| b.starts_with("MYNTRA "))
            .map(|(b, _)| b.clone())
            .collect();
        set.into_iter().collect()
    }

    /// One metric of every day and block as a grid ("DD | BLOCK" -> metric -> cell).
    fn grid(&self, metrics: &[&str]) -> Grid {
        let mut g = Grid::new();
        for (d, blocks) in &self.days {
            for (b, cells) in blocks.iter().flatten() {
                for m in metrics {
                    if let Some(v) = cells.get(*m) {
                        g.entry(format!("{d} | {b}"))
                            .or_default()
                            .insert((*m).to_string(), cell_text(v));
                    }
                }
            }
        }
        g
    }
}

/// A cell compared as Python's read sees it: a number as the whole number, a blank as null, anything else as text.
fn cell_text(v: &Value) -> Value {
    match v {
        Value::Number(_) => Value::from(i(v)),
        Value::Null => Value::Null,
        Value::String(x) if x.is_empty() => Value::from(""),
        other => Value::from(s(other)),
    }
}

/// `cell.value not in (None, "", 0)` is false: the cell may be written by an only-if-empty write.
fn empty_or_zero(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(x)) => x.is_empty(),
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::Bool(b)) => !*b,
        _ => false,
    }
}

// ------------------------------------------------------------------ RETURN

fn portal_block(portal: &str, myntra: &[String]) -> Option<String> {
    let words: Vec<String> = portal
        .trim()
        .replace(' ', "_")
        .to_uppercase()
        .split('_')
        .map(str::to_string)
        .collect();
    for block in myntra {
        let parts: Vec<&str> = block.split_whitespace().collect();
        if words.len() >= parts.len() && words[..parts.len()].iter().zip(&parts).all(|(a, b)| a == b) {
            return Some(block.clone());
        }
    }
    let word = words.first().map(String::as_str).unwrap_or_default();
    let portal_blocks = [
        ("MYNTRA", "MYNTRA"),
        ("FLIPKART", "FLIPKART"),
        ("AJIO", "AJIO B2C"),
        ("MEESHO", "MEESHO"),
        ("NYKAA", "NYKAA"),
        ("AMAZON", "AZ/FX/FBA"),
        ("SLIKK", "SLIKK"),
    ];
    let aliases = [
        ("AZ/FX/FBA", "AZ/FX/FBA"),
        ("AMAZON/FLEX/FBA", "AZ/FX/FBA"),
        ("AMAZON", "AZ/FX/FBA"),
        ("COCOBLU", "COCOBLU"),
        ("MEESHO", "MEESHO"),
        ("AJIO B2C", "AJIO B2C"),
        ("AJIO", "AJIO B2C"),
        ("FLIPKART", "FLIPKART"),
        ("FBF", "FBF"),
        ("MYNTRA", "MYNTRA"),
        ("SJIT", "SJIT"),
        ("NYKAA", "NYKAA"),
        ("SNAPDEAL", "SNAPDEAL"),
        ("TOTAL", "TOTAL"),
    ];
    portal_blocks
        .iter()
        .chain(aliases.iter())
        .find(|(k, _)| *k == word)
        .map(|(_, b)| (*b).to_string())
}

fn dmy(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, "%d-%m-%Y").ok()
}

fn is_digits(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

struct Returns {
    notes: Vec<String>,
    pending: Vec<String>,
    after: Sheet,
}

/// `returns.fill_returns` on the recorded sheet rows and the cells before.
fn returns(e: &Value) -> Result<Returns> {
    let days = dates(e.get("days"));
    let wanted: HashSet<NaiveDate> = days.iter().copied().collect();
    let mut sheet = Sheet::read(e.get("before"));
    let myntra = sheet.myntra_blocks(&days);
    let mut total: BTreeMap<(NaiveDate, String), i64> = BTreeMap::new();
    let mut blank: BTreeSet<(NaiveDate, String)> = BTreeSet::new();
    let mut unknown: Vec<(String, i64)> = Vec::new();
    for row in arr(e.get("rows")) {
        let mut row: Vec<String> = arr(Some(&row)).iter().map(|v| s(v).trim().to_string()).collect();
        row.resize(row.len().max(5), String::new());
        if row[4].to_uppercase() != "RETURN" {
            continue;
        }
        let Some(day) = dmy(&row[0]) else { continue };
        if !wanted.contains(&day) {
            continue;
        }
        let Some(block) = portal_block(&row[1], &myntra) else {
            let key = if row[1].is_empty() {
                "(blank)".to_string()
            } else {
                row[1].clone()
            };
            match unknown.iter_mut().find(|(k, _)| *k == key) {
                Some((_, n)) => *n += 1,
                None => unknown.push((key, 1)),
            }
            continue;
        };
        if is_digits(&row[2]) {
            *total.entry((day, block)).or_default() += row[2].parse::<i64>().unwrap_or(0);
        } else {
            blank.insert((day, block));
        }
    }
    let mut notes = Vec::new();
    if !blank.is_empty() {
        let parts: Vec<String> = blank
            .iter()
            .map(|(d, b)| format!("{} {b}", d.format("%d %b")))
            .collect();
        notes.push(format!(
            "RETURN left blank, COUNT not filled in the Daily OTP sheet: {}",
            parts.join(", ")
        ));
    }
    if !unknown.is_empty() {
        let parts: Vec<String> = unknown.iter().map(|(p, n)| format!("{p} x{n}")).collect();
        notes.push(format!(
            "Daily OTP sheet RETURN rows of an unknown portal (not counted): {}",
            parts.join(", ")
        ));
    }
    let mut no_block: BTreeSet<String> = BTreeSet::new();
    let mut differs = Vec::new();
    for ((day, block), value) in total.iter().filter(|(k, _)| !blank.contains(*k)) {
        if !sheet.has_block(*day, block) {
            no_block.insert(block.clone());
            continue;
        }
        if empty_or_zero(sheet.cell(*day, block, "RETURN")) {
            sheet.set(*day, block, "RETURN", *value)?;
        } else {
            let now = sheet.value(*day, block, "RETURN");
            if now != Some(*value) {
                let shown = now.map_or("None".to_string(), |v| v.to_string());
                differs.push(format!("{} {block} {shown} vs {value}", day.format("%d %b")));
            }
        }
    }
    if !no_block.is_empty() {
        notes.push(format!(
            "Daily OTP sheet RETURN of a block the sale sheet does not have: {}",
            no_block.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if !differs.is_empty() {
        notes.push(format!(
            "RETURN in the sale sheet differs from the Daily OTP sheet (kept as it is, sheet vs OTP): {}{}",
            differs.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
            if differs.len() > 8 { " ..." } else { "" }
        ));
    }
    Ok(Returns {
        notes,
        pending: blank.iter().map(|(d, b)| format!("{d} | {b}")).collect(),
        after: sheet,
    })
}

// ------------------------------------------------------------------ CANCEL

/// `erp_cancel.remark_day`: the one date in a Trans. Remarks text (dd-mm-yyyy, dd.mm.yy ...); None for none or two.
fn remark_day(text: &str) -> Option<NaiveDate> {
    let b = text.as_bytes();
    let digit = |k: usize| b.get(k).is_some_and(u8::is_ascii_digit);
    let sep = |k: usize| matches!(b.get(k), Some(b'-' | b'.' | b'/'));
    let num = |from: usize, n: usize| -> i32 { text[from..from + n].parse().unwrap_or(0) };
    let mut found: BTreeSet<NaiveDate> = BTreeSet::new();
    let mut at = 0;
    while at < b.len() {
        let mut matched = None;
        if digit(at) && (at == 0 || !digit(at - 1)) {
            // (\d{1,2})[-./](\d{1,2})[-./](\d{4}|\d{2})(?!\d), greedy with backtracking
            'm: for dl in [2, 1] {
                if !(0..dl).all(|k| digit(at + k)) || !sep(at + dl) {
                    continue;
                }
                let m0 = at + dl + 1;
                for ml in [2, 1] {
                    if !(0..ml).all(|k| digit(m0 + k)) || !sep(m0 + ml) {
                        continue;
                    }
                    let y0 = m0 + ml + 1;
                    for yl in [4, 2] {
                        if (0..yl).all(|k| digit(y0 + k)) && !digit(y0 + yl) {
                            matched = Some((num(at, dl), num(m0, ml), num(y0, yl), yl, y0 + yl));
                            break 'm;
                        }
                    }
                }
            }
        }
        match matched {
            Some((d, m, y, yl, end)) => {
                let year = y + if yl == 2 { 2000 } else { 0 };
                if let (Ok(m), Ok(d)) = (u32::try_from(m), u32::try_from(d))
                    && let Some(day) = NaiveDate::from_ymd_opt(year, m, d)
                {
                    found.insert(day);
                }
                at = end;
            }
            None => at += 1,
        }
    }
    if found.len() == 1 {
        found.into_iter().next()
    } else {
        None
    }
}

/// Python's `int(float(x or 0))`; None when Python would fail.
fn pieces(v: &Value) -> Option<i64> {
    if !truthy(v) {
        return Some(0);
    }
    let f = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(x) => x.trim().parse::<f64>().ok()?,
        Value::Bool(b) => f64::from(u8::from(*b)),
        _ => return None,
    };
    #[allow(clippy::cast_possible_truncation)]
    f.is_finite().then_some(f.trunc() as i64)
}

struct Cancels {
    notes: Vec<String>,
    after: Sheet,
}

/// `erp_cancel.fill_cancels` on the recorded ERP rows and the cells before.
fn cancels(e: &Value) -> Result<Cancels> {
    let from = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap_or_default();
    let days: Vec<NaiveDate> = dates(e.get("days")).into_iter().filter(|d| *d >= from).collect();
    let mut sheet = Sheet::read(e.get("before"));
    if days.is_empty() {
        return Ok(Cancels {
            notes: Vec::new(),
            after: sheet,
        });
    }
    let wanted: HashSet<NaiveDate> = days.iter().copied().collect();
    let myntra = sheet.myntra_blocks(&days);
    let mut total: BTreeMap<(NaiveDate, String), i64> = BTreeMap::new();
    let mut no_date: Vec<String> = Vec::new();
    let mut unknown: BTreeMap<String, i64> = BTreeMap::new();
    for r in arr(e.get("rows")) {
        let field = |k: &str| r.get(k).map(s).unwrap_or_default();
        if field("stock").trim().to_uppercase() != "CANCEL" {
            continue;
        }
        let Some(day) = remark_day(&field("remarks")) else {
            if r.get("voucher_day").and_then(date).is_some_and(|d| wanted.contains(&d)) {
                no_date.push(format!("{} '{}'", field("voucher_no"), field("remarks_shown")));
            }
            continue;
        };
        if !wanted.contains(&day) {
            continue;
        }
        let portal = field("portal").trim().to_uppercase();
        let firm = field("firm").trim().to_uppercase();
        let mut block = [
            ("MYNTRA", "MYNTRA"),
            ("FLIPKART", "FLIPKART"),
            ("AJIO", "AJIO B2C"),
            ("MEESHO", "MEESHO"),
            ("NYKAA", "NYKAA"),
            ("AMAZON", "AZ/FX/FBA"),
            ("SNAPDEAL", "SNAPDEAL"),
            ("COCOBLU", "COCOBLU"),
        ]
        .iter()
        .find(|(k, _)| *k == portal)
        .map(|(_, b)| (*b).to_string());
        if block.as_deref() == Some("MYNTRA") && !firm.is_empty() {
            let own = format!("MYNTRA {firm}");
            if myntra.contains(&own) {
                block = Some(own);
            }
        }
        let q = pieces(r.get("qty").unwrap_or(&Value::Null))
            .ok_or_else(|| anyhow::anyhow!("a quantity Python cannot read"))?;
        match block {
            None => {
                let raw = field("portal");
                *unknown
                    .entry(if raw.is_empty() { "(blank)".into() } else { raw })
                    .or_default() += q;
            }
            Some(b) => *total.entry((day, b)).or_default() += q,
        }
    }
    let mut notes = Vec::new();
    if !no_date.is_empty() {
        let set: BTreeSet<&String> = no_date.iter().collect();
        let first: Vec<&str> = set.iter().take(3).map(|x| x.as_str()).collect();
        notes.push(format!(
            "ERP cancels with no single date in Trans. Remarks (not counted): {}, e.g. {}",
            no_date.len(),
            first.join(", ")
        ));
    }
    if !unknown.is_empty() {
        let parts: Vec<String> = unknown.iter().map(|(p, n)| format!("{p} x{n}")).collect();
        notes.push(format!(
            "ERP cancels of a portal the sale sheet has no block for (not counted): {}",
            parts.join(", ")
        ));
    }
    let mut changed = Vec::new();
    for day in &days {
        let blocks: Vec<(String, bool)> = sheet
            .day(*day)
            .map(|bs| bs.iter().map(|(b, c)| (b.clone(), c.contains_key("CANCEL"))).collect())
            .unwrap_or_default();
        for (block, has_cancel) in blocks {
            if NOT_ERP.contains(&block.as_str()) || block == "TOTAL" || !has_cancel {
                continue;
            }
            let value = total.remove(&(*day, block.clone())).unwrap_or(0);
            let old = sheet.value(*day, &block, "CANCEL");
            if let Some(o) = old
                && o != 0
                && o != value
            {
                changed.push(format!("{} {block} {o} -> {value}", day.format("%d %b")));
            }
            sheet.set(*day, &block, "CANCEL", value)?;
        }
    }
    let no_block: BTreeSet<&String> = total.keys().map(|(_, b)| b).collect();
    if !no_block.is_empty() {
        notes.push(format!(
            "ERP cancels of a block the sale sheet does not have: {}",
            no_block.into_iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !changed.is_empty() {
        notes.push(format!(
            "CANCEL changed to the ERP's count (sheet -> ERP): {}{}",
            changed.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
            if changed.len() > 8 { " ..." } else { "" }
        ));
    }
    Ok(Cancels { notes, after: sheet })
}

// ------------------------------------------------------------------ zero fill

/// `SaleWorkbook.zero_fill` with the run's keep-blank rule: (cells after, how many were filled).
fn zero_fill(e: &Value) -> (Sheet, i64) {
    let mut sheet = Sheet::read(e.get("before"));
    let flag = |k: &str| e.get(k).and_then(Value::as_bool).unwrap_or(true);
    let (returns_read, cancels_read) = (flag("returns_read"), flag("cancels_read"));
    let failed: HashSet<String> = strings(e.get("failed")).into_iter().collect();
    let covered: HashSet<NaiveDate> = dates(e.get("covered")).into_iter().collect();
    let pending: HashSet<(NaiveDate, String)> = arr(e.get("pending"))
        .iter()
        .filter_map(|p| {
            let p = p.as_array()?;
            Some((date(p.first()?)?, s(p.get(1)?)))
        })
        .collect();
    let keep_blank = |d: NaiveDate, block: &str, metric: &str| -> bool {
        if metric == "RETURN" {
            return !returns_read || pending.contains(&(d, block.to_string()));
        }
        if metric == "CANCEL" && !NOT_ERP.contains(&block) {
            return !cancels_read;
        }
        failed.contains(block) || (block == "SJIT" && !covered.contains(&d))
    };
    let mut filled = 0;
    for d in dates(e.get("days")) {
        let Some(blocks) = sheet.day_mut(d) else { continue };
        for (block, cells) in blocks.iter_mut() {
            if block == "TOTAL" {
                continue;
            }
            for m in METRICS {
                let Some(v) = cells.get_mut(m) else { continue };
                if keep_blank(d, block, m) {
                    continue;
                }
                if matches!(v, Value::Null) || v.as_str() == Some("") {
                    *v = Value::from(0);
                    filled += 1;
                }
            }
        }
    }
    (sheet, filled)
}

// ------------------------------------------------------------------ Telegram

/// Python's `str.title()`.
fn title(text: &str) -> String {
    let mut out = String::new();
    let mut cased = false;
    for c in text.chars() {
        if c.is_lowercase() || c.is_uppercase() {
            if cased {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            cased = true;
        } else {
            out.push(c);
            cased = false;
        }
    }
    out
}

fn short(block: &str) -> String {
    match block {
        "AZ/FX/FBA" => "Amazon".into(),
        "COCOBLU" => "Cocoblu".into(),
        "AJIO B2C" => "Ajio".into(),
        "FBF" => "FBF".into(),
        "SJIT" => "SJIT".into(),
        "LIMEROAD" => "LimeRoad".into(),
        other => title(other),
    }
}

/// `pipeline.in_order`: the report's order, a Myntra account's own block right after MYNTRA, other new ones last.
fn in_order(blocks: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let new: Vec<&String> = blocks
        .iter()
        .filter(|b| seen.insert(b.as_str()) && !REPORT_ORDER.contains(&b.as_str()))
        .collect();
    let at = REPORT_ORDER.iter().position(|b| *b == "MYNTRA").unwrap_or(0) + 1;
    let mut out: Vec<String> = REPORT_ORDER[..at].iter().map(|b| (*b).to_string()).collect();
    out.extend(new.iter().filter(|b| b.starts_with("MYNTRA ")).map(|b| (*b).clone()));
    out.extend(REPORT_ORDER[at..].iter().map(|b| (*b).to_string()));
    out.extend(new.iter().filter(|b| !b.starts_with("MYNTRA ")).map(|b| (*b).clone()));
    out
}

type Line = (String, Option<i64>, Option<i64>);

/// `pipeline._sale_table`.
fn sale_table(rows: &[Line], partial: &[(String, Vec<NaiveDate>)]) -> String {
    let partial: Vec<&(String, Vec<NaiveDate>)> = partial.iter().filter(|(_, d)| !d.is_empty()).collect();
    let in_partial = |n: &str| partial.iter().any(|(p, _)| p == n);
    let cell = |v: Option<i64>| v.map_or("-".to_string(), |x| x.to_string());
    let mut lines = vec![format!("{:<11}{:>6}{:>6}", "Channel", "Gross", "Cncl")];
    for (name, g, c) in rows {
        let star = if in_partial(name) { "*" } else { "" };
        lines.push(format!(
            "{:<11}{:>6}{:>6}",
            head(name, 11),
            format!("{}{star}", cell(*g)),
            cell(*c)
        ));
    }
    let unknown: Vec<&str> = rows
        .iter()
        .filter(|(_, g, _)| g.is_none())
        .map(|(n, _, _)| n.as_str())
        .collect();
    let total: i64 = rows.iter().filter_map(|(_, g, _)| *g).sum();
    let label = if unknown.is_empty() && partial.is_empty() {
        "Total"
    } else {
        "Total*"
    };
    lines.push(format!("{label:<11}{total:>6}"));
    let mut out = format!("<pre>{}</pre>", esc(&lines.join("\n")));
    if !unknown.is_empty() {
        out += &format!("\n{}", esc(&format!("* without {} (not known)", unknown.join(", "))));
    }
    if !partial.is_empty() {
        let parts: Vec<String> = partial
            .iter()
            .map(|(n, ds)| {
                let ds: Vec<String> = ds.iter().map(|d| d.format("%d %b").to_string()).collect();
                format!("{n} {}", ds.join(", "))
            })
            .collect();
        out += &format!("\n{}", esc(&format!("* not known, left out: {}", parts.join("; "))));
    }
    out
}

/// `pipeline.telegram_report` from the report month's recorded cells.
fn telegram_report(e: &Value) -> String {
    let day = e.get("day").and_then(date).unwrap_or_default();
    let layout = strings(e.get("blocks"));
    let mut cells: HashMap<(String, String), Vec<(NaiveDate, Value)>> = HashMap::new();
    for b in arr(e.get("cells")) {
        let Some(b) = b.as_array() else { continue };
        let (Some(name), Some(Value::Object(ms))) = (b.first().map(s), b.get(1)) else {
            continue;
        };
        for (m, list) in ms {
            let list = arr(Some(list))
                .iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    Some((date(p.first()?)?, p.get(1).cloned().unwrap_or(Value::Null)))
                })
                .collect();
            cells.insert((name.clone(), m.clone()), list);
        }
    }
    let read = |b: &str, m: &str| -> Option<i64> {
        let v = cells
            .get(&(b.to_string(), m.to_string()))?
            .iter()
            .find(|(d, _)| *d == day)?
            .1
            .clone();
        matches!(v, Value::Number(_)).then(|| i(&v))
    };
    let month_sum = |b: &str| -> (i64, Vec<NaiveDate>) {
        let Some(list) = cells.get(&(b.to_string(), "GROSS".to_string())) else {
            return (0, Vec::new());
        };
        let mut sorted = list.clone();
        sorted.sort_by_key(|(d, _)| *d);
        let (mut total, mut missing) = (0, Vec::new());
        for (d, v) in sorted.into_iter().filter(|(d, _)| *d <= day) {
            match v {
                Value::Number(_) => total += i(&v),
                _ => missing.push(d),
            }
        }
        (total, missing)
    };
    let shown: Vec<String> = layout
        .iter()
        .filter(|b| *b != "TOTAL" && *b != "SNAPDEAL")
        .cloned()
        .collect();
    let order: Vec<String> = in_order(&shown).into_iter().filter(|b| layout.contains(b)).collect();
    let rows: Vec<Line> = order
        .iter()
        .map(|b| (short(b), read(b, "GROSS"), read(b, "CANCEL")))
        .collect();
    let month: Vec<(String, (i64, Vec<NaiveDate>))> = order.iter().map(|b| (short(b), month_sum(b))).collect();
    let mrows: Vec<Line> = month.iter().map(|(n, (t, _))| (n.clone(), Some(*t), None)).collect();
    let mut partial: Vec<(String, Vec<NaiveDate>)> = Vec::new();
    for (n, (_, miss)) in month {
        match partial.iter_mut().find(|(p, _)| *p == n) {
            Some(slot) => slot.1 = miss,
            None => partial.push((n, miss)),
        }
    }
    let mut out = vec![
        format!("📈 <b>Daily Sale · {}</b>", day.format("%d %b %Y")),
        String::new(),
        format!("<b>📅 {}</b>", day.format("%d %b")),
        sale_table(&rows, &[]),
        String::new(),
        format!("<b>🗓 {} 1-{}</b>", day.format("%B"), day.day()),
        sale_table(&mrows, &partial),
    ];
    let notes = strings(e.get("notes"));
    if !notes.is_empty() {
        out.push(String::new());
        out.push("⚠️ <b>Notes</b>".into());
        out.extend(notes.iter().map(|n| format!("• {}", esc(n))));
    }
    out.join("\n")
}

// ------------------------------------------------------------------ compare

fn notes_of(v: Option<&Value>) -> Vec<String> {
    strings(v)
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("sale");
    if let Some(e) = b.get("oms") {
        let o = oms(e);
        let py_gross: Vec<String> = arr(e.get("gross"))
            .iter()
            .filter_map(|x| {
                let x = x.as_array()?;
                Some(format!("{} | {} | {}", date(x.first()?)?, s(x.get(1)?), i(x.get(2)?)))
            })
            .collect();
        r.list(
            "OMSGuru units per day and block",
            &py_gross,
            &day_block_lines(&o.gross),
            false,
        );
        let unmapped = Value::Array(o.unmapped.iter().map(|(k, n)| json!([k, n])).collect());
        r.value(
            "OMSGuru channels not mapped",
            e.get("unmapped").unwrap_or(&Value::Null),
            &unmapped,
        );
        r.list("OMSGuru report blocks", &strings(e.get("blocks")), &o.blocks, true);
        if let Some(w) = b.get("oms_written") {
            let cocoblu: HashSet<NaiveDate> = dates(w.get("cocoblu")).into_iter().collect();
            let days = dates(e.get("days"));
            r.value(
                "GROSS written",
                w.get("written").unwrap_or(&Value::Null),
                &oms_written(&o, &days, &cocoblu),
            );
        }
    }
    if let Some(e) = b.get("sjit") {
        let (gross, cancel, covered) = sjit(e);
        let show = |c: &Counts| -> Vec<String> { c.iter().map(|(d, n)| format!("{d} | {n}")).collect() };
        let tag = |v: Vec<String>| -> Vec<String> { v.into_iter().map(|x| format!("cancel {x}")).collect() };
        let py = [day_counts(e.get("gross")), tag(day_counts(e.get("cancel")))].concat();
        let rs = [show(&gross), tag(show(&cancel))].concat();
        r.list("SJIT units per day", &py, &rs, false);
        let py_cov: Vec<String> = dates(e.get("covered")).iter().map(ToString::to_string).collect();
        let rs_cov: Vec<String> = covered.iter().map(ToString::to_string).collect();
        r.list("SJIT days held in full", &py_cov, &rs_cov, false);
    }
    if let Some(e) = b
        .get("returns")
        .filter(|e| e.get("before").is_some_and(|v| !v.is_null()))
    {
        let py_after = Sheet::read(e.get("after"));
        match returns(e) {
            Ok(got) => {
                r.grid(
                    "RETURN cells",
                    &py_after.grid(&["RETURN"]),
                    &got.after.grid(&["RETURN"]),
                );
                let py_pending: Vec<String> = arr(e.get("pending"))
                    .iter()
                    .filter_map(|p| {
                        let p = p.as_array()?;
                        Some(format!("{} | {}", date(p.first()?)?, s(p.get(1)?)))
                    })
                    .collect();
                let notes = [got.notes, got.pending.iter().map(|p| format!("pending {p}")).collect()].concat();
                let py_notes = [
                    notes_of(e.get("notes")),
                    py_pending.iter().map(|p| format!("pending {p}")).collect(),
                ]
                .concat();
                r.list("RETURN notes and pending cells", &py_notes, &notes, true);
            }
            Err(err) => r.add("RETURN cells", false, format!("rust failed: {err}"), Value::Null),
        }
    }
    if let Some(e) = b
        .get("cancels")
        .filter(|e| e.get("before").is_some_and(|v| !v.is_null()))
    {
        let py_after = Sheet::read(e.get("after"));
        match cancels(e) {
            Ok(got) => {
                r.grid(
                    "CANCEL cells",
                    &py_after.grid(&["CANCEL"]),
                    &got.after.grid(&["CANCEL"]),
                );
                r.list("CANCEL notes", &notes_of(e.get("notes")), &got.notes, true);
            }
            Err(err) => r.add("CANCEL cells", false, format!("rust failed: {err}"), Value::Null),
        }
    }
    if let Some(e) = b.get("zero").filter(|e| e.get("before").is_some_and(|v| !v.is_null())) {
        let (after, filled) = zero_fill(e);
        let py_after = Sheet::read(e.get("after"));
        let mut py = py_after.grid(&METRICS);
        let mut rs = after.grid(&METRICS);
        py.entry("cells filled with 0".into())
            .or_default()
            .insert("count".into(), e.get("zeros").cloned().unwrap_or(Value::Null));
        rs.entry("cells filled with 0".into())
            .or_default()
            .insert("count".into(), Value::from(filled));
        r.grid("zero fill", &py, &rs);
    }
    if let Some(e) = b.get("report") {
        r.text(
            "Telegram report",
            &s(e.get("text").unwrap_or(&Value::Null)),
            &telegram_report(e),
        );
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_blocks_as_python() {
        assert_eq!(block_for("Bindal - Myntra PPMP").as_deref(), Some("MYNTRA"));
        assert_eq!(block_for("Myntra   Exim").as_deref(), Some("MYNTRA EXIM"));
        assert_eq!(block_for("Cocoblu Amazon").as_deref(), Some("COCOBLU"));
        assert_eq!(block_for("Snapdeal").as_deref(), Some(IGNORE));
        assert_eq!(block_for("x - total").as_deref(), Some("OMS TOTAL"));
        assert_eq!(block_for("  -  ").as_deref(), None);
        assert_eq!(block_for("Slikk").as_deref(), Some("SLIKK"));
    }

    #[test]
    fn remark_dates_as_python() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd);
        assert_eq!(remark_day("CANCLE 06-12-2026 NEW BARCODE"), d(2026, 12, 6));
        assert_eq!(remark_day("CANCEL 6.12.26"), d(2026, 12, 6));
        assert_eq!(remark_day("CANCEL 13-08-2026 AND 14-08-26"), None);
        assert_eq!(remark_day("CANCEL 13-08-2026 13/8/2026"), d(2026, 8, 13));
        assert_eq!(remark_day("123-4-2026"), None);
        assert_eq!(remark_day("06-12-202"), None);
        assert_eq!(remark_day("31-02-2026"), None);
        assert_eq!(remark_day("no date"), None);
    }

    #[test]
    fn title_as_python() {
        assert_eq!(title("AJIO B2C"), "Ajio B2C");
        assert_eq!(title("MYNTRA EXIM"), "Myntra Exim");
        assert_eq!(title("AZ/FX/FBA"), "Az/Fx/Fba");
        assert_eq!(short("SLIKK"), "Slikk");
    }

    #[test]
    fn data_through_as_python() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok();
        let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap_or_default();
        assert_eq!(
            data_through(t("2026-12-11 21:00:00"), today),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(
            data_through(t("2026-12-11 03:28:00"), today),
            NaiveDate::from_ymd_opt(2026, 12, 10)
        );
        assert_eq!(
            data_through(t("2026-12-12 09:00:00"), today),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(data_through(None, today), None);
    }
}
