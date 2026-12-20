//! `ultron run stock-update` (workings/stock_update/pipeline.py, 10 AM daily): the last run's ready stock taken out of
//! the OMSGuru rack, today's MASTER-SKU.xlsx put in, each step recorded on Drive AGENT WORK/STOCK UPDATE/<YEAR>/
//! <MONTH>/<DD-MM-YYYY>, the text on Telegram. The rules are the shadow's (`ultron_workings::stock_update`); the
//! OMSGuru steps are `ultron_portals::omsguru::stock` (rack list, stock import, putaways); this file reads, decides
//! in Python's order and records.
//!
//! The OMSGuru steps go through [`Oms`]: the live session, or in a rehearsal a replay of what the Python run read
//! (its bundle), because the Python run has already changed the rack by the time the rehearsal runs. A rehearsal
//! reads Drive itself (MASTER-SKU.xlsx, the day folders, the last STOCK ADD.xlsx and any later STOCK REMOVED.xlsx),
//! logs in to OMSGuru and reads the rack once (checked against the rack the Python run read last), and replays the
//! rack readings, the import's refusals and the putaway in Python's order: what it removes, adds, records and says
//! is compared with the Python run's. Nothing is imported, completed, uploaded or sent.

use std::cell::{Cell as Flag, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Local, NaiveDate};
use serde_json::{Value, json};
use ultron_core::config::{env, required};
use ultron_core::drive::{Drive, DriveFolder, FOLDER as DIR, XLSX, agent_folder};
use ultron_core::xlsx::{Cell, Options, Sheet, read_grid, sheet_names, write_sheets};
use ultron_portals::omsguru::stock::{OmsStock, Putaway, import_csv};
use ultron_workings::shadow_kit::{commas, num_i64, parse_date, py_float_of, py_str};
use ultron_workings::stock_update::{
    FOLDER, Qty, already_message, change_message, change_plan, day_names, get, list_of_any, message, not_gone,
    qty_json, qty_of, to_add, to_remove,
};

use crate::run::{Ctx, python_bundle};
use crate::run_ready_stock::py_value;

const LIST: &str = "MASTER-SKU.xlsx";
const ADDED: &str = "STOCK ADD.xlsx";
const REMOVED: &str = "STOCK REMOVED.xlsx";
const CHANGED: &str = "STOCK CHANGED.xlsx";
const PLANNED: &str = "PLANNED";
const DONE: &str = "DONE";

/// The OMSGuru steps of the run.
pub trait Oms {
    /// SKU -> good pieces in the rack.
    fn rack(&self) -> Result<Qty>;
    /// The rack before the removal (the replay hands back the Python run's reading).
    fn start_rack(&self) -> Result<Qty> {
        self.rack()
    }
    /// The "Update InStock Qty" import: (OMSGuru's message, SKU -> why it was refused).
    fn import(&self, name: &str, action: &str, qty: &Qty) -> Result<(String, BTreeMap<String, String>)>;
    fn putaways(&self) -> Result<Vec<Putaway>>;
    fn putaway_lines(&self, id: &str) -> Result<Vec<((String, String), i64)>>;
    fn complete(&self, id: &str) -> Result<()>;
    fn sleep(&self, seconds: u64);
}

/// The real session, in the run's warehouse; every change marks the run as having sent something.
struct Live<'a> {
    s: OmsStock,
    warehouse: String,
    rack: String,
    ctx: &'a Ctx,
}

fn as_qty(m: BTreeMap<String, i64>) -> Qty {
    m.into_iter().collect()
}

impl Oms for Live<'_> {
    fn rack(&self) -> Result<Qty> {
        Ok(as_qty(self.s.rack_stock(&self.rack)?))
    }
    fn import(&self, name: &str, action: &str, qty: &Qty) -> Result<(String, BTreeMap<String, String>)> {
        self.ctx.outward();
        let data = import_csv(&self.warehouse, &self.rack, action, qty);
        Ok(self.s.run_import(name, &data, 10.0, Local::now().naive_local())?)
    }
    fn putaways(&self) -> Result<Vec<Putaway>> {
        Ok(self.s.putaways()?)
    }
    fn putaway_lines(&self, id: &str) -> Result<Vec<((String, String), i64)>> {
        Ok(self.s.putaway_lines(id)?)
    }
    fn complete(&self, id: &str) -> Result<()> {
        self.ctx.outward();
        Ok(self.s.complete_putaway(id)?)
    }
    fn sleep(&self, seconds: u64) {
        self.s.s.sleep(Duration::from_secs(seconds));
    }
}

/// A rehearsal's OMSGuru: the Python run's rack readings in its order, its import refusals, a putaway of the plan.
pub struct Replay<'a> {
    start: Qty,
    racks: RefCell<VecDeque<Qty>>,
    /// SKU -> why OMSGuru did not take it, as the Python run's result says
    refused: Vec<(String, String)>,
    rack: String,
    today: NaiveDate,
    added: RefCell<Option<Qty>>,
    ctx: Option<&'a Ctx>,
    imported: Flag<usize>,
}

impl<'a> Replay<'a> {
    /// The readings of a normal day's bundle: the removal's (`not_gone`), the ADD's (`add`), the one after
    /// (`result.rack_after`).
    pub fn of(bundle: &Value, rack: &str, today: NaiveDate, ctx: Option<&'a Ctx>) -> Result<Self> {
        let mut racks = VecDeque::new();
        for s in bundle["not_gone"].as_array().into_iter().flatten() {
            racks.push_back(qty_of(&s["now"])?);
        }
        if let Some(r) = bundle["add"].get("rack") {
            racks.push_back(qty_of(r)?);
        }
        if let Some(r) = bundle["result"].get("rack_after") {
            racks.push_back(qty_of(r)?);
        }
        if let Some(r) = bundle["dry"].get("rack") {
            racks.push_back(qty_of(r)?);
        }
        let refused = bundle["result"]["failed"]
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), py_str(v))).collect())
            .unwrap_or_default();
        Ok(Self {
            start: qty_of(&bundle["start"])?,
            racks: RefCell::new(racks),
            refused,
            rack: rack.to_uppercase(),
            today,
            added: RefCell::new(None),
            ctx,
            imported: Flag::new(0),
        })
    }

    fn hold(&self, v: Value) {
        if let Some(ctx) = self.ctx {
            ctx.hold(v);
        }
    }
}

