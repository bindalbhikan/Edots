//! The Flipkart Final TP update (`src/ultron/workings/flipkart_price/pipeline.py`) replayed from what a Python run
//! recorded: the Final TP file, Seller Hub's active listings, every answer Flipkart's calculator gave and every
//! settlement update's answer. The rules match listings to their TP, take this part's share, plan each step (the
//! +20% / -30% limits, two increases a day, the reverse calculator, the forward search and the nearby tries in a
//! fee-slab gap, the Rs 109 floor, the 90% discount limit), read a refused update (a listing's own limit, "2 times a
//! day"), and write the Steps and Listings sheets and the Telegram message. The shadow asks Flipkart nothing and
//! changes no price: each calculator call and update is answered from the recording, and the calls themselves are
//! compared with the ones Python made.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;
use ultron_workings::ajio_tat::bundle::{Bundle, text as py_str};

use crate::compare::{Grid, Report, loose_eq, show, table_grid};
use crate::flipkart_listing::truthy;
use crate::py;

pub const UP: f64 = 0.20;
pub const DOWN: f64 = 0.2968;
pub const UP_10: f64 = 0.0968;
pub const UPS_A_DAY: i64 = 2;
pub const MIN_SP: i64 = 109;
pub const MAX_DISCOUNT: f64 = 0.90;
pub const GAP: i64 = 15;
pub const NEAR: i64 = 2;

static TWICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)2 times (a|per) day").expect("valid regex"));
static LIMIT_UP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)revise your settlement upto (\d+)%").expect("valid regex"));
static LIMIT_DOWN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)reduce the Bank Settlement Value by a maximum of (\d+)%").expect("valid regex"));

pub const SUMMARY: [&str; 11] = [
    "FSN",
    "SKU",
    "Vertical",
    "MRP",
    "Final TP",
    "Settlement start",
    "Price start",
    "Settlement now",
    "Price now",
    "Steps",
    "Status",
];

fn floor_i(x: f64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    {
        x.floor() as i64
    }
}

fn ceil_i(x: f64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    {
        x.ceil() as i64
    }
}

#[allow(clippy::cast_precision_loss)]
fn f(x: i64) -> f64 {
    x as f64
}

/// Python's `int(v)`: a number toward zero, a text of a whole number; anything else none.
pub fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64().filter(|x| x.is_finite()).map(|x| {
                #[allow(clippy::cast_possible_truncation)]
                {
                    x.trunc() as i64
                }
            })
        }),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// Python's `zlib.crc32` of a text (the IEEE CRC-32).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The settlement of the next step from current toward target, inside Flipkart's limits.
pub fn next_settlement(current: i64, target: i64, up: f64, down: f64) -> i64 {
    if target > current {
        target.min(floor_i(f(current) * (1.0 + up)))
    } else {
        target.max(ceil_i(f(current) * (1.0 - down)))
    }
}

/// ("up" | "down", fraction) when Flipkart refused a step for its size.
pub fn limit_in(why: &str) -> Option<(bool, f64)> {
    let pct = |c: regex::Captures| {
        c.get(1)
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .map(|n| f(n) / 100.0)
    };
    if let Some(c) = LIMIT_UP.captures(why) {
        return pct(c).map(|x| (true, x));
    }
    LIMIT_DOWN.captures(why).and_then(pct).map(|x| (false, x))
}

