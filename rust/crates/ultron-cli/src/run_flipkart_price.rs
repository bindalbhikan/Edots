//! `ultron run flipkart-price` (workings/flipkart_price/pipeline.py, on request): every active listing's bank
//! settlement brought to the owner's Final TP. The Final TP file (the newest .xlsx in Drive AGENT WORK > FLIPKART >
//! PRICE UPDATE, or `--file`) is matched FSN-wise with Seller Hub's active listings; each listing off its TP is moved
//! toward it in the steps Flipkart takes (the shadow's rules, `ultron_sales::flipkart_price`: +20% / -30% a step, two
//! increases a day, the reverse calculator, the forward search and the nearby tries in a fee-slab gap, the Rs 109
//! floor, the 90% discount limit, a refused step read for the listing's own limit). Every price write goes through
//! [`Live`] (an outward step). The run's workbook (Listings, Steps, Not live) and its meta are written to
//! output/flipkart-price, where the GitHub matrix's report job (`--merge`, Python) joins the parts. A run of one part
//! writes the day's pairs into the TP update master on Drive (AGENT WORK > FLIPKART > TP UPDATE MASTER) and sends the
//! message and the master (or, in a dry run, the run's workbook) on Telegram.
//!
//! A rehearsal runs after the Python run has changed the prices. It reads the Final TP file and Seller Hub itself
//! (the targets compared; the live settlements read back against the ones the Python run left; the first calculator
//! call asked again, read only), then replays the run on the listings the Python run read with the answers it got
//! ([`Tape`]: every calculator answer and every update's answer; no price is written), and compares the meta counts,
//! the FSNs not live, the calculator calls, the updates, both sheets and the message. It writes no part file (the
//! report job would count it) and holds the master's upload back, checking its own write of the day against the
//! master the Python run put on Drive.
//!
//! Not in Rust (exit 2, Python runs it): `--merge` (the report job) and `--no-telegram` (Python still changes prices
//! and the master with it).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, NaiveDateTime};
use serde_json::{Map, Value, json};
use ultron_core::config::num;
use ultron_core::drive::{Drive, XLSX, agent_folder};
use ultron_core::telegram::esc;
use ultron_core::xlsx::{Cell, Options, Sheet, write_sheets};
use ultron_portals::flipkart::FlipkartClient;
use ultron_sales::flipkart_price::{self, Answers, Item, SUMMARY, Tape};
use ultron_workings::shadow_kit::py_str;

use crate::run::{Ctx, cell, python_bundle};
use crate::run_flipkart_calc::{fetch_target_file, read_targets};

/// What the rules read of a calculator answer (Python `CALC_KEYS`).
const CALC_KEYS: [&str; 3] = ["selling_price", "settlement_value", "settlement_status"];
/// What the rules read of a listing (Python `LISTING_KEYS`).
const LISTING_KEYS: [&str; 7] = ["product_id", "sku_id", "listing_id", "vertical", "esp", "ssp", "mrp"];

/// `text[:n]` in characters.
fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// A calculator answer as the Python run records it: the keys the rules read (Python `Taped.calculator`).
fn got_of(rows: &[Value], ans: &HashMap<String, Value>) -> Value {
    let mut got = Map::new();
    for row in rows {
        let lid = row.get("listing_id").map(py_str).unwrap_or_default();
        let a = ans.get(&lid).cloned().unwrap_or(Value::Null);
        let v = match &a {
            Value::Object(o) => Value::Object(
                CALC_KEYS
                    .iter()
                    .map(|k| ((*k).to_string(), o.get(*k).cloned().unwrap_or(Value::Null)))
                    .collect(),
            ),
            other => other.clone(),
        };
        got.insert(lid, v);
    }
    Value::Object(got)
}

/// Seller Hub itself: the calculator and the settlement update (CHANGES THE LIVE PRICE, an outward step).
struct Live<'a> {
    ctx: &'a Ctx,
    client: &'a FlipkartClient,
    tier: String,
    user: String,
    calls: Vec<Value>,
    updates: Vec<Value>,
}