impl Oms for Replay<'_> {
    fn rack(&self) -> Result<Qty> {
        self.racks
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| anyhow!("rehearsal: the run read the rack more often than the Python run did"))
    }
    fn start_rack(&self) -> Result<Qty> {
        Ok(self.start.clone())
    }
    fn import(&self, name: &str, action: &str, qty: &Qty) -> Result<(String, BTreeMap<String, String>)> {
        println!(
            "Not sent: {action} import {name} ({} pieces, {} SKUs)",
            qty.iter().map(|(_, n)| n).sum::<i64>(),
            qty.len()
        );
        self.hold(json!({"kind": "omsguru import", "name": name, "action": action, "qty": qty_json(qty)}));
        self.imported.set(self.imported.get() + 1);
        if action != "ADD" {
            return Ok((String::new(), BTreeMap::new()));
        }
        *self.added.borrow_mut() = Some(qty.clone());
        let errors = self
            .refused
            .iter()
            .filter(|(k, _)| qty.iter().any(|(s, _)| s == k))
            .cloned()
            .collect();
        Ok((String::new(), errors))
    }
    fn putaways(&self) -> Result<Vec<Putaway>> {
        Ok(match &*self.added.borrow() {
            Some(_) => vec![Putaway {
                id: "rehearsal".into(),
                name: format!("{}-rehearsal", self.today.format("%Y-%m-%d")),
                status: "Pending".into(),
            }],
            None => vec![],
        })
    }
    fn putaway_lines(&self, _id: &str) -> Result<Vec<((String, String), i64)>> {
        let added = self.added.borrow();
        Ok(added
            .iter()
            .flatten()
            .filter(|(s, _)| !self.refused.iter().any(|(k, _)| k == s))
            .map(|(s, n)| ((self.rack.clone(), s.clone()), *n))
            .collect())
    }
    fn complete(&self, id: &str) -> Result<()> {
        println!("Not sent: putaway {id} completed");
        self.hold(json!({"kind": "omsguru putaway", "id": id}));
        Ok(())
    }
    fn sleep(&self, _seconds: u64) {}
}

/// A Drive day folder, or (a rehearsal) only its name: a record put there is held back.
struct Day<'a> {
    folder: Option<DriveFolder<'a>>,
    shown: String,
}

/// The record files of the run: written in the work folder, put in the day folder (held back in a rehearsal).
struct Records<'a, 'b> {
    ctx: &'a Ctx,
    day: &'a Day<'b>,
    work: PathBuf,
}

impl Records<'_, '_> {
    fn put(&self, name: &str, sheets: &[Sheet]) -> Result<()> {
        let path = self.work.join(name);
        write_sheets(&path, sheets, &Options::default())?;
        match &self.day.folder {
            Some(f) => {
                self.ctx.put_drive(f, &path, XLSX, &self.day.shown)?;
            }
            None => {
                println!("Not uploaded: {} (Drive: {})", path.display(), self.day.shown);
                self.ctx
                    .hold(json!({"kind": "drive", "name": name, "folder": self.day.shown}));
            }
        }
        Ok(())
    }
}

fn int(n: i64) -> Cell {
    Cell::Int(n)
}

fn text(s: &str) -> Cell {
    if s.is_empty() {
        Cell::Empty
    } else {
        Cell::Text(s.into())
    }
}

fn sheet(name: &str, headers: &[&str], rows: Vec<Vec<Cell>>) -> Sheet {
    Sheet {
        name: name.into(),
        headers: headers.iter().map(|h| (*h).to_string()).collect(),
        rows,
    }
}

/// `write_removed`: one row per SKU put in last: what was in the rack, sold or blocked since, removed.
pub fn removed_sheet(added: &Qty, start: &Qty, removed: &Qty, on: &str, status: &str) -> Sheet {
    let plan = to_remove(added, start);
    sheet(
        "STOCK REMOVED",
        &[
            "SKU",
            "PUT IN",
            "PUT IN ON",
            "IN RACK",
            "SOLD / BLOCKED",
            "REMOVED",
            "STATUS",
        ],
        added
            .iter()
            .map(|(sku, qty)| {
                vec![
                    text(sku),
                    int(*qty),
                    text(on),
                    int(get(start, sku)),
                    int(qty - get(&plan, sku)),
                    int(get(removed, sku)),
                    text(status),
                ]
            })
            .collect(),
    )
}

/// `write_added`: what went in, and the SKUs that did not with why.
pub fn added_sheets(put_in: &Qty, wanted: &Qty, failed: &[(String, String)]) -> Vec<Sheet> {
    let mut out = vec![sheet(
        "STOCK ADD",
        &["SKU", "QTY"],
        put_in.iter().map(|(k, n)| vec![text(k), int(*n)]).collect(),
    )];
    if !failed.is_empty() {
        out.push(sheet(
            "NOT ADDED",
            &["SKU", "QTY", "REASON"],
            failed
                .iter()
                .map(|(k, v)| vec![text(k), int(get(wanted, k)), text(v)])
                .collect(),
        ));
    }
    out
}

/// `write_changed`: one row per SKU of today's stock or the list; TO REMOVE is the plan a broken off run goes on with.
pub fn changed_sheet(was: &Qty, goal: &Qty, start: &Qty, out: &Qty, status: &str) -> Sheet {
    let mut skus: Vec<&String> = was.iter().map(|(k, _)| k).collect();
    for (k, _) in goal {
        if !skus.contains(&k) {
            skus.push(k);
        }
    }
    sheet(
        "STOCK CHANGED",
        &["SKU", "PUT IN", "NEW QTY", "IN RACK", "TO REMOVE", "STATUS"],
        skus.into_iter()
            .map(|sku| {
                vec![
                    text(sku),
                    int(get(was, sku)),
                    int(get(goal, sku)),
                    int(get(start, sku)),
                    int(get(out, sku)),
                    text(status),
                ]
            })
            .collect(),
    )
}

/// The first sheet's rows as python-calamine hands them to Python (`to_python(skip_empty_area=False)`).
fn first_rows(path: &Path) -> Result<Vec<Vec<Value>>> {
    let name = sheet_names(path)?
        .into_iter()
        .next()
        .with_context(|| format!("{} has no sheet", path.display()))?;
    Ok(read_grid(path, &name)?
        .iter()
        .map(|r| r.iter().map(py_value).collect())
        .collect())
}