/// Settlements to try, nearest first, when the next one has no price (a fee-slab gap).
pub fn gap_tries(current: i64, nxt: i64, target: i64, up: f64, down: f64) -> Vec<i64> {
    let hi = if target > current {
        floor_i(f(current) * (1.0 + up))
    } else {
        current - 1
    };
    let lo_step = if target > current {
        current + 1
    } else {
        ceil_i(f(current) * (1.0 - down))
    };
    let mut out = Vec::new();
    if nxt == target {
        for k in 1..=NEAR {
            for v in [target + k, target - k] {
                if lo_step.max(target - NEAR) <= v && v <= hi {
                    out.push(v);
                }
            }
        }
    }
    let lo = target.max(lo_step);
    for k in 1..=GAP {
        for v in [nxt + k, nxt - k] {
            if lo <= v && v <= hi && !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

/// One listing to change, as the Python run's dict.
#[derive(Debug, Clone)]
pub struct Item {
    pub fsn: String,
    pub sku: Value,
    pub listing_id: String,
    pub vertical: Value,
    pub mrp: f64,
    pub esp: i64,
    pub ssp: i64,
    pub start_esp: i64,
    pub start_ssp: i64,
    pub tp: i64,
    pub ups: i64,
    pub steps: i64,
    pub up: f64,
    pub down: f64,
    pub next: i64,
    pub stop: Option<String>,
    pub done: Option<String>,
    pub gap_note: Option<String>,
    pub sp: i64,
    pub new_esp: i64,
    pub tries: Vec<i64>,
}

/// The step's limits from the current settlement: (lowest, highest) settlement Flipkart takes.
fn step_bounds(it: &Item) -> (i64, i64) {
    if it.tp > it.esp {
        (it.esp + 1, floor_i(f(it.esp) * (1.0 + it.up)))
    } else {
        (ceil_i(f(it.esp) * (1.0 - it.down)), it.esp - 1)
    }
}

/// (SP, settlement) from the forward search: on the last step the settlement nearest the TP within NEAR rupees, on
/// a middle step the one nearest the step's target inside the step limits.
pub fn pick(it: &Item, prices: &BTreeMap<i64, i64>) -> Option<(i64, i64)> {
    let (lo, hi) = step_bounds(it);
    let last = it.next == it.tp;
    prices
        .iter()
        .filter(|&(_, &sv)| lo <= sv && sv <= hi && (!last || (sv - it.tp).abs() <= NEAR))
        .map(|(&sp, &sv)| (sp, sv))
        .min_by_key(|&(sp, sv)| ((sv - it.next).abs(), sv < it.next, sp))
}

/// Where the run's calculator answers and settlement updates come from: Flipkart itself (the whole Rust run) or a
/// Python run's recording ([`Tape`]: the shadow and a rehearsal).
pub trait Answers {
    /// The calculator's answers by listing id for these rows (Python `client.calculator(rows, tier)`); an error stops
    /// the run, as in Python.
    fn calculator(&mut self, rows: Vec<Value>) -> Result<HashMap<String, Value>>;
    /// A settlement update's answer and its text (Python `str(ans)[:200]`) for [sku, fsn, mrp, price, settlement]; a
    /// failed call answers a failure with its reason, as Python's `except` makes it.
    fn update(&mut self, asked: Value) -> (Value, String);
}

/// The recorded run, answering calls in the order Python made them.
pub struct Tape {
    calls: Vec<(Value, Map<String, Value>)>,
    by_ask: HashMap<String, Value>,
    at: usize,
    updates: HashMap<String, VecDeque<Value>>,
    /// The calls the replay made, as Python's call lists.
    pub asked: Vec<Value>,
    /// The updates the replay sent: [sku, fsn, mrp, price, settlement].
    pub sent: Vec<Value>,
    /// Each update's recorded entry as the Python run kept it ({"answer", "repr"} or {"error"}).
    pub answered: Vec<Value>,
}

fn ask_key(row: &Value) -> String {
    let lid = row.get("listing_id").map(show).unwrap_or_default();
    match row.get("type").and_then(Value::as_str) {
        Some("reverse") => format!(
            "rev|{lid}|{}",
            row.get("settlement_value").map(show).unwrap_or_default()
        ),
        _ => format!("fwd|{lid}|{}", row.get("selling_price").map(show).unwrap_or_default()),
    }
}

impl Tape {
    pub fn new(v: &Map<String, Value>) -> Self {
        let mut calls = Vec::new();
        let mut by_ask = HashMap::new();
        for c in v.get("calls").and_then(Value::as_array).into_iter().flatten() {
            let rows = c.get(0).cloned().unwrap_or(Value::Array(Vec::new()));
            let ans = c.get(1).and_then(Value::as_object).cloned().unwrap_or_default();
            for row in rows.as_array().into_iter().flatten() {
                let lid = row.get("listing_id").map(show).unwrap_or_default();
                by_ask
                    .entry(ask_key(row))
                    .or_insert_with(|| ans.get(&lid).cloned().unwrap_or(Value::Null));
            }
            calls.push((rows, ans));
        }
        let mut updates: HashMap<String, VecDeque<Value>> = HashMap::new();
        for u in v.get("updates").and_then(Value::as_array).into_iter().flatten() {
            let key = u.get(0).map(Value::to_string).unwrap_or_default();
            updates
                .entry(key)
                .or_default()
                .push_back(u.get(1).cloned().unwrap_or(Value::Null));
        }
        Self {
            calls,
            by_ask,
            at: 0,
            updates,
            asked: Vec::new(),
            sent: Vec::new(),
            answered: Vec::new(),
        }
    }
}

impl Answers for Tape {
    /// The calculator's answers by listing id (the recorded call when the replay asks the same, else each row's
    /// recorded answer wherever Python asked it).
    fn calculator(&mut self, rows: Vec<Value>) -> Result<HashMap<String, Value>> {
        let rows = Value::Array(rows);
        let mut out = HashMap::new();
        if let Some((prow, pans)) = self.calls.get(self.at)
            && loose_eq(prow, &rows)
        {
            for (k, v) in pans {
                out.insert(k.clone(), v.clone());
            }
        } else {
            for row in rows.as_array().into_iter().flatten() {
                let lid = row.get("listing_id").map(show).unwrap_or_default();
                out.insert(lid, self.by_ask.get(&ask_key(row)).cloned().unwrap_or(Value::Null));
            }
        }
        self.at += 1;
        self.asked.push(rows);
        Ok(out)
    }

    /// A settlement update's answer as the Python run saw it, and its text (Python `str(ans)[:200]`); an update
    /// Python never sent answers a failure.
    fn update(&mut self, asked: Value) -> (Value, String) {
        let key = asked.to_string();
        self.sent.push(asked);
        let got = self.updates.get_mut(&key).and_then(VecDeque::pop_front);
        self.answered.push(
            got.clone()
                .unwrap_or_else(|| json!({"error": "no such update in the Python run"})),
        );
        match got {
            Some(g) if g.get("error").is_some() => {
                let msg = g.get("error").map(show).unwrap_or_default();
                (
                    json!({"status": "FAILURE", "errors": [{"description": msg}]}),
                    String::new(),
                )
            }
            Some(g) => (
                g.get("answer").cloned().unwrap_or(Value::Null),
                g.get("repr").map(show).unwrap_or_default(),
            ),
            None => (
                json!({"status": "FAILURE", "errors": [{"description": "no such update in the Python run"}]}),
                String::new(),
            ),
        }
    }
}

fn ans_of(map: &HashMap<String, Value>, lid: &str) -> Value {
    map.get(lid).cloned().unwrap_or(Value::Null)
}

/// Python `{settlement_value} is not None`, as `int(...)`.
fn settlement_of(a: &Value) -> Option<Option<i64>> {
    match a.get("settlement_value") {
        None | Some(Value::Null) => None,
        Some(v) => Some(py_int(v)),
    }
}

/// {item index: {SP: settlement}} around the price whose settlement crosses the item's next settlement.
fn forward_search<A: Answers + ?Sized>(
    tape: &mut A,
    items: &[Item],
    idx: &[usize],
) -> Result<HashMap<usize, BTreeMap<i64, i64>>> {
    let mut seen: HashMap<usize, BTreeMap<i64, i64>> = idx.iter().map(|&i| (i, BTreeMap::new())).collect();
    if idx.is_empty() {
        return Ok(seen);
    }
    let mut lo: HashMap<usize, i64> = idx.iter().map(|&i| (i, MIN_SP)).collect();
    let mut hi: HashMap<usize, i64> = idx
        .iter()
        .map(|&i| {
            #[allow(clippy::cast_possible_truncation)]
            let m = items[i].mrp.trunc() as i64;
            (i, (MIN_SP + 1).max(m))
        })
        .collect();
    let price = |tape: &mut A, seen: &mut HashMap<usize, BTreeMap<i64, i64>>, todo: Vec<(usize, i64)>| -> Result<()> {
        let todo: Vec<(usize, i64)> = todo.into_iter().filter(|(i, sp)| !seen[i].contains_key(sp)).collect();
        if todo.is_empty() {
            return Ok(());
        }
        let rows = todo
            .iter()
            .map(|&(i, sp)| json!({"listing_id": items[i].listing_id, "selling_price": sp}))
            .collect();
        let ans = tape.calculator(rows)?;
        for (i, sp) in todo {
            // Python's int() of a text that is no number stops the run; the shadow takes it as no answer
            if let Some(Some(sv)) = settlement_of(&ans_of(&ans, &items[i].listing_id))
                && let Some(m) = seen.get_mut(&i)
            {
                m.insert(sp, sv);
            }
        }
        Ok(())
    };
    for _ in 0..14 {
        let live: Vec<usize> = idx.iter().copied().filter(|i| hi[i] - lo[i] > 1).collect();
        if live.is_empty() {
            break;
        }
        price(
            tape,
            &mut seen,
            live.iter().map(|&i| (i, py::floor_div(lo[&i] + hi[&i], 2))).collect(),
        )?;
        for i in live {
            let m = py::floor_div(lo[&i] + hi[&i], 2);
            match seen[&i].get(&m) {
                None => {
                    let l = lo[&i];
                    hi.insert(i, l);
                }
                Some(&sv) if sv < items[i].next => {
                    lo.insert(i, m);
                }
                Some(_) => {
                    hi.insert(i, m);
                }
            }
        }
    }
    let mut todo = Vec::new();
    for &i in idx {
        for sp in (lo[&i] - 2)..(hi[&i] + 3) {
            if sp >= MIN_SP {
                todo.push((i, sp));
            }
        }
    }
    price(tape, &mut seen, todo)?;
    Ok(seen)
}

fn has_price(rev: &HashMap<String, Value>, lid: &str) -> bool {
    rev.get(lid).and_then(|a| a.get("selling_price")).is_some_and(truthy)
}

/// Each item's next step: esp, sp, or a stop reason (Python `plan_step`).
pub fn plan_step<A: Answers + ?Sized>(tape: &mut A, items: &mut [Item], step: &[usize]) -> Result<()> {
    let rows = step
        .iter()
        .map(|&i| json!({"listing_id": items[i].listing_id, "type": "reverse", "settlement_value": items[i].next}))
        .collect();
    let mut rev = tape.calculator(rows)?;
    let missing: Vec<usize> = step
        .iter()
        .copied()
        .filter(|&i| !has_price(&rev, &items[i].listing_id))
        .collect();
    let found = forward_search(tape, items, &missing)?;
    for &i in &missing {
        let empty = BTreeMap::new();
        if let Some((sp, sv)) = pick(&items[i], found.get(&i).unwrap_or(&empty)) {
            let it = &mut items[i];
            rev.insert(
                it.listing_id.clone(),
                json!({"selling_price": sp, "settlement_status": null}),
            );
            if sv != it.next {
                let tail = if it.next == it.tp {
                    format!(" (Rs {:+} from TP)", sv - it.tp)
                } else {
                    String::new()
                };
                it.gap_note = Some(format!(
                    "settlement {} not reachable (fee slab gap): {sv} set{tail}",
                    it.next
                ));
            }
            it.next = sv;
        }
    }
    for &i in step {
        let it = &mut items[i];
        it.tries = gap_tries(it.esp, it.next, it.tp, it.up, it.down);
    }
    for k in 0..(2 * GAP) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ku = k as usize;
        let gap: Vec<usize> = step
            .iter()
            .copied()
            .filter(|&i| !has_price(&rev, &items[i].listing_id) && ku < items[i].tries.len())
            .collect();
        if gap.is_empty() {
            break;
        }
        let rows = gap
            .iter()
            .map(|&i| json!({"listing_id": items[i].listing_id, "type": "reverse", "settlement_value": items[i].tries[ku]}))
            .collect();
        let more = tape.calculator(rows)?;
        for i in gap {
            let it = &mut items[i];
            let ans = ans_of(&more, &it.listing_id);
            if ans.get("selling_price").is_some_and(truthy) {
                rev.insert(it.listing_id.clone(), ans);
                it.gap_note = Some(format!(
                    "settlement {} not reachable (fee slab gap): {} set",
                    it.next, it.tries[ku]
                ));
                it.next = it.tries[ku];
            }
        }
    }
    let mut floor_fwd = Vec::new();
    for &i in step {
        let it = &mut items[i];
        let ans = ans_of(&rev, &it.listing_id);
        let sp = ans.get("selling_price").cloned().unwrap_or(Value::Null);
        if !truthy(&sp) {
            let d = it.esp - it.tp;
            it.stop = Some(if d.abs() <= NEAR {
                format!(
                    "at {}, Rs {d:+} from TP {}: no closer settlement exists (fee slab gap)",
                    it.esp, it.tp
                )
            } else {
                format!("no price for settlement {} or near it (fee slab gap)", it.next)
            });
            continue;
        }
        it.sp = py_int(&sp).unwrap_or(0);
        it.new_esp = it.next;
        let status = ans.get("settlement_status").cloned().unwrap_or(Value::Null);
        if !(status.is_null() || status.as_str() == Some("SETTLEMENT_VALUE_ACHIEVED")) {
            it.stop = Some(format!(
                "calculator: {} for settlement {}",
                py_str(&status).unwrap_or_default(),
                it.next
            ));
            continue;
        }
        if it.sp < MIN_SP && MIN_SP < it.ssp {
            it.sp = MIN_SP;
            floor_fwd.push(i);
        }
        let min_sp = ceil_i(it.mrp * (1.0 - MAX_DISCOUNT));
        if it.sp < min_sp {
            it.stop = Some(format!(
                "price {} under 10% of MRP {:.0} (90% discount limit): TP too low for this MRP",
                it.sp, it.mrp
            ));
        }
    }
    if !floor_fwd.is_empty() {
        let rows = floor_fwd
            .iter()
            .map(|&i| json!({"listing_id": items[i].listing_id, "selling_price": MIN_SP}))
            .collect();
        let fwd = tape.calculator(rows)?;
        for i in floor_fwd {
            let it = &mut items[i];
            match settlement_of(&ans_of(&fwd, &it.listing_id)) {
                None => it.stop = Some(format!("calculator gave no settlement at Rs {MIN_SP}")),
                Some(sv) => it.new_esp = sv.unwrap_or(0),
            }
        }
    }
    Ok(())
}

/// Why a listing is still not at its TP, in words (Python `why`).
pub fn why(status: &str) -> String {
    let low = status.to_lowercase();
    if low.contains("increase") && (status.contains("2 times") || status.contains("today")) {
        "2 increases done today: continues next run".into()
    } else if status.contains("fee slab gap") {
        "TP falls in a fee-slab gap (no exact price)".into()
    } else if status.contains("discount") {
        "TP too low for the MRP (over 90% discount)".into()
    } else if status.contains("dry run") {
        "dry run".into()
    } else {
        py::head(&status.replace("refused: ", "Flipkart refused: "), 80)
    }
}

/// What the replay made.
pub struct Out {
    pub matched: i64,
    pub not_live: Vec<String>,
    pub todo: Vec<Item>,
    pub steps: Vec<Vec<(String, Value)>>,
    pub summary: Vec<Vec<Value>>,
    pub text: String,
}

type Row = Vec<(String, Value)>;

fn set(row: &mut Row, key: &str, value: Value) {
    if let Some(slot) = row.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value;
    } else {
        row.push((key.into(), value));
    }
}

/// The run replayed (Python `run` and `report`).
pub fn rebuild<A: Answers + ?Sized>(v: &Value, master: Option<&Value>, tape: &mut A) -> Result<Out> {
    let meta = v.get("meta").context("no meta in the recording")?;
    let dry = meta.get("dry_run").is_some_and(truthy);
    let part = meta.get("part").and_then(py_int).unwrap_or(1);
    let parts = meta.get("parts").and_then(py_int).unwrap_or(1);
    let limit = v.get("limit").and_then(py_int).unwrap_or(0);
    let max_steps = v.get("max_steps").and_then(py_int).unwrap_or(6);

    let mut by_fsn: HashMap<String, Vec<&Value>> = HashMap::new();
    for x in v.get("listings").and_then(Value::as_array).into_iter().flatten() {
        let pid = x.get("product_id").cloned().unwrap_or(Value::Null);
        let fsn = if truthy(&pid) {
            py_str(&pid).unwrap_or_default().to_uppercase()
        } else {
            String::new()
        };
        by_fsn.entry(fsn).or_default().push(x);
    }
    let mut log_rows: Vec<Row> = Vec::new();
    let (mut todo, mut matched, mut not_live) = (Vec::new(), 0i64, Vec::new());
    for t in v.get("targets").and_then(Value::as_array).into_iter().flatten() {
        let fsn = t.get(0).map(show).unwrap_or_default();
        let tp = t.get(1).and_then(py_int).unwrap_or(0);
        let Some(rows) = by_fsn.get(&fsn) else {
            not_live.push(fsn);
            continue;
        };
        for x in rows {
            let g = |k: &str| x.get(k).cloned().unwrap_or(Value::Null);
            let (esp, ssp, mrp) = (g("esp"), g("ssp"), g("mrp"));
            if esp.is_null() || ssp.is_null() || !truthy(&mrp) {
                log_rows.push(vec![
                    ("FSN".into(), json!(fsn)),
                    ("SKU".into(), g("sku_id")),
                    ("Final TP".into(), json!(tp)),
                    ("Result".into(), json!("no price on Flipkart")),
                ]);
                continue;
            }
            let (esp, ssp) = (py_int(&esp).unwrap_or(0), py_int(&ssp).unwrap_or(0));
            if esp == tp {
                matched += 1;
                continue;
            }
            todo.push(Item {
                fsn: fsn.clone(),
                sku: g("sku_id"),
                listing_id: show(&g("listing_id")),
                vertical: g("vertical"),
                mrp: py::num(&mrp).unwrap_or(0.0),
                esp,
                ssp,
                start_esp: esp,
                start_ssp: ssp,
                tp,
                ups: 0,
                steps: 0,
                up: UP,
                down: DOWN,
                next: 0,
                stop: None,
                done: None,
                gap_note: None,
                sp: 0,
                new_esp: 0,
                tries: Vec::new(),
            });
        }
    }
    if parts > 1 {
        todo.retain(|it| i64::from(crc32(it.listing_id.as_bytes())) % parts == part - 1);
    }
    if limit > 0 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = limit as usize;
        todo.truncate(n);
    }

    let mut active: Vec<usize> = (0..todo.len()).filter(|&i| todo[i].done.is_none()).collect();
    for _ in 0..max_steps.max(0) {
        let mut step = Vec::new();
        for &i in &active {
            let it = &mut todo[i];
            if it.esp == it.tp {
                it.done = Some("at TP".into());
            } else if it.tp > it.esp && it.ups >= UPS_A_DAY {
                it.done = Some("2 increases made today: rest on the next run".into());
            } else {
                it.next = next_settlement(it.esp, it.tp, it.up, it.down);
                it.stop = None;
                step.push(i);
            }
        }
        if step.is_empty() {
            break;
        }
        plan_step(tape, &mut todo, &step)?;
        for &i in &step {
            let it = &mut todo[i];
            let mut row: Row = vec![
                ("FSN".into(), json!(it.fsn)),
                ("SKU".into(), it.sku.clone()),
                ("Vertical".into(), it.vertical.clone()),
                ("MRP".into(), json!(it.mrp)),
                ("Final TP".into(), json!(it.tp)),
                ("Settlement before".into(), json!(it.esp)),
                ("Price before".into(), json!(it.ssp)),
                ("Settlement set".into(), Value::Null),
                ("Price set".into(), Value::Null),
            ];
            if let Some(stop) = it.stop.clone() {
                it.done = Some(stop.clone());
                row.push(("Result".into(), json!(stop)));
                log_rows.push(row);
                continue;
            }
            let (new_esp, new_sp) = (it.new_esp, it.sp);
            if new_esp == it.esp {
                let done = it
                    .gap_note
                    .clone()
                    .unwrap_or_else(|| "nearest reachable settlement already set".into());
                it.done = Some(done.clone());
                row.push(("Result".into(), json!(format!("no change: {done}"))));
                log_rows.push(row);
                continue;
            }
            set(&mut row, "Settlement set", json!(new_esp));
            set(&mut row, "Price set", json!(new_sp));
            if let Some(note) = &it.gap_note {
                row.push(("Note".into(), json!(note)));
            }
            if dry {
                row.push(("Result".into(), json!("planned (dry run)")));
                log_rows.push(row);
                it.done = Some("dry run".into());
                continue;
            }
            let (ans, repr) = tape.update(json!([it.sku, it.fsn, it.mrp, new_sp, new_esp]));
            if ans.get("status").and_then(Value::as_str) == Some("SUCCESS") {
                if new_esp > it.esp {
                    it.ups += 1;
                }
                it.esp = new_esp;
                it.ssp = new_sp;
                it.steps += 1;
                row.push(("Result".into(), json!("updated")));
                log_rows.push(row);
                continue;
            }
            let errors: Vec<Value> = ans
                .get("errors")
                .filter(|e| truthy(e))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let joined = errors
                .iter()
                .map(|e| e.get("description").map(show).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" | ");
            let why = if joined.is_empty() { repr } else { joined };
            let lim = limit_in(&why).map(|(up, x)| {
                if up && (x - 0.10).abs() < 1e-9 {
                    (true, UP_10)
                } else if up {
                    (true, x)
                } else {
                    (false, x - 0.0032)
                }
            });
            if let Some((up, x)) = lim
                && errors.len() == 1
                && x < if up { it.up } else { it.down }
            {
                if up {
                    it.up = x;
                } else {
                    it.down = x;
                }
                row.push((
                    "Result".into(),
                    json!(format!("refused, retried at {:.2}%: {why}", x * 100.0)),
                ));
                log_rows.push(row);
                continue;
            }
            if TWICE.is_match(&why) {
                it.ups = UPS_A_DAY;
            }
            it.done = Some(format!("refused: {why}"));
            row.push(("Result".into(), json!(format!("refused: {why}"))));
            log_rows.push(row);
        }
        active.retain(|&i| todo[i].done.is_none());
        if dry {
            break;
        }
    }

    let summary: Vec<Vec<Value>> = todo
        .iter()
        .map(|it| {
            vec![
                json!(it.fsn),
                it.sku.clone(),
                it.vertical.clone(),
                json!(it.mrp),
                json!(it.tp),
                json!(it.start_esp),
                json!(it.start_ssp),
                json!(it.esp),
                json!(it.ssp),
                json!(it.steps),
                json!(if it.esp == it.tp {
                    "at TP".to_string()
                } else {
                    it.done.clone().unwrap_or_else(|| "not reached".into())
                }),
            ]
        })
        .collect();
    let text = message(meta, &todo, matched, &not_live, master);
    Ok(Out {
        matched,
        not_live,
        todo,
        steps: log_rows,
        summary,
        text,
    })
}