impl Answers for Live<'_> {
    fn calculator(&mut self, rows: Vec<Value>) -> Result<HashMap<String, Value>> {
        let ans: HashMap<String, Value> = self.client.calculator(&rows, &self.tier, 50)?.into_iter().collect();
        self.calls.push(json!([rows, got_of(&rows, &ans)]));
        Ok(ans)
    }

    fn update(&mut self, asked: Value) -> (Value, String) {
        let g = |i: usize| asked.get(i).cloned().unwrap_or(Value::Null);
        let (sku, fsn, mrp) = (py_str(&g(0)), py_str(&g(1)), g(2));
        let (sp, esp) = (g(3).as_i64().unwrap_or(0), g(4).as_i64().unwrap_or(0));
        let failure = |why: &str| json!({"status": "FAILURE", "errors": [{"description": why}]});
        if self.ctx.holding() {
            self.ctx
                .hold(json!({"kind": "flipkart price", "sku": sku, "price": sp, "settlement": esp}));
            self.updates.push(json!([asked, {"error": "held back (rehearsal)"}]));
            return (failure("held back (rehearsal)"), String::new());
        }
        self.ctx.outward();
        match self.client.update_settlement(&sku, &fsn, &mrp, sp, esp, &self.user) {
            Ok(ans) => {
                let repr = head(&ultron_portals::util::py_repr(&ans), 200);
                self.updates.push(json!([asked, {"answer": ans, "repr": repr}]));
                (ans, repr)
            }
            Err(e) => {
                let why = head(&e.to_string(), 200);
                self.updates.push(json!([asked, {"error": why}]));
                (failure(&why), String::new())
            }
        }
    }
}

/// The Python run's recording answering, with the calls kept as the Python run records them.
struct Replay {
    tape: Tape,
    calls: Vec<Value>,
}

impl Answers for Replay {
    fn calculator(&mut self, rows: Vec<Value>) -> Result<HashMap<String, Value>> {
        let ans = self.tape.calculator(rows.clone())?;
        self.calls.push(json!([rows, got_of(&rows, &ans)]));
        Ok(ans)
    }

    fn update(&mut self, asked: Value) -> (Value, String) {
        self.tape.update(asked)
    }
}

/// `--part I/N`: (I, N), I from 1 to N.
pub(crate) fn part_of(text: &str) -> Option<(i64, i64)> {
    let (i, n) = text.split_once('/')?;
    let (i, n) = (i.trim().parse::<i64>().ok()?, n.trim().parse::<i64>().ok()?);
    (1 <= i && i <= n).then_some((i, n))
}