/// The rows after the header whose first cell holds something (Python `[r for r in rows[1:] if r and r[0]]`).
fn record_rows(path: &Path) -> Result<Vec<Vec<Value>>> {
    let truthy = |v: &Value| match v {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Bool(b) => *b,
        _ => true,
    };
    Ok(first_rows(path)?
        .into_iter()
        .skip(1)
        .filter(|r| r.first().is_some_and(truthy))
        .collect())
}

/// Python `int(cell)` of a record cell.
fn cell_int(v: Option<&Value>) -> Result<i64> {
    let v = v.context("a record row is short")?;
    match v {
        Value::String(s) => s
            .trim()
            .parse()
            .with_context(|| format!("invalid literal for int() with base 10: '{s}'")),
        other => num_i64(other)
            .or_else(|| py_float_of(other).filter(|f| f.is_finite()).map(|f| f.trunc() as i64))
            .with_context(|| format!("not a number: {other}")),
    }
}

fn col(rows: &[Vec<Value>], i: usize, keep: impl Fn(i64) -> bool) -> Result<Qty> {
    let mut out: Qty = vec![];
    for r in rows {
        let sku = py_str(&r[0]);
        let n = cell_int(r.get(i))?;
        if !keep(n) {
            continue;
        }
        match out.iter_mut().find(|(k, _)| *k == sku) {
            Some(slot) => slot.1 = n,
            None => out.push((sku, n)),
        }
    }
    Ok(out)
}

fn cell_is(r: &[Value], i: usize, what: &str) -> bool {
    r.get(i).and_then(Value::as_str) == Some(what)
}

/// `read_removed`: (put in, in the rack before, removed, finished).
pub fn read_removed(path: &Path) -> Result<(Qty, Qty, Qty, bool)> {
    let rows = record_rows(path)?;
    Ok((
        col(&rows, 1, |_| true)?,
        col(&rows, 3, |_| true)?,
        col(&rows, 5, |n| n != 0)?,
        rows.iter().all(|r| cell_is(r, 6, DONE)),
    ))
}

/// `put_in_on`: the day (dd-mm-yyyy) whose stock a STOCK REMOVED.xlsx took out; "" when it names none.
pub fn put_in_on(path: &Path) -> Result<String> {
    Ok(record_rows(path)?
        .first()
        .and_then(|r| r.get(2))
        .map(|v| py_str(v).trim().to_string())
        .unwrap_or_default())
}

/// The four tables of a change whose removal broke off.
pub type Broken = (Qty, Qty, Qty, Qty);

/// `read_changed`: (put in, new QTY, in the rack before, to remove) of a change whose removal broke off; None when it
/// was finished.
pub fn read_changed(path: &Path) -> Result<Option<Broken>> {
    let rows = record_rows(path)?;
    if rows.iter().all(|r| cell_is(r, 5, DONE)) {
        return Ok(None);
    }
    Ok(Some((
        col(&rows, 1, |_| true)?,
        col(&rows, 2, |_| true)?,
        col(&rows, 3, |_| true)?,
        col(&rows, 4, |n| n != 0)?,
    )))
}

/// `read_list`: SKU -> QTY of the first sheet, or the error that stops the run before anything changes.
fn read_list(path: &Path, empty: bool) -> Result<Qty> {
    let rows = first_rows(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    list_of_any(&rows, &name, empty).map_err(|e| anyhow!(e))
}

fn sum(q: &Qty) -> i64 {
    q.iter().map(|(_, n)| n).sum()
}

fn first_skus(q: &Qty, n: usize) -> String {
    q.iter().take(n).map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
}

fn nonzero(q: &Qty) -> Qty {
    q.iter().filter(|(_, n)| *n != 0).cloned().collect()
}

/// The day folders before today, newest first.
fn stock_days<'a>(
    root: &DriveFolder<'a>,
    drive: &'a Drive,
    today: NaiveDate,
) -> Result<Vec<(NaiveDate, DriveFolder<'a>)>> {
    let mut days = vec![];
    for (year, y) in root.children()? {
        if !(year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()) && y["mimeType"] == DIR) {
            continue;
        }
        for m in DriveFolder::new(drive, y["id"].as_str().unwrap_or(""))
            .children()?
            .values()
        {
            if m["mimeType"] != DIR {
                continue;
            }
            for (name, d) in DriveFolder::new(drive, m["id"].as_str().unwrap_or("")).children()? {
                let Ok(day) = NaiveDate::parse_from_str(&name, "%d-%m-%Y") else {
                    continue;
                };
                if day < today {
                    days.push((day, DriveFolder::new(drive, d["id"].as_str().unwrap_or(""))));
                }
            }
        }
    }
    days.sort_by_key(|d| std::cmp::Reverse(d.0));
    Ok(days)
}