/// The Telegram message (Python `report` for a run of one part); `master` is the line the TP update master's sync
/// added (its link, or why it was not updated), as the Python run recorded it.
pub fn message(meta: &Value, todo: &[Item], matched: i64, not_live: &[String], master: Option<&Value>) -> String {
    let dry = meta.get("dry_run").is_some_and(truthy);
    let started = meta.get("started").map(show).unwrap_or_default();
    let file = meta.get("file").map(show).unwrap_or_default();
    #[allow(clippy::cast_possible_wrap)]
    let n_todo = todo.len() as i64;
    let at_tp = |it: &&Item| it.esp == it.tp;
    #[allow(clippy::cast_possible_wrap)]
    let reached = todo.iter().filter(at_tp).count() as i64;
    #[allow(clippy::cast_possible_wrap)]
    let changed = todo.iter().filter(|it| it.steps > 0).count() as i64;
    let left: Vec<&Item> = todo.iter().filter(|it| it.esp != it.tp).collect();
    let untouched = left.iter().filter(|it| it.steps == 0).count();
    let mut groups: Vec<(String, usize)> = Vec::new();
    for it in &left {
        let w = why(it.done.as_deref().unwrap_or("not reached"));
        match groups.iter_mut().find(|(g, _)| *g == w) {
            Some(g) => g.1 += 1,
            None => groups.push((w, 1)),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.1));
    let c = |n: usize| {
        #[allow(clippy::cast_possible_wrap)]
        py::commas(n as i64)
    };
    let when = if started.len() >= 16 {
        format!("{}/{} {}", &started[8..10], &started[5..7], &started[11..])
    } else {
        started.clone()
    };
    let mut msg = vec![
        format!("💸 <b>Flipkart Final TP update · {when}</b>") + if dry { " (dry run: nothing changed)" } else { "" },
        format!("<i>{}</i>", esc(&file)),
        String::new(),
        format!(
            "✅ <b>At Final TP: {}</b> (today: {})",
            py::commas(matched + reached),
            py::commas(reached)
        ),
        if dry {
            format!("📝 <b>To change: {}</b>", py::commas(n_todo))
        } else {
            format!("🔄 <b>Price updated today: {}</b>", py::commas(changed))
        },
        format!("⏳ <b>Still pending: {}</b>", c(left.len()))
            + &if dry {
                String::new()
            } else {
                format!(
                    " ({} moved closer, {} not changed)",
                    c(left.len() - untouched),
                    c(untouched)
                )
            },
    ];
    msg.extend(
        groups
            .iter()
            .take(6)
            .map(|(r, n)| format!("   • {}: {}", esc(r), c(*n))),
    );
    msg.push(format!("❔ Not live on Flipkart: {}", c(not_live.len())));
    if let Some(m) = master.filter(|m| !m.is_null()) {
        msg.push(show(m));
    }
    msg.join("\n")
}