/// Python's `json.dumps` of the part's meta (its keys in Python's order).
fn meta_json(meta: &Value) -> String {
    let keys = [
        "started", "file", "fsns", "matched", "todo", "reached", "moved", "dry_run", "part", "parts",
    ];
    let ascii = |s: &str| {
        let mut out = String::from("\"");
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                    let mut buf = [0u16; 2];
                    for u in c.encode_utf16(&mut buf) {
                        out.push_str(&format!("\\u{u:04x}"));
                    }
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    let item = |v: &Value| match v {
        Value::String(s) => ascii(s),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        other => other.to_string(),
    };
    let parts: Vec<String> = keys
        .iter()
        .map(|k| format!("\"{k}\": {}", item(meta.get(*k).unwrap_or(&Value::Null))))
        .collect();
    format!("{{{}}}", parts.join(", "))
}

/// The Steps sheet's columns: every key in the order it first appears (Python `frame`).
fn step_columns(steps: &[Vec<(String, Value)>]) -> Vec<String> {
    let mut cols: Vec<String> = Vec::new();
    for row in steps {
        for (k, _) in row {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    cols
}

/// `write_run`: the run's workbook (Listings, Steps, Not live).
fn write_run(out: &Path, summary: &[Vec<Value>], steps: &[Vec<(String, Value)>], not_live: &[String]) -> Result<()> {
    let cols = step_columns(steps);
    let sheets = [
        Sheet {
            name: "Listings".into(),
            headers: if summary.is_empty() {
                Vec::new()
            } else {
                SUMMARY.iter().map(|c| (*c).to_string()).collect()
            },
            rows: summary.iter().map(|r| r.iter().map(cell).collect()).collect(),
        },
        Sheet {
            name: "Steps".into(),
            headers: cols.clone(),
            rows: steps
                .iter()
                .map(|r| {
                    cols.iter()
                        .map(|c| r.iter().find(|(k, _)| k == c).map_or(Cell::Empty, |(_, v)| cell(v)))
                        .collect()
                })
                .collect(),
        },
        Sheet {
            name: "Not live".into(),
            headers: vec!["FSN not live on Flipkart".into()],
            rows: not_live.iter().map(|f| vec![Cell::Text(f.clone())]).collect(),
        },
    ];
    write_sheets(
        out,
        &sheets,
        &Options {
            bold_header: true,
            ..Options::default()
        },
    )?;
    Ok(())
}

// ------------------------------------------------------------------ the TP update master (master.py)

/// The TP update master (workings/flipkart_price/master.py): one sheet per month (NOV-26 ...), FSN | SKU | Final TP |
/// per day Old TP / New TP. The workbook is read whole and written again in master.py's layout (merged heads, fill,
/// widths, panes), which is the only layout the file has: master.py made every sheet of it.
pub(crate) mod tp_master {
    use super::*;
    use ultron_core::xlsx::rust_xlsxwriter::{Color, Format, FormatAlign, FormatPattern, Workbook};
    use ultron_core::xlsx::{read_grid, sheet_names};

    pub const FOLDER: [&str; 2] = ["FLIPKART", "TP UPDATE MASTER"];
    pub const NAME: &str = "FLIPKART TP UPDATE MASTER.xlsx";

    /// One listing's day: {fsn, sku, tp, old, new}.
    pub struct Pair {
        pub fsn: String,
        pub sku: Value,
        pub tp: i64,
        pub old: i64,
        pub new: i64,
    }

    /// A sheet's cells, row by row from A1 (0-based).
    pub type Grid = Vec<Vec<Cell>>;

    pub fn sheet_name(day: NaiveDate) -> String {
        day.format("%b-%y").to_string().to_uppercase()
    }

    fn at(g: &Grid, r: usize, c: usize) -> &Cell {
        g.get(r - 1).and_then(|row| row.get(c - 1)).unwrap_or(&Cell::Empty)
    }

    fn put(g: &mut Grid, r: usize, c: usize, v: Cell) {
        while g.len() < r {
            g.push(Vec::new());
        }
        let row = &mut g[r - 1];
        while row.len() < c {
            row.push(Cell::Empty);
        }
        row[c - 1] = v;
    }

    fn blank(c: &Cell) -> bool {
        matches!(c, Cell::Empty) || matches!(c, Cell::Text(t) if t.is_empty())
    }

    /// Python's `str()` of a cell as openpyxl reads it (a whole number stored as a number reads as an int).
    fn text(c: &Cell) -> String {
        match c {
            Cell::Empty => "None".into(),
            Cell::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 => format!("{f:.0}"),
            other => other.text(),
        }
    }

    /// Every sheet of the workbook at `path`, in order.
    pub fn read(path: &Path) -> Result<Vec<(String, Grid)>> {
        sheet_names(path)?
            .into_iter()
            .map(|n| Ok((n.clone(), read_grid(path, &n)?)))
            .collect()
    }

    fn month_key(title: &str) -> (i32, u32) {
        NaiveDate::parse_from_str(&format!("01-{}", title.to_lowercase()), "%d-%b-%y").map_or(
            (i32::MAX, u32::MAX),
            |d| {
                use chrono::Datelike;
                (d.year(), d.month())
            },
        )
    }

    /// `update`: the day's pair for every row (Old TP kept from the day's first run, New TP replaced); rows added
    /// at the end of the month's sheet the first time. The rows written.
    pub fn update(sheets: &mut Vec<(String, Grid)>, day: NaiveDate, rows: &[Pair]) -> usize {
        let name = sheet_name(day);
        let at_sheet = match sheets.iter().position(|(n, _)| *n == name) {
            Some(i) => i,
            None => {
                let g: Grid = vec![vec![
                    Cell::Text("FSN".into()),
                    Cell::Text("SKU".into()),
                    Cell::Text("Final TP".into()),
                ]];
                sheets.push((name, g));
                sheets.len() - 1
            }
        };
        let g = &mut sheets[at_sheet].1;
        let label = day.format("%d-%m-%Y").to_string();
        let mut col = 4;
        let col = loop {
            let c = at(g, 1, col);
            if blank(c) {
                put(g, 1, col, Cell::Text(label.clone()));
                put(g, 2, col, Cell::Text("Old TP".into()));
                put(g, 2, col + 1, Cell::Text("New TP".into()));
                break col;
            }
            if text(c) == label {
                break col;
            }
            col += 2;
        };
        let mut place: HashMap<(String, String), usize> = HashMap::new();
        for r in 3..=g.len() {
            if !blank(at(g, r, 2)) {
                place.insert((text(at(g, r, 1)), text(at(g, r, 2))), r);
            }
        }
        let mut nxt = place.values().copied().max().unwrap_or(2) + 1;
        for x in rows {
            let key = (x.fsn.clone(), py_str(&x.sku));
            let r = match place.get(&key) {
                Some(&r) => r,
                None => {
                    let r = nxt;
                    place.insert(key, r);
                    nxt += 1;
                    put(g, r, 1, Cell::Text(x.fsn.clone()));
                    put(g, r, 2, cell(&x.sku));
                    r
                }
            };
            put(g, r, 3, Cell::Int(x.tp));
            if blank(at(g, r, col)) {
                put(g, r, col, Cell::Int(x.old));
            }
            put(g, r, col + 1, Cell::Int(x.new));
        }
        sheets.sort_by_key(|(n, _)| month_key(n));
        rows.len()
    }

    fn write_cell(
        ws: &mut ultron_core::xlsx::rust_xlsxwriter::Worksheet,
        r: u32,
        c: u16,
        v: &Cell,
        fmt: Option<&Format>,
    ) -> Result<()> {
        let plain = Format::new();
        let f = fmt.unwrap_or(&plain);
        match v {
            Cell::Empty => {}
            Cell::Bool(b) => {
                ws.write_boolean_with_format(r, c, *b, f)?;
            }
            #[allow(clippy::cast_precision_loss)]
            Cell::Int(i) => {
                ws.write_number_with_format(r, c, *i as f64, f)?;
            }
            Cell::Float(x) => {
                ws.write_number_with_format(r, c, *x, f)?;
            }
            Cell::Text(s) => {
                ws.write_string_with_format(r, c, s, f)?;
            }
            other => {
                ws.write_string_with_format(r, c, other.text(), f)?;
            }
        }
        Ok(())
    }

    /// The workbook written in master.py's layout.
    pub fn write(path: &Path, sheets: &[(String, Grid)]) -> Result<()> {
        let head = Format::new()
            .set_bold()
            .set_background_color(Color::RGB(0xDD_EB_F7))
            .set_pattern(FormatPattern::Solid)
            .set_align(FormatAlign::Center)
            .set_align(FormatAlign::VerticalCenter);
        let mut wb = Workbook::new();
        for (name, g) in sheets {
            let ws = wb.add_worksheet();
            ws.set_name(name)?;
            for col in 1..=3u16 {
                let v = at(g, 1, usize::from(col));
                ws.merge_range(0, col - 1, 1, col - 1, "", &head)?;
                write_cell(ws, 0, col - 1, v, Some(&head))?;
            }
            let mut col = 4usize;
            while !blank(at(g, 1, col)) {
                let c = u16::try_from(col - 1)?;
                ws.merge_range(0, c, 0, c + 1, "", &head)?;
                write_cell(ws, 0, c, at(g, 1, col), Some(&head))?;
                write_cell(ws, 1, c, at(g, 2, col), Some(&head))?;
                write_cell(ws, 1, c + 1, at(g, 2, col + 1), Some(&head))?;
                ws.set_column_width(c, 9)?;
                ws.set_column_width(c + 1, 9)?;
                col += 2;
            }
            for (r, row) in g.iter().enumerate().skip(2) {
                for (c, v) in row.iter().enumerate() {
                    write_cell(ws, u32::try_from(r)?, u16::try_from(c)?, v, None)?;
                }
            }
            ws.set_column_width(0, 20)?;
            ws.set_column_width(1, 26)?;
            ws.set_column_width(2, 10)?;
            ws.set_freeze_panes(2, 3)?;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        wb.save(path)?;
        Ok(())
    }
}

/// `master.sync`: the TP update master downloaded (when there), the day written, put back. (local path, link; the
/// link empty when the upload was held back). A rehearsal checks its write of the day against the master the Python
/// run left on Drive.
fn sync_master(ctx: &Ctx, day: NaiveDate, rows: &[tp_master::Pair], dest: &Path) -> Result<(PathBuf, String)> {
    let drive = Drive::connect().context("Drive")?;
    let shown = format!("AGENT WORK/{}", tp_master::FOLDER.join("/"));
    let folder = agent_folder(&drive, &tp_master::FOLDER, !ctx.holding())?;
    let path = dest.join(tp_master::NAME);
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    let mut sheets = match &folder {
        Some(f) => match f.download(tp_master::NAME, &path)? {
            Some(p) => tp_master::read(&p)?,
            None => Vec::new(),
        },
        None if ctx.holding() => Vec::new(),
        None => bail!("Drive folder {shown} not found"),
    };
    let before = sheets.clone();
    let n = tp_master::update(&mut sheets, day, rows);
    if ctx.rehearse {
        let name = tp_master::sheet_name(day);
        let pick = |s: &[(String, tp_master::Grid)]| s.iter().find(|(n, _)| *n == name).map(|(_, g)| g.clone());
        let same = pick(&before).is_some() && pick(&before) == pick(&sheets);
        println!(
            "rehearsal {} TP update master read back: {}",
            ctx.bot,
            if same { "same" } else { "differs" }
        );
    }
    tp_master::write(&path, &sheets)?;
    println!("TP update master: {n} listings written for {day}");
    let link = match &folder {
        Some(f) => ctx
            .put_drive(f, &path, XLSX, &shown)?
            .map(|id| format!("https://drive.google.com/file/d/{id}/view"))
            .unwrap_or_default(),
        None => {
            ctx.hold(json!({"kind": "drive", "name": tp_master::NAME, "folder": shown}));
            String::new()
        }
    };
    Ok((path, link))
}

/// The settlements the Python run left, read back live: (same, compared) over its listings (Settlement now / Price
/// now by FSN and SKU).
fn read_back(theirs: &Value, live: &[Value]) -> (usize, usize) {
    let summary = &theirs["summary"];
    let cols: Vec<&str> = summary["columns"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let col = |n: &str| cols.iter().position(|c| *c == n);
    let (Some(f), Some(s), Some(e), Some(p)) = (col("FSN"), col("SKU"), col("Settlement now"), col("Price now")) else {
        return (0, 0);
    };
    let by: HashMap<(String, String), (Value, Value)> = live
        .iter()
        .map(|x| {
            let g = |k: &str| x.get(k).cloned().unwrap_or(Value::Null);
            (
                (py_str(&g("product_id")).to_uppercase(), py_str(&g("sku_id"))),
                (g("esp"), g("ssp")),
            )
        })
        .collect();
    let (mut same, mut n) = (0, 0);
    for row in summary["rows"].as_array().into_iter().flatten() {
        let g = |i: usize| row.get(i).cloned().unwrap_or(Value::Null);
        n += 1;
        let key = (py_str(&g(f)), py_str(&g(s)));
        let num = |v: &Value| v.as_f64();
        if by
            .get(&key)
            .is_some_and(|(esp, ssp)| num(esp) == num(&g(e)) && num(ssp) == num(&g(p)))
        {
            same += 1;
        }
    }
    (same, n)
}

/// workings/flipkart_price/pipeline.py `run` and `report` (one part).
#[allow(clippy::too_many_lines)]
pub fn run(ctx: &Ctx) -> Result<u8> {
    let Some((part, parts)) = part_of(ctx.opts.get("part").map_or("1/1", String::as_str)) else {
        println!("rust run flipkart-price: --part must be I/N with I from 1 to N (Python runs it)");
        return Ok(2);
    };
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let theirs = bundle.as_ref().and_then(|b| b.get("price")).cloned();
    if ctx.rehearse && theirs.is_none() {
        println!(
            "rehearsal {}: no Python bundle (the listings and answers the Python run had are needed): nothing done",
            ctx.bot
        );
        return Ok(0);
    }
    let started: NaiveDateTime = theirs
        .as_ref()
        .and_then(|t| t["meta"]["started"].as_str())
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").ok())
        .unwrap_or_else(|| Local::now().naive_local());
    let started_text = started.format("%Y-%m-%d %H:%M").to_string();
    let work = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;
    let path = match &ctx.file {
        Some(f) => PathBuf::from(f),
        None => fetch_target_file(&Drive::connect().context("Drive")?, &work)?,
    };
    let targets = read_targets(&path)?;
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    println!("Final TP file {file}: {} FSNs", targets.len());
    let pairs = |t: &[(String, i64)]| json!(t.iter().map(|(f, tp)| json!([f, tp])).collect::<Vec<_>>());
    ctx.fact_private("/price/targets", pairs(&targets));

    let mut client = FlipkartClient::live()?;
    let tier = client.tier()?;
    let user = client.seller_name()?;
    let listings = client.listings("ACTIVE", 100, true)?;
    let project = |x: &Value| {
        Value::Object(
            LISTING_KEYS
                .iter()
                .map(|k| ((*k).to_string(), x.get(*k).cloned().unwrap_or(Value::Null)))
                .collect(),
        )
    };
    let dry = ctx.dry_run;
    let max_steps = num("FK_PRICE_MAX_STEPS", 6);
    #[allow(clippy::cast_possible_wrap)]
    let limit = ctx.limit as i64;
    let v = match &theirs {
        // a rehearsal replays the run on what the Python run read (its listings have moved since)
        Some(t) => {
            let (same, n) = read_back(t, &listings);
            println!(
                "rehearsal {} settlements read back: {same} of {n} listings as the Python run left them",
                ctx.bot
            );
            let mut v = t.clone();
            v["meta"]["file"] = json!(file);
            v
        }
        None => json!({
            "meta": {"started": started_text, "file": file, "dry_run": dry, "part": part, "parts": parts},
            "targets": pairs(&targets),
            "limit": limit,
            "max_steps": max_steps,
            "listings": listings.iter().map(project).collect::<Vec<_>>(),
        }),
    };
    let meta_in = v["meta"].clone();
    let (dry, part, parts) = (
        meta_in["dry_run"].as_bool().unwrap_or(dry),
        meta_in["part"].as_i64().unwrap_or(part),
        meta_in["parts"].as_i64().unwrap_or(parts),
    );

    let (out, calls, updates) = match &bundle {
        Some(b) => {
            // the first calculator call asked again (read only): Rust's own call against the answer Python got
            if let Some(first) = b["calls"].as_array().and_then(|c| c.first()) {
                let rows: Vec<Value> = first[0].as_array().cloned().unwrap_or_default();
                match client.calculator(&rows, &tier, 50) {
                    Ok(ans) => {
                        let ans: HashMap<String, Value> = ans.into_iter().collect();
                        let same = got_of(&rows, &ans) == first[1];
                        println!(
                            "rehearsal {} calculator read back: {}",
                            ctx.bot,
                            if same { "same" } else { "differs" }
                        );
                    }
                    Err(e) => println!("rehearsal {} calculator read back: failed ({e})", ctx.bot),
                }
            }
            let raw = b.as_object().cloned().unwrap_or_default();
            let mut replay = Replay {
                tape: Tape::new(&raw),
                calls: Vec::new(),
            };
            let out = flipkart_price::rebuild(&v, None, &mut replay)?;
            if !replay.tape.sent.is_empty() {
                ctx.hold(json!({"kind": "flipkart prices", "updates": replay.tape.sent.len(), "replayed": true}));
            }
            let updates: Vec<Value> = replay
                .tape
                .sent
                .iter()
                .zip(&replay.tape.answered)
                .map(|(a, r)| json!([a, r]))
                .collect();
            (out, replay.calls, updates)
        }
        None => {
            let mut live = Live {
                ctx,
                client: &client,
                tier: tier.clone(),
                user,
                calls: Vec::new(),
                updates: Vec::new(),
            };
            let out = flipkart_price::rebuild(&v, None, &mut live)?;
            (out, live.calls, live.updates)
        }
    };
    let todo: &[Item] = &out.todo;
    let reached = todo.iter().filter(|it| it.esp == it.tp).count();
    let moved = todo.iter().filter(|it| it.steps > 0 && it.esp != it.tp).count();
    let left = todo.len() - reached;
    let fsns = v["targets"].as_array().map_or(0, Vec::len);
    println!(
        "Listings at TP: {}, to change: {}, FSNs not live: {}",
        out.matched,
        todo.len(),
        out.not_live.len()
    );
    let meta = json!({"started": meta_in["started"], "file": meta_in["file"], "fsns": fsns, "matched": out.matched,
                      "todo": todo.len(), "reached": reached, "moved": moved, "dry_run": dry, "part": part,
                      "parts": parts});
    let step_pairs: Vec<Value> = out
        .steps
        .iter()
        .map(|r| json!(r.iter().map(|(k, x)| json!([k, x])).collect::<Vec<_>>()))
        .collect();
    ctx.fact("/price/meta", meta.clone());
    ctx.fact_private("/price/not_live", json!(out.not_live));
    ctx.fact_private("/price/steps", json!(step_pairs));
    ctx.fact("/price/step_columns", json!(step_columns(&out.steps)));
    ctx.fact(
        "/price/summary/columns",
        json!(if out.summary.is_empty() {
            Vec::new()
        } else {
            SUMMARY.to_vec()
        }),
    );
    ctx.fact_private("/price/summary/rows", json!(out.summary));
    ctx.fact_private("calls", json!(calls));
    ctx.fact_private("updates", json!(updates));

    // the run's workbook and meta: what the matrix's report job joins (a rehearsal writes no part file)
    let tag = if parts > 1 {
        format!(" part {part} of {parts}")
    } else {
        String::new()
    };
    let book = if ctx.rehearse {
        work.join("Flipkart Final TP update rehearsal.xlsx")
    } else {
        let dir = std::env::var("ULTRON_OUTPUT")
            .map_or_else(|_| PathBuf::from("output"), PathBuf::from)
            .join("flipkart-price");
        dir.join(format!(
            "Flipkart Final TP update {}{tag}.xlsx",
            started.format("%Y-%m-%d %H%M")
        ))
    };
    write_run(&book, &out.summary, &out.steps, &out.not_live)?;
    if !ctx.rehearse {
        std::fs::write(book.with_extension("json"), meta_json(&meta))?;
    }
    println!("Written {}", book.display());
    if parts > 1 {
        println!("Part {part} of {parts} done: {reached} at TP, {moved} moved, {left} left");
        return Ok(0);
    }

    // the TP update master: written after a run that changed prices, sent instead of the run's workbook
    let mut send = book.clone();
    let mut master_line: Option<String> = None;
    if !dry && !ctx.no_upload && !out.summary.is_empty() {
        let rows: Vec<tp_master::Pair> = todo
            .iter()
            .map(|it| tp_master::Pair {
                fsn: it.fsn.clone(),
                sku: it.sku.clone(),
                tp: it.tp,
                old: it.start_esp,
                new: it.esp,
            })
            .collect();
        master_line = Some(match sync_master(ctx, started.date(), &rows, &work) {
            Ok((p, link)) => {
                send = p;
                format!("📒 <a href=\"{link}\">TP update master</a>")
            }
            Err(e) => {
                eprintln!("WARNING TP update master not updated: {e:#}");
                format!("⚠️ TP update master not updated ({})", esc(&head(&e.to_string(), 80)))
            }
        });
        // a rehearsal's message carries the Python run's line (its upload is the one on Drive)
        if let Some(m) = bundle.as_ref().and_then(|b| b["report"]["master"].as_str()) {
            master_line = Some(m.to_string());
        }
    }
    let master_value = master_line.as_ref().map(|m| json!(m));
    let text = flipkart_price::message(&meta, todo, out.matched, &out.not_live, master_value.as_ref());
    ctx.fact("/report/text", json!(text));
    ctx.fact("/report/master", master_value.unwrap_or(Value::Null));
    ctx.send(&text)?;
    ctx.send_file(
        &send,
        if send == book {
            "Flipkart Final TP update"
        } else {
            "Flipkart TP update master"
        },
    )?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(name: &str) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/golden/{name}")),
            )
            .expect("golden"),
        )
        .expect("json")
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ultron-fk-price-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        d
    }

    #[test]
    fn parts_read_like_python() {
        assert_eq!(part_of("2/5"), Some((2, 5)));
        assert_eq!(part_of("1/1"), Some((1, 1)));
        assert_eq!(part_of("6/5"), None);
        assert_eq!(part_of("0/5"), None);
        assert_eq!(part_of("x"), None);
    }

    #[test]
    fn meta_dumped_like_python() {
        let meta = json!({"started": "2026-12-15 11:05", "file": "Final TP é.xlsx", "fsns": 17, "matched": 1,
                          "todo": 15, "reached": 4, "moved": 5, "dry_run": false, "part": 1, "parts": 5});
        assert_eq!(
            meta_json(&meta),
            "{\"started\": \"2026-12-15 11:05\", \"file\": \"Final TP \\u00e9.xlsx\", \"fsns\": 17, \"matched\": 1, \
             \"todo\": 15, \"reached\": 4, \"moved\": 5, \"dry_run\": false, \"part\": 1, \"parts\": 5}"
        );
    }

    /// The replay on the golden run's recording gives what the Python run recorded, through the facts a rehearsal
    /// compares (calls kept in the recording's shape).
    #[test]
    fn replay_gives_the_python_runs_facts() {
        for name in ["flipkart_price.json", "flipkart_price_part.json"] {
            let b = golden(name);
            let raw = b.as_object().cloned().expect("object");
            let mut replay = Replay {
                tape: Tape::new(&raw),
                calls: Vec::new(),
            };
            let master = b["report"].get("master");
            let out = flipkart_price::rebuild(&b["price"], master, &mut replay).expect("rebuild");
            assert_eq!(json!(replay.calls), b["calls"], "{name}: calls");
            let updates: Vec<Value> = replay
                .tape
                .sent
                .iter()
                .zip(&replay.tape.answered)
                .map(|(a, r)| json!([a, r]))
                .collect();
            assert_eq!(
                json!(updates),
                b.get("updates").cloned().unwrap_or(json!([])),
                "{name}: updates"
            );
            assert_eq!(
                json!(step_columns(&out.steps)),
                b["price"]["step_columns"],
                "{name}: columns"
            );
            assert_eq!(json!(out.summary), b["price"]["summary"]["rows"], "{name}: summary");
            if let Some(text) = b["report"]["text"].as_str() {
                let meta = &b["price"]["meta"];
                let mine = flipkart_price::message(meta, &out.todo, out.matched, &out.not_live, master);
                assert_eq!(mine, text, "{name}: message");
            }
        }
    }

    /// The part's workbook read back as the report job reads it: the three sheets with their rows.
    #[test]
    fn run_workbook_has_the_three_sheets() {
        let b = golden("flipkart_price.json");
        let raw = b.as_object().cloned().expect("object");
        let mut replay = Replay {
            tape: Tape::new(&raw),
            calls: Vec::new(),
        };
        let out = flipkart_price::rebuild(&b["price"], None, &mut replay).expect("rebuild");
        let dir = temp("book");
        let path = dir.join("Flipkart Final TP update 2026-12-15 1105 part 1 of 5.xlsx");
        write_run(&path, &out.summary, &out.steps, &out.not_live).expect("write");
        assert_eq!(
            ultron_core::xlsx::sheet_names(&path).expect("names"),
            vec!["Listings", "Steps", "Not live"]
        );
        let listings = ultron_core::xlsx::read_rows(&path, Some("Listings")).expect("listings");
        assert_eq!(listings.len(), out.summary.len() + 1);
        assert_eq!(listings[0][0], Cell::Text("FSN".into()));
        let steps = ultron_core::xlsx::read_rows(&path, Some("Steps")).expect("steps");
        assert_eq!(steps.len(), out.steps.len() + 1);
        let gone = ultron_core::xlsx::read_rows(&path, Some("Not live")).expect("not live");
        assert_eq!(gone[1][0], Cell::Text("FSNGONE".into()));
        std::fs::remove_dir_all(dir).ok();
    }

    /// master.py's update: a new month's sheet, the day's pair (Old TP kept on a second run, New TP replaced), a
    /// row added once, the months in order; the file written and read back.
    #[test]
    fn tp_master_keeps_the_first_old_tp() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 15).expect("day");
        let mut sheets: Vec<(String, tp_master::Grid)> = Vec::new();
        let pair = |fsn: &str, old, new| tp_master::Pair {
            fsn: fsn.into(),
            sku: json!(format!("SKU-{fsn}")),
            tp: 300,
            old,
            new,
        };
        tp_master::update(&mut sheets, day, &[pair("A", 200, 240), pair("B", 400, 300)]);
        tp_master::update(&mut sheets, day, &[pair("A", 240, 288), pair("C", 100, 120)]);
        let nov = NaiveDate::from_ymd_opt(2026, 11, 20).expect("day");
        tp_master::update(&mut sheets, nov, &[pair("A", 150, 180)]);
        assert_eq!(
            sheets.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            vec!["NOV-26", "DEC-26"]
        );
        let dir = temp("master");
        let path = dir.join(tp_master::NAME);
        tp_master::write(&path, &sheets).expect("write");
        let back = tp_master::read(&path).expect("read");
        let dec = &back[1].1;
        assert_eq!(dec[0][3], Cell::Text("15-12-2026".into()));
        assert_eq!(dec[1][3], Cell::Text("Old TP".into()));
        assert_eq!(dec[2][0], Cell::Text("A".into()));
        assert_eq!(dec[2][3], Cell::Float(200.0));
        assert_eq!(dec[2][4], Cell::Float(288.0));
        assert_eq!(dec[4][0], Cell::Text("C".into()));
        // the same day again on the file read back changes nothing
        let mut again = back.clone();
        tp_master::update(&mut again, day, &[pair("A", 240, 288), pair("C", 100, 120)]);
        assert_eq!(again[1].1[2][3], Cell::Float(200.0));
        assert_eq!(again[1].1.len(), dec.len());
        std::fs::remove_dir_all(dir).ok();
    }
}