/// `removed_since`: a later day's STOCK REMOVED.xlsx that took out the stock put in on `last` (a day whose ADD then
/// failed). Fails when such a record cannot be read: nothing is removed on a guess.
fn removed_since(
    days: &[(NaiveDate, DriveFolder<'_>)],
    last: NaiveDate,
    work: &Path,
) -> Result<Option<(NaiveDate, PathBuf)>> {
    for (day, folder) in days {
        if *day <= last {
            return Ok(None);
        }
        if !folder.children()?.contains_key(REMOVED) {
            continue;
        }
        let dest = work.join(format!("removed {}", day.format("%d-%m-%Y"))).join(REMOVED);
        let Some(path) = folder.download(REMOVED, &dest)? else {
            bail!("{REMOVED} of {} not read: nothing changed", day.format("%d-%m-%Y"));
        };
        if put_in_on(&path)? == last.format("%d-%m-%Y").to_string() {
            return Ok(Some((*day, path)));
        }
    }
    Ok(None)
}

/// SKU -> why it did not go in, in the plan's order.
pub type Failed = Vec<(String, String)>;
/// What the ADD put in, what it did not, and what it planned (none when today's putaway held the stock already).
pub type Added = (Qty, Failed, Option<Value>);

/// The run's settings and state the steps share.
pub struct Run<'a> {
    pub ctx: &'a Ctx,
    pub oms: &'a dyn Oms,
    pub rack: String,
    pub today: NaiveDate,
}

impl Run<'_> {
    /// `remove`: take the planned pieces out of a rack that held `start`; SKU -> pieces removed. An earlier try's
    /// plan goes on where it stopped: what is gone already is not sent again.
    pub fn remove(&self, plan: &Qty, start: &Qty, notes: &mut Vec<String>) -> Result<Qty> {
        let mut left = not_gone(plan, start, &self.oms.rack()?);
        if !left.is_empty() {
            let before = sum(&left);
            let name = format!("stock_remove_{}.csv", self.today.format("%Y%m%d"));
            let (_, errors) = self.oms.import(&name, "REMOVE", &left)?;
            for wait in [0, 20, 40, 60] {
                self.oms.sleep(wait);
                left = not_gone(plan, start, &self.oms.rack()?);
                if left.is_empty() {
                    break;
                }
            }
            if sum(&left) >= before {
                let why = errors
                    .values()
                    .next()
                    .map(|e| format!(" ({})", e.chars().take(120).collect::<String>()))
                    .unwrap_or_default();
                bail!("OMSGuru did not remove the last stock, so no new stock was added{why}");
            }
        }
        if !left.is_empty() {
            notes.push(format!(
                "Not removed, still in {}: {} pieces of {} SKUs ({})",
                self.rack,
                commas(sum(&left)),
                left.len(),
                first_skus(&left, 6)
            ));
        }
        Ok(plan
            .iter()
            .filter(|(sku, n)| *n > get(&left, sku))
            .map(|(sku, n)| (sku.clone(), n - get(&left, sku)))
            .collect())
    }

    fn todays(&self) -> String {
        format!("{}-", self.today.format("%Y-%m-%d"))
    }

    /// `add`: put the list's stock in: (SKU -> QTY in, SKU -> why it was not). Today's putaway for this rack, of an
    /// earlier try or made by hand, holds the stock already: it is used, never a second made.
    pub fn add(&self, wanted: &Qty) -> Result<Added> {
        let rack = self.rack.to_uppercase();
        let mut mine = vec![];
        for p in self.oms.putaways()? {
            if !p.name.starts_with(&self.todays()) {
                continue;
            }
            let lines = self.oms.putaway_lines(&p.id)?;
            if lines.iter().any(|((r, _), _)| *r == rack) {
                mine.push((p, lines));
            }
        }
        let done: Vec<&Vec<((String, String), i64)>> = mine
            .iter()
            .filter(|(p, _)| p.status == "Completed")
            .map(|(_, l)| l)
            .collect();
        if !done.is_empty() {
            let mut have: Qty = vec![];
            for lines in done {
                for ((r, sku), n) in lines {
                    if *r != rack {
                        continue;
                    }
                    match have.iter_mut().find(|(k, _)| k == sku) {
                        Some(slot) => slot.1 += n,
                        None => have.push((sku.clone(), *n)),
                    }
                }
            }
            let failed = wanted
                .iter()
                .filter(|(k, _)| !have.iter().any(|(h, _)| h == k))
                .map(|(k, _)| {
                    (
                        k.clone(),
                        "today's stock was in OMSGuru already, without this SKU".to_string(),
                    )
                })
                .collect();
            return Ok((have, failed, None));
        }
        let rack_now = self.oms.rack()?;
        let plan = to_add(wanted, &rack_now);
        let rec = json!({"wanted": qty_json(wanted), "rack": qty_json(&rack_now), "plan": qty_json(&plan)});
        if plan.is_empty() {
            return Ok((wanted.clone(), vec![], Some(rec)));
        }
        let waiting = mine.into_iter().map(|(p, _)| p).collect();
        let failed = self.put_away(&plan, waiting)?;
        Ok((
            wanted
                .iter()
                .filter(|(k, _)| !failed.iter().any(|(f, _)| f == k))
                .cloned()
                .collect(),
            failed,
            Some(rec),
        ))
    }

    /// `put_away`: import the plan and complete its putaway (`waiting`: an earlier try's open one, used instead);
    /// SKU -> why it did not go in.
    pub fn put_away(&self, plan: &Qty, mut waiting: Vec<Putaway>) -> Result<Vec<(String, String)>> {
        let rack = self.rack.to_uppercase();
        let mut errors = BTreeMap::new();
        if waiting.is_empty() {
            let known: Vec<String> = self.oms.putaways()?.into_iter().map(|p| p.id).collect();
            let name = format!("stock_add_{}.csv", self.today.format("%Y%m%d"));
            let (text, errs) = self.oms.import(&name, "ADD", plan)?;
            errors = errs;
            for _ in 0..12 {
                waiting = self
                    .oms
                    .putaways()?
                    .into_iter()
                    .filter(|p| !known.contains(&p.id) && p.status != "Completed")
                    .collect();
                if !waiting.is_empty() {
                    break;
                }
                self.oms.sleep(10);
            }
            if waiting.is_empty() {
                bail!(
                    "No putaway came from the ADD import: {}",
                    text.chars().take(150).collect::<String>()
                );
            }
        }
        if waiting.len() != 1 {
            bail!(
                "{} open putaways for {} today, complete or cancel them by hand: {}",
                waiting.len(),
                self.rack,
                waiting.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ")
            );
        }
        let id = waiting[0].id.clone();
        let lines = self.oms.putaway_lines(&id)?;
        let wrong: Vec<String> = lines
            .iter()
            .filter(|((r, sku), n)| *r != rack || *n > get(plan, sku))
            .map(|((r, sku), n)| format!("{r} {sku} {n}"))
            .collect();
        if !wrong.is_empty() || lines.is_empty() {
            let shown = if wrong.is_empty() {
                "empty".to_string()
            } else {
                wrong.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
            };
            bail!("Putaway {id} is not today's stock ({shown}): not completed");
        }
        self.oms.complete(&id)?;
        Ok(plan
            .iter()
            .filter(|(sku, _)| !lines.iter().any(|((r, s), _)| *r == rack && s == sku))
            .map(|(sku, _)| {
                let why = errors
                    .get(sku)
                    .filter(|e| !e.is_empty())
                    .cloned()
                    .unwrap_or_else(|| "not on the putaway".into());
                (sku.clone(), why)
            })
            .collect())
    }
}