fn sequence(r: &mut Report, name: &str, python: &[Value], rust: &[Value]) {
    let first = (0..python.len().max(rust.len())).find(|&i| match (python.get(i), rust.get(i)) {
        (Some(a), Some(b)) => !loose_eq(a, b),
        _ => true,
    });
    let summary = match first {
        None => format!("{} same", python.len()),
        Some(i) => format!(
            "python {}, rust {}, first difference at {}",
            python.len(),
            rust.len(),
            i + 1
        ),
    };
    let detail = first.map_or(
        Value::Null,
        |i| json!({"at": i + 1, "python": python.get(i), "rust": rust.get(i)}),
    );
    r.add(name, first.is_none(), summary, detail);
}

fn rows_grid(rows: &[Row]) -> Grid {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            (
                format!("row {}", i + 1),
                row.iter().cloned().collect::<BTreeMap<_, _>>(),
            )
        })
        .collect()
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("flipkart-price");
    let v = b.raw.get("price").context("no price in the bundle")?;
    let mut tape = Tape::new(&b.raw);
    let master = b.raw.get("report").and_then(|x| x.get("master"));
    let out = rebuild(v, master, &mut tape)?;
    let meta = v.get("meta").cloned().unwrap_or(Value::Null);

    let py_live: Vec<String> = v
        .get("not_live")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(show).collect())
        .unwrap_or_default();
    r.list("FSNs not live", &py_live, &out.not_live, true);
    let reached = out.todo.iter().filter(|it| it.esp == it.tp).count();
    let moved = out.todo.iter().filter(|it| it.steps > 0 && it.esp != it.tp).count();
    let pick_meta = |m: &Value| {
        json!({"matched": m.get("matched"), "todo": m.get("todo"),
                                       "reached": m.get("reached"), "moved": m.get("moved")})
    };
    r.value(
        "counts",
        &pick_meta(&meta),
        &json!({"matched": out.matched, "todo": out.todo.len(), "reached": reached, "moved": moved}),
    );
    let py_calls: Vec<Value> = b
        .raw
        .get("calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| c.get(0).cloned().unwrap_or(Value::Null))
        .collect();
    sequence(&mut r, "calculator calls", &py_calls, &tape.asked);
    let py_updates: Vec<Value> = b
        .raw
        .get("updates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|u| u.get(0).cloned().unwrap_or(Value::Null))
        .collect();
    sequence(&mut r, "settlement updates", &py_updates, &tape.sent);

    let py_steps: Vec<Row> = v
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| {
            row.as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    (
                        p.get(0).map(show).unwrap_or_default(),
                        p.get(1).cloned().unwrap_or(Value::Null),
                    )
                })
                .collect()
        })
        .collect();
    let mut rs_cols: Vec<String> = Vec::new();
    for row in &out.steps {
        for (k, _) in row {
            if !rs_cols.contains(k) {
                rs_cols.push(k.clone());
            }
        }
    }
    let py_cols: Vec<String> = v
        .get("step_columns")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(show).collect())
        .unwrap_or_default();
    r.list("Steps sheet columns", &py_cols, &rs_cols, true);
    r.grid("Steps sheet", &rows_grid(&py_steps), &rows_grid(&out.steps));

    let rs_summary = json!({"columns": if out.summary.is_empty() { Vec::new() } else { SUMMARY.to_vec() },
                            "rows": out.summary});
    let py_summary = v.get("summary").cloned().unwrap_or(Value::Null);
    r.grid(
        "Listings sheet",
        &table_grid(&py_summary, &["FSN", "SKU"]),
        &table_grid(&rs_summary, &["FSN", "SKU"]),
    );
    if let Some(text) = b.raw.get("report").and_then(|x| x.get("text")).and_then(Value::as_str) {
        r.text("Telegram report", text, &out.text);
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_inside_flipkart_limits() {
        assert_eq!(next_settlement(100, 200, UP, DOWN), 120);
        assert_eq!(next_settlement(100, 110, UP, DOWN), 110);
        assert_eq!(next_settlement(1000, 100, UP, DOWN), 704);
        assert_eq!(next_settlement(100, 90, UP, DOWN), 90);
    }

    #[test]
    fn gap_tries_near_the_tp_first() {
        assert_eq!(gap_tries(100, 110, 110, UP, DOWN)[..4], [111, 109, 112, 108]);
        // a middle step down: the nearest above the step first, never past the step limit
        assert_eq!(gap_tries(1000, 704, 100, UP, DOWN)[..3], [705, 706, 707]);
        // a middle step up has no tries (Python's lowest try is the TP itself, above the step)
        assert!(gap_tries(100, 120, 200, UP, DOWN).is_empty());
    }

    #[test]
    fn refusal_limits_read() {
        assert_eq!(
            limit_in("You can revise your settlement upto 10% of current value"),
            Some((true, 0.10))
        );
        assert_eq!(
            limit_in("reduce the bank settlement value by a maximum of 30%"),
            Some((false, 0.30))
        );
        assert!(TWICE.is_match("You can increase the bank settlement 2 times per day"));
    }

    #[test]
    fn crc32_as_zlib() {
        assert_eq!(crc32(b"hello"), 0x3610_A686);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn why_in_words() {
        assert_eq!(
            why("2 increases made today: rest on the next run"),
            "2 increases done today: continues next run"
        );
        assert_eq!(why("refused: bad"), "Flipkart refused: bad");
        assert_eq!(why("dry run"), "dry run");
    }
}