fn failed_note(failed: &[(String, String)]) -> String {
    format!(
        "Not added: {} SKUs, {}",
        failed.len(),
        failed
            .iter()
            .take(5)
            .map(|(k, v)| format!("{k}: {}", v.chars().take(60).collect::<String>()))
            .collect::<Vec<_>>()
            .join("; ")
    )
}

fn failed_json(failed: &[(String, String)]) -> Value {
    let m: serde_json::Map<String, Value> = failed.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    Value::Object(m)
}

fn day_text(d: Option<NaiveDate>) -> Value {
    d.map_or(Value::Null, |d| json!(d.format("%Y-%m-%d").to_string()))
}

/// What a normal day starts from: the last stock put in, and a later removal of it.
pub struct Before {
    pub last: Option<NaiveDate>,
    pub added: Qty,
    /// a later day's STOCK REMOVED.xlsx of that stock: (its day, its added / start / finished)
    pub earlier: Option<(NaiveDate, Qty, Qty, bool)>,
    /// today's STOCK REMOVED.xlsx of an earlier try: (added, start, removed, finished)
    pub record: Option<(Qty, Qty, Qty, bool)>,
}

/// pipeline.py `_run` after the reads: the removal, the ADD, the records and the text. Returns the text.
pub fn normal_day(
    run: &Run<'_>,
    records: &dyn Fn(&str, &[Sheet]) -> Result<()>,
    wanted: &Qty,
    b: Before,
) -> Result<String> {
    let ctx = run.ctx;
    let mut notes: Vec<String> = vec![];
    let mut added = b.added;
    let (start, mut removed, finished);
    let had_record = b.record.is_some();
    if let Some((a, s, r, f)) = b.record {
        // an earlier try today got this far
        (added, start, removed, finished) = (a, s, r, f);
    } else if let Some((day, a, s, false)) = &b.earlier {
        // a later day's removal of this stock broke off: it goes on with that plan, never a new one
        added = a.clone();
        start = s.clone();
        removed = vec![];
        finished = false;
        notes.push(format!(
            "The removal of {} broke off: it goes on with that day's plan",
            day.format("%d %b")
        ));
    } else {
        start = run.oms.start_rack()?;
        removed = vec![];
        finished = added.is_empty();
        if let (Some((day, ..)), Some(last)) = (&b.earlier, b.last) {
            notes.push(format!(
                "The stock of {} was taken out on {} already (no stock was added that day): nothing removed today",
                last.format("%d %b"),
                day.format("%d %b")
            ));
        }
    }
    let on = b.last.map(|d| d.format("%d-%m-%Y").to_string()).unwrap_or_default();
    ctx.fact_private("start", qty_json(&start));
    ctx.fact_private("remove_plan", qty_json(&to_remove(&added, &start)));
    if !finished {
        // the plan is on Drive before anything is sent, so a run that breaks off here goes on with the same plan
        records(REMOVED, &[removed_sheet(&added, &start, &Qty::new(), &on, PLANNED)])?;
        removed = run.remove(&to_remove(&added, &start), &start, &mut notes)?;
    }
    if !(had_record && finished) {
        records(REMOVED, &[removed_sheet(&added, &start, &removed, &on, DONE)])?;
    }
    let (put_in, failed, rec) = run.add(&nonzero(wanted))?;
    if let Some(rec) = rec {
        ctx.fact_private("add", rec);
    }
    let now = run.oms.rack()?;
    records(ADDED, &added_sheets(&put_in, wanted, &failed))?;
    let missing: Vec<String> = put_in
        .iter()
        .filter(|(k, _)| get(&now, k) <= 0)
        .map(|(k, _)| k.clone())
        .collect();
    if !missing.is_empty() {
        notes.push(format!(
            "0 in {} after the update (sold at once, or not live yet): {}",
            run.rack,
            missing.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !failed.is_empty() {
        notes.push(failed_note(&failed));
    }
    let text = message(run.today, b.last, &added, &removed, &put_in, &notes);
    ctx.fact_private("result.added", qty_json(&added));
    ctx.fact_private("result.removed", qty_json(&removed));
    ctx.fact_private("result.put_in", qty_json(&put_in));
    ctx.fact_private("result.failed", failed_json(&failed));
    ctx.fact_private("result.notes", json!(notes));
    ctx.fact_private("result.missing", json!(missing));
    ctx.fact("result.text", json!(text));
    if !ctx.rehearse {
        ctx.fact_private("result.rack_after", qty_json(&now));
    }
    Ok(text)
}

/// pipeline.py `change_today` after the reads of today's records: only what changed in the list since goes out or
/// in. Returns the text.
pub fn changed_day(
    run: &Run<'_>,
    records: &dyn Fn(&str, &[Sheet]) -> Result<()>,
    was: Qty,
    goal: &Qty,
    broken: Option<Broken>,
) -> Result<String> {
    let mut notes: Vec<String> = vec![];
    let mut removed: Qty = vec![];
    let mut take_out = |old: &Qty, new: &Qty, start: &Qty, plan: &Qty, notes: &mut Vec<String>| -> Result<Qty> {
        let gone = if plan.is_empty() {
            vec![]
        } else {
            run.remove(plan, start, notes)?
        };
        for (sku, n) in &gone {
            match removed.iter_mut().find(|(k, _)| k == sku) {
                Some(slot) => slot.1 += n,
                None => removed.push((sku.clone(), *n)),
            }
        }
        let now_in: Qty = old
            .iter()
            .filter_map(|(sku, qty)| {
                let n = (*qty).min(get(new, sku) + get(plan, sku) - get(&gone, sku));
                (n > 0).then(|| (sku.clone(), n))
            })
            .collect();
        records(ADDED, &added_sheets(&now_in, &Qty::new(), &[]))?;
        records(CHANGED, &[changed_sheet(old, new, start, plan, DONE)])?;
        Ok(now_in)
    };
    let mut was = was;
    if let Some((old, new, start, plan)) = broken {
        // an earlier try's removal goes on with its own plan, never a new one
        was = take_out(&old, &new, &start, &plan, &mut notes)?;
    }
    let start = run.oms.rack()?;
    let (out, _) = change_plan(&was, goal, &start);
    // the plan is on Drive before anything is sent
    records(CHANGED, &[changed_sheet(&was, goal, &start, &out, PLANNED)])?;
    was = take_out(&was, goal, &start, &out, &mut notes)?;
    let (_, plus) = change_plan(&was, goal, &run.oms.rack()?);
    let mut failed = vec![];
    if !plus.is_empty() {
        let rack = run.rack.to_uppercase();
        let mut waiting = vec![];
        for p in run.oms.putaways()? {
            if p.name.starts_with(&run.todays())
                && p.status != "Completed"
                && run.oms.putaway_lines(&p.id)?.iter().any(|((r, _), _)| *r == rack)
            {
                waiting.push(p);
            }
        }
        failed = run.put_away(&plus, waiting)?;
    }
    let is_failed = |k: &String| failed.iter().any(|(f, _)| f == k);
    let mut put_in = was.clone();
    for (sku, n) in goal {
        if *n > get(&was, sku) && !is_failed(sku) {
            match put_in.iter_mut().find(|(k, _)| k == sku) {
                Some(slot) => slot.1 = *n,
                None => put_in.push((sku.clone(), *n)),
            }
        }
    }
    records(ADDED, &added_sheets(&put_in, goal, &failed))?;
    let added: Qty = plus.iter().filter(|(k, _)| !is_failed(k)).cloned().collect();
    if !failed.is_empty() {
        notes.push(failed_note(&failed));
    }
    let text = change_message(run.today, &removed, &added, &notes);
    let ctx = run.ctx;
    ctx.fact_private("change.was", qty_json(&was));
    ctx.fact_private("change.removed", qty_json(&removed));
    ctx.fact_private("change.added", qty_json(&added));
    ctx.fact_private("change.failed", failed_json(&failed));
    ctx.fact("change.text", json!(text));
    Ok(text)
}

/// workings/stock_update/pipeline.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let warehouse = required("STOCK_UPDATE_WAREHOUSE")?;
    let rack = env("STOCK_UPDATE_RACK", "READY-STOCK");
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    if ctx.rehearse && bundle.is_none() {
        println!("rehearsal {}: no Python bundle: only the Drive reads are made", ctx.bot);
    }
    let today = bundle
        .as_ref()
        .and_then(|b| b["today"].as_str().and_then(parse_date))
        .unwrap_or_else(|| Local::now().date_naive());
    let work = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;

    let drive = Drive::connect().context("Drive")?;
    let root = agent_folder(&drive, &[FOLDER], false)?;
    let source = match &root {
        Some(r) => r.download(LIST, &work.join(LIST))?,
        None => None,
    };
    let (Some(root), Some(source)) = (root, source) else {
        bail!("AGENT WORK/{FOLDER}/{LIST} not found: nothing changed");
    };
    let wanted = read_list(&source, false)?;
    ctx.fact_private("wanted", qty_json(&wanted));
    let names = day_names(today);
    let shown = format!("AGENT WORK / {FOLDER} / {}", names.join(" / "));
    let path: Vec<&str> = std::iter::once(FOLDER)
        .chain(names.iter().map(String::as_str))
        .collect();
    let done = agent_folder(&drive, &path, false)?;
    let mut have = match &done {
        Some(d) => d.children()?,
        None => BTreeMap::new(),
    };
    if let Some(b) = &bundle {
        // the Python run has written today's folder already: the rehearsal takes the path the Python run took
        if b.get("change").is_some() {
            ctx.fact_private("change.goal", qty_json(&nonzero(&wanted)));
            println!(
                "rehearsal {}: the second run's change is not replayed (the Python run rewrote today's {ADDED})",
                ctx.bot
            );
            return Ok(0);
        }
        if b.get("already").is_none() {
            have.clear();
        }
    }
    // today's folder, made once (before anything goes to OMSGuru: the first record is put before the first import)
    let made: std::cell::OnceCell<Day<'_>> = std::cell::OnceCell::new();
    let records = |name: &str, sheets: &[Sheet]| -> Result<()> {
        if made.get().is_none() {
            let folder =
                if ctx.rehearse {
                    None
                } else {
                    Some(agent_folder(&drive, &path, true)?.with_context(|| {
                        format!("Drive folder {} could not be made: nothing changed", names.join("/"))
                    })?)
                };
            let _ = made.set(Day {
                folder,
                shown: shown.clone(),
            });
        }
        let day = made.get().context("today's folder")?;
        Records {
            ctx,
            day,
            work: work.clone(),
        }
        .put(name, sheets)
    };

    let login = || -> Result<OmsStock> {
        let s = OmsStock::live().context("OMSGuru")?;
        s.login().context("OMSGuru login")?;
        s.set_warehouse(&warehouse)?;
        Ok(s)
    };

    if have.contains_key(ADDED) {
        let day = done.as_ref().context("today's folder")?;
        let p = day
            .download(ADDED, &work.join("today").join(ADDED))?
            .with_context(|| format!("Today's {ADDED} not read: nothing changed"))?;
        let was = read_list(&p, true)?;
        let broken = if have.contains_key(CHANGED) {
            let record = day
                .download(CHANGED, &work.join("today").join(CHANGED))?
                .with_context(|| format!("Today's {CHANGED} not read: nothing changed"))?;
            read_changed(&record)?
        } else {
            None
        };
        let goal = nonzero(&wanted);
        let same = goal.len() == nonzero(&was).len() && goal.iter().all(|(k, n)| get(&was, k) == *n);
        if broken.is_none() && same {
            println!("Today's stock is in already and the list is the same");
            let text = already_message(today);
            ctx.fact("already", json!(text));
            ctx.send(&text)?;
            return Ok(0);
        }
        if ctx.rehearse {
            println!(
                "rehearsal {}: today's stock was in and the list changed: not replayed",
                ctx.bot
            );
            return Ok(0);
        }
        let s = login()?;
        let live = Live {
            s,
            warehouse: warehouse.clone(),
            rack: rack.clone(),
            ctx,
        };
        if ctx.dry_run {
            let (out, plus) = change_plan(&was, &goal, &live.rack()?);
            println!(
                "DRY RUN {rack}: today's stock is in; the list changed since: {} to remove ({} SKUs), {} to add ({} SKUs). \
                 Nothing changed.",
                commas(sum(&out)),
                out.len(),
                commas(sum(&plus)),
                plus.len()
            );
            return Ok(0);
        }
        let r = Run {
            ctx,
            oms: &live,
            rack: rack.clone(),
            today,
        };
        let text = changed_day(&r, &records, was, &goal, broken)?;
        ctx.send(&text)?;
        return Ok(0);
    }

    let days = stock_days(&root, &drive, today)?;
    // the newest day with a STOCK ADD.xlsx: the last stock put in
    let mut last = None;
    for (d, f) in &days {
        if f.children()?.contains_key(ADDED) {
            last = Some((*d, f));
            break;
        }
    }
    let mut added = match &last {
        Some((_, f)) => match f.download(ADDED, &work.join("last").join(ADDED))? {
            Some(p) => read_list(&p, true)?,
            None => vec![],
        },
        None => vec![],
    };
    let earlier = match &last {
        Some((d, _)) => removed_since(&days, *d, &work)?,
        None => None,
    };
    let earlier = match earlier {
        Some((day, p)) => {
            let (a, s, _, finished) = read_removed(&p)?;
            if finished {
                println!(
                    "The stock of {} was taken out on {day} already",
                    last.as_ref().map(|(d, _)| d.to_string()).unwrap_or_default()
                );
                added = vec![];
            }
            Some((day, a, s, finished))
        }
        None => None,
    };
    let last_day = last.as_ref().map(|(d, _)| *d);
    ctx.fact("last", day_text(last_day));
    ctx.fact_private("added", qty_json(&added));

    // a rehearsal without the Python run's bundle has nothing to replay: the Drive reads were the check
    let bundle = match bundle {
        Some(b) => b,
        None if ctx.rehearse => return Ok(0),
        None => Value::Null,
    };
    // the OMSGuru session: the live one, or the replay of the Python run's readings (after one real read of the rack)
    let live;
    let replay;
    let oms: &dyn Oms = if ctx.rehearse {
        let s = login()?;
        let now = as_qty(s.rack_stock(&rack)?);
        ctx.fact_private("result.rack_after", qty_json(&now));
        replay = Replay::of(&bundle, &rack, today, Some(ctx))?;
        &replay
    } else {
        live = Live {
            s: login()?,
            warehouse: warehouse.clone(),
            rack: rack.clone(),
            ctx,
        };
        &live
    };
    if ctx.dry_run {
        let now = oms.rack()?;
        let out = to_remove(&added, &now);
        let rest: Qty = now.iter().map(|(k, n)| (k.clone(), n - get(&out, k))).collect();
        let plan = to_add(&wanted, &rest);
        ctx.fact_private(
            "dry",
            json!({"rack": qty_json(&now), "remove": qty_json(&out), "rest": qty_json(&rest), "add": qty_json(&plan)}),
        );
        println!(
            "DRY RUN {rack}: last stock of {}: {} put in, {} to remove ({} SKUs); to add {} ({} SKUs). Nothing changed.",
            last_day.map_or("-".to_string(), |d| d.to_string()),
            commas(sum(&added)),
            commas(sum(&out)),
            out.len(),
            commas(sum(&plan)),
            plan.len()
        );
        return Ok(0);
    }
    let record = if have.contains_key(REMOVED) {
        let day = done.as_ref().context("today's folder")?;
        match day.download(REMOVED, &work.join(REMOVED))? {
            Some(p) => Some(read_removed(&p)?),
            None => None,
        }
    } else {
        None
    };
    let r = Run {
        ctx,
        oms,
        rack: rack.clone(),
        today,
    };
    let before = Before {
        last: last_day,
        added,
        earlier,
        record,
    };
    let text = normal_day(&r, &records, &wanted, before)?;
    ctx.send(&text)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(name: &str) -> Value {
        let path = ultron_core::config::project_root()
            .join("rust/fixtures/golden/shadow")
            .join(format!("{name}.json"));
        serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
    }

    fn q(v: &Value) -> Qty {
        qty_of(v).expect("qty")
    }

    /// The whole normal day on the Python run's readings gives Python's removal, ADD, notes and text.
    fn replays(name: &str) {
        let b = golden(name);
        let ctx = Ctx::for_test("stock-update", true);
        let today = parse_date(b["today"].as_str().expect("today")).expect("date");
        let replay = Replay::of(&b, "READY-STOCK", today, None).expect("replay");
        let run = Run {
            ctx: &ctx,
            oms: &replay,
            rack: "READY-STOCK".into(),
            today,
        };
        let written = RefCell::new(vec![]);
        let records = |name: &str, sheets: &[Sheet]| -> Result<()> {
            written.borrow_mut().push((name.to_string(), sheets.len()));
            Ok(())
        };
        let wanted = q(&b["wanted"]);
        let before = Before {
            last: b["last"].as_str().and_then(parse_date),
            added: q(&b["added"]),
            earlier: None,
            record: None,
        };
        let text = normal_day(&run, &records, &wanted, before).expect("normal day");
        let res = &b["result"];
        assert_eq!(text, res["text"].as_str().expect("text"), "{name}");
        let facts = ctx.facts_for_test();
        for k in ["added", "removed", "put_in", "failed", "notes", "missing"] {
            assert_eq!(facts[&format!("result.{k}")], res[k], "{name}: {k}");
        }
        assert_eq!(facts["remove_plan"], b["remove_plan"], "{name}");
        assert_eq!(facts["add"], b["add"], "{name}");
        assert!(replay.racks.borrow().is_empty(), "{name}: every reading used");
        let names: Vec<String> = written.borrow().iter().map(|(n, _)| n.clone()).collect();
        let expect: Vec<&str> = if q(&b["added"]).is_empty() {
            vec![REMOVED, ADDED]
        } else {
            vec![REMOVED, REMOVED, ADDED]
        };
        assert_eq!(names, expect, "{name}");
    }

    #[test]
    fn a_normal_day_replays_as_python() {
        replays("stock_update");
    }

    #[test]
    fn a_first_day_replays_as_python() {
        replays("stock_update_first");
    }

    #[test]
    fn records_read_back_as_written() {
        let dir = std::env::temp_dir().join(format!("ultron-stock-update-{}", std::process::id()));
        let added: Qty = vec![("A-1".into(), 3), ("B-2".into(), 2)];
        let start: Qty = vec![("A-1".into(), 2), ("B-2".into(), 2), ("C".into(), 9)];
        let path = dir.join(REMOVED);
        write_sheets(
            &path,
            &[removed_sheet(&added, &start, &Qty::new(), "13-12-2026", PLANNED)],
            &Options::default(),
        )
        .expect("write");
        let (a, s, r, finished) = read_removed(&path).expect("read");
        assert_eq!(a, added);
        assert_eq!(s, vec![("A-1".to_string(), 2), ("B-2".to_string(), 2)]);
        assert!(r.is_empty() && !finished);
        assert_eq!(put_in_on(&path).expect("on"), "13-12-2026");
        write_sheets(
            &path,
            &[removed_sheet(&added, &start, &vec![("A-1".into(), 2)], "", DONE)],
            &Options::default(),
        )
        .expect("write");
        let (_, _, r, finished) = read_removed(&path).expect("read");
        assert_eq!(r, vec![("A-1".to_string(), 2)]);
        assert!(finished);
        assert_eq!(put_in_on(&path).expect("on"), "");

        let path = dir.join(CHANGED);
        let was: Qty = vec![("A".into(), 5), ("B".into(), 2)];
        let goal: Qty = vec![("A".into(), 3), ("C".into(), 4)];
        let plan: Qty = vec![("A".into(), 2), ("B".into(), 2)];
        write_sheets(
            &path,
            &[changed_sheet(&was, &goal, &was, &plan, PLANNED)],
            &Options::default(),
        )
        .expect("write");
        let (w, g, s, o) = read_changed(&path).expect("read").expect("broken");
        assert_eq!(
            w,
            vec![("A".to_string(), 5), ("B".to_string(), 2), ("C".to_string(), 0)]
        );
        assert_eq!(
            g,
            vec![("A".to_string(), 3), ("B".to_string(), 0), ("C".to_string(), 4)]
        );
        assert_eq!(
            s,
            vec![("A".to_string(), 5), ("B".to_string(), 2), ("C".to_string(), 0)]
        );
        assert_eq!(o, plan);
        write_sheets(
            &path,
            &[changed_sheet(&was, &goal, &was, &plan, DONE)],
            &Options::default(),
        )
        .expect("write");
        assert!(read_changed(&path).expect("read").is_none());

        let path = dir.join(ADDED);
        let failed = vec![("C".to_string(), "SKU not found".to_string())];
        write_sheets(&path, &added_sheets(&was, &goal, &failed), &Options::default()).expect("write");
        assert_eq!(read_list(&path, true).expect("list"), was);
        assert_eq!(sheet_names(&path).expect("names"), vec!["STOCK ADD", "NOT ADDED"]);
        std::fs::remove_dir_all(dir).ok();
    }

    /// A second run the same day: the list lowered one SKU, raised one and added one.
    #[test]
    fn a_changed_list_moves_only_the_change() {
        struct Fake {
            racks: RefCell<VecDeque<Qty>>,
            imports: RefCell<Vec<(String, Qty)>>,
            made: Flag<bool>,
        }
        impl Oms for Fake {
            fn rack(&self) -> Result<Qty> {
                self.racks.borrow_mut().pop_front().context("no reading")
            }
            fn import(&self, _name: &str, action: &str, qty: &Qty) -> Result<(String, BTreeMap<String, String>)> {
                self.imports.borrow_mut().push((action.into(), qty.clone()));
                self.made.set(action == "ADD");
                Ok((String::new(), BTreeMap::new()))
            }
            fn putaways(&self) -> Result<Vec<Putaway>> {
                Ok(if self.made.get() {
                    vec![Putaway {
                        id: "7".into(),
                        name: "2026-12-18-bulk_inventory".into(),
                        status: "Pending".into(),
                    }]
                } else {
                    vec![]
                })
            }
            fn putaway_lines(&self, _id: &str) -> Result<Vec<((String, String), i64)>> {
                let i = self.imports.borrow();
                Ok(i.last()
                    .map(|(_, q)| {
                        q.iter()
                            .map(|(s, n)| (("READY-STOCK".to_string(), s.clone()), *n))
                            .collect()
                    })
                    .unwrap_or_default())
            }
            fn complete(&self, _id: &str) -> Result<()> {
                Ok(())
            }
            fn sleep(&self, _seconds: u64) {}
        }
        let was: Qty = vec![("A".into(), 5), ("B".into(), 2)];
        let goal: Qty = vec![("A".into(), 3), ("B".into(), 4), ("C".into(), 1)];
        let fake = Fake {
            racks: RefCell::new(VecDeque::from(vec![
                vec![("A".to_string(), 5), ("B".to_string(), 1)], // start
                vec![("A".to_string(), 5), ("B".to_string(), 1)], // the removal's first reading
                vec![("A".to_string(), 3), ("B".to_string(), 1)], // after the REMOVE
                vec![("A".to_string(), 3), ("B".to_string(), 1)], // before the ADD
            ])),
            imports: RefCell::new(vec![]),
            made: Flag::new(false),
        };
        let ctx = Ctx::for_test("stock-update", true);
        let today = NaiveDate::from_ymd_opt(2026, 12, 18).expect("day");
        let run = Run {
            ctx: &ctx,
            oms: &fake,
            rack: "READY-STOCK".into(),
            today,
        };
        let records = |_: &str, _: &[Sheet]| -> Result<()> { Ok(()) };
        let text = changed_day(&run, &records, was, &goal, None).expect("change");
        assert_eq!(
            *fake.imports.borrow(),
            vec![
                ("REMOVE".to_string(), vec![("A".to_string(), 2)]),
                ("ADD".to_string(), vec![("B".to_string(), 3), ("C".to_string(), 1)]),
            ]
        );
        assert_eq!(
            text,
            "📦 <b>Stock update · 18 Dec 2026</b>\n\nMASTER-SKU.xlsx changed since today's run, the rack now follows it:\n\
             ➖ Removed: <b>2</b> pieces, 1 SKUs\n➕ Added: <b>4</b> pieces, 2 SKUs\n\n\
             📁 Drive: AGENT WORK / STOCK UPDATE / 2026 / DECEMBER / 18-12-2026"
        );
    }
}
