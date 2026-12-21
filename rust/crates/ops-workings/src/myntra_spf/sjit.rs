//! MYNTRA SJIT SPF MASTER.xlsx (Python `myntra_spf/sjit_master.py`): the SJIT / FBM returns of the PPMP build (kept
//! in its data file) with the SJIT claim columns, an item of the SJIT returns report not on the master yet as a
//! short row, SUMMARY by account and return month, the account sheets and RETURN IN TRANSIT, and the bot's TICKETS
//! (the SJIT claims) and INPUT LOG in MYNTRA SJIT SPF BOT DATA.xlsx.

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{NaiveDate, NaiveDateTime};
use regex::Regex;
use rust_xlsxwriter::{Color, Format, FormatBorder, Workbook, Worksheet};
use serde_json::Value;

use super::book::{self, col_name};
use super::engine::{DATA_NAME, SHEETS};
use super::tickets::{self as tk, Item, ItemResult, pystr, s as js};
use super::{V, dt_serial, midnight};

pub const SJIT_MASTER: &str = "MYNTRA SJIT SPF MASTER.xlsx";
pub const SJIT_DATA: &str = "MYNTRA SJIT SPF BOT DATA.xlsx";
const TRANSIT_SHEET: &str = "RETURN IN TRANSIT";
const SJIT_COLS: [&str; 5] = [
    "FACT CORE ITEM ID",
    "MYNTRA STOCK",
    "LAST CHECKED",
    "BOT RESULT",
    "BOT JOB",
];
const SUBTOTAL_COLS: [&str; 6] = [
    "ORDER AMOUNT",
    "ORDER SETTLEMENT",
    "RETURN DEBIT",
    "RETURN CHARGE",
    "SPF PAID",
    "NET",
];
const ID_COLS: [&str; 6] = [
    "seller_id",
    "warehouse_id",
    "order_group_id",
    "order_line_id",
    "return_id",
    "return_tracking_number",
];
const AMOUNT_COLS: [&str; 4] = ["ORDER AMOUNT", "ORDER SETTLEMENT", "RETURN DEBIT", "NET"];
const SUMMARY_COLS: [&str; 14] = [
    "ACCOUNT",
    "RETURN MONTH",
    "TOTAL RETURNS",
    "RETURN RECEIVED",
    "SPF / PAYMENT SETTLED",
    "IN TRANSIT",
    "IN TRANSIT AMT",
    "DELIVERED PENDING",
    "DELIVERED PENDING AMT",
    "ELIGIBLE CLAIMS",
    "ELIGIBLE CLAIM AMT",
    "UPCOMING CLAIM AMT",
    "CLAIM DONE",
    "SPF PAID AMT",
];
const TICKET_COLS: [&str; 22] = [
    "ACCOUNT",
    "TICKET ID",
    "ORDER LINE ID",
    "RETURN ID",
    "ORDER ID",
    "CATEGORY",
    "STATUS",
    "NEEDS OUR REPLY",
    "CREATED",
    "LAST UPDATED",
    "STATUS HISTORY",
    "REASON",
    "COMPENSATION",
    "UTR",
    "PAYMENT INITIATED",
    "DESCRIPTION",
    "SUPPORT TICKET",
    "REPLIES",
    "LAST REPLY BY",
    "LAST REPLY AT",
    "LAST REPLY",
    "FACT CORE ITEM ID",
];
const LOG_COLS: [&str; 6] = ["ACCOUNT", "REPORT", "FROM", "TO", "FILE", "PROCESSED ON"];
const NO_CORE: &str = "NO FACT CORE ID (older than the SJIT report window)";
static FILE_DATES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})_(\d{4}-\d{2}-\d{2})\.\w+$").expect("re"));

pub type SRow = HashMap<String, V>;
type Book = BTreeMap<String, (Vec<String>, Vec<SRow>)>;

fn width(h: &str) -> f64 {
    match h {
        "seller_id" | "type" => 10.7,
        "warehouse_id" | "return_status" => 12.7,
        "model" => 9.7,
        "seller_order_id" => 24.7,
        "STORE ORDER ID" => 22.7,
        "order_group_id" | "DISPATCH DATE" | "ORDER AMOUNT" | "RETURN DEBIT" | "MYNTRA STOCK" => 14.7,
        "return_created_date" | "RETURN POD DATE" => 16.7,
        "RETURN MONTH" | "TICKET ID" | "NET" | "PICKUP POD" | "BOT JOB" => 12.7,
        "deliver_to_seller_date" | "forward_tracking_number" | "LAST CHECKED" => 17.7,
        "status" => 14.7,
        "DISPATCH STATUS" | "SPF PAID" => 15.7,
        "DISPATCH VOUCHER" | "FACT CORE ITEM ID" => 18.7,
        "AGE (DAYS)" => 10.7,
        "CLAIM STATUS" | "ORDER SETTLEMENT" => 16.7,
        "CLAIM TYPE" | "MANUAL RETURN STATUS" => 21.7,
        "OMSGURU STATUS" => 20.7,
        "FINAL RETURN STATUS" => 19.7,
        "REJECTION REASON" => 46.7,
        "UTR NO" | "BOT RESULT" => 30.7,
        _ => 13.0,
    }
}

/// `_s`: Python `str(v).strip()` ("" for None; a whole number read as a float prints with ".0").
fn st(v: Option<&V>) -> String {
    match v {
        None => String::new(),
        Some(V::Int(n)) => format!("{n}.0"),
        Some(v) => v.text().trim().to_string(),
    }
}

/// `_id`: an id cell as text (whole numbers as ints).
fn id(v: Option<&V>) -> String {
    v.map(|v| v.text().trim().to_string()).unwrap_or_default()
}

fn day(v: Option<&V>) -> Option<NaiveDate> {
    match v? {
        V::Dt(t) => Some(t.date()),
        other => NaiveDate::parse_from_str(&super::cut(other.text().trim(), 10), "%Y-%m-%d").ok(),
    }
}

fn num(v: Option<&V>) -> f64 {
    match v {
        Some(V::Int(n)) => *n as f64,
        Some(V::Float(f)) => *f,
        Some(V::Bool(b)) => f64::from(u8::from(*b)),
        Some(V::Str(t)) => super::engine::py_float_parse(t).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// sjit_master `read_book`: sheet -> (headers, rows) (headers on row 2 below a SUBTOTAL row, else row 1).
pub fn read_book(path: &Path) -> Result<Book> {
    let mut out = Book::new();
    if !path.exists() {
        return Ok(out);
    }
    for name in book::sheet_names(path) {
        let rows = book::rows(path, Some(&name), false)?;
        if rows.is_empty() {
            continue;
        }
        let empty = |r: &[Option<V>]| r.iter().all(|v| v.as_ref().is_none_or(|v| v.text().trim().is_empty()));
        let at = usize::from(rows.len() > 1 && empty(&rows[0][..rows[0].len().min(3)]));
        let head: Vec<String> = rows[at].iter().map(|h| st(h.as_ref())).collect();
        let data = rows[at + 1..]
            .iter()
            .filter(|r| !empty(r))
            .map(|r| {
                head.iter()
                    .enumerate()
                    .filter_map(|(i, h)| r.get(i).cloned().flatten().map(|v| (h.clone(), v)))
                    .collect()
            })
            .collect();
        out.insert(name, (head, data));
    }
    Ok(out)
}

fn is_model(r: &SRow) -> bool {
    ["SJIT", "FBM"].contains(&st(r.get("model")).to_uppercase().as_str())
}

/// sjit_master `previous_items`: account -> the items the last SJIT master knows.
pub fn previous_items(prev: &Path) -> Result<BTreeMap<String, Vec<Item>>> {
    let book = read_book(prev)?;
    let mut out: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    let mut sheets: Vec<(String, &Vec<SRow>)> = book
        .iter()
        .filter(|(a, _)| ["MAIN", "DBCC", "FMCC", "EXIM"].contains(&a.as_str()))
        .map(|(a, (_, r))| (a.clone(), r))
        .collect();
    let none = Vec::new();
    sheets.push((String::new(), book.get(TRANSIT_SHEET).map_or(&none, |b| &b.1)));
    for (account, rows) in sheets {
        for r in rows {
            let core = id(r.get("FACT CORE ITEM ID"));
            let acc = if account.is_empty() {
                st(r.get("ACCOUNT"))
            } else {
                account.clone()
            };
            if !core.is_empty() && !acc.is_empty() {
                out.entry(acc).or_default().push(Item {
                    core,
                    order_line_id: id(r.get("order_line_id")),
                    kind: r.get("type").map(V::text),
                    created: day(r.get("return_created_date")),
                    status: r.get("status").map(V::text),
                });
            }
        }
    }
    Ok(out)
}

/// One SJIT claim as a TICKETS row (with its creation time).
#[derive(Debug, Clone)]
struct Tix {
    row: BTreeMap<&'static str, String>,
    compensation: Value,
    created: Option<NaiveDateTime>,
}

impl Tix {
    fn get(&self, k: &str) -> String {
        self.row.get(k).cloned().unwrap_or_default()
    }
}

fn ticket_rows(sjit: &BTreeMap<String, Vec<Value>>) -> Vec<Tix> {
    let mut rows = Vec::new();
    for (account, ts) in sjit {
        for t in ts {
            let created = tk::utc(&t["createdOn"]);
            let f = |k: &str| js(&t[k]).trim().to_string();
            let reason = [
                &t["rejectReasonDescription"],
                &t["rejectReason"],
                &t["validationReason"],
            ]
            .into_iter()
            .find(|v| !js(v).is_empty() && **v != Value::Bool(false))
            .map_or(String::new(), |v| js(v).trim().to_string());
            let cat = js(&t["issueCategory"]);
            let row = BTreeMap::from([
                ("ACCOUNT", account.clone()),
                ("TICKET ID", f("ticketId")),
                ("ORDER LINE ID", f("orderLineId")),
                ("RETURN ID", f("returnId")),
                ("ORDER ID", f("orderId")),
                (
                    "CATEGORY",
                    if t["issueCategory"].is_null() {
                        String::new()
                    } else {
                        tk::category_name(&cat)
                    },
                ),
                ("STATUS", f("status")),
                ("CREATED", tk::when(created)),
                ("LAST UPDATED", tk::when(tk::utc(&t["lastModifiedOn"]))),
                ("REASON", reason),
                ("UTR", f("utr")),
                ("PAYMENT INITIATED", f("paymentInitiatedOn")),
                ("DESCRIPTION", f("description")),
                ("FACT CORE ITEM ID", f("factCoreId")),
            ]);
            rows.push(Tix {
                row,
                compensation: t["compensationAmount"].clone(),
                created,
            });
        }
    }
    rows.sort_by_key(|t| std::cmp::Reverse(t.get("TICKET ID")));
    rows
}

fn claim_status(row: &SRow, result: &str, ticket: bool) -> &'static str {
    if ticket || result == tk::SJIT_RAISED || !st(row.get("TICKET ID")).is_empty() {
        return "CLAIM DONE";
    }
    if !st(row.get("FINAL RETURN STATUS")).is_empty() {
        return "NON ELIGIBLE";
    }
    if [
        tk::SJIT_DUE,
        tk::SJIT_NOT_RAISED,
        tk::SJIT_UNSURE,
        tk::SJIT_FAILED,
        tk::SJIT_CAPPED,
    ]
    .contains(&result)
    {
        return "ELIGIBLE";
    }
    if result == tk::SJIT_YOUNG {
        return "UPCOMING CLAIM";
    }
    "NON ELIGIBLE"
}

/// What the SJIT claims step left per account: why each item is not a candidate, and the checks / raises.
#[derive(Debug, Clone, Default)]
pub struct Out {
    pub reasons: BTreeMap<String, String>,
    pub results: BTreeMap<String, ItemResult>,
}

struct Ctx<'a> {
    today: NaiveDate,
    items: &'a HashMap<(String, String), Item>,
    prev: &'a HashMap<(String, String), SRow>,
    out: &'a BTreeMap<String, Out>,
    by_key: &'a HashMap<(String, String), Tix>,
    why_not: &'a str,
}

fn enrich(row: &SRow, account: &str, c: &Ctx<'_>) -> SRow {
    let oli = id(row.get("order_line_id"));
    let item = c.items.get(&(account.to_string(), oli.clone()));
    let empty = SRow::new();
    let old = c.prev.get(&(account.to_string(), oli.clone())).unwrap_or(&empty);
    let core = item
        .map(|i| i.core.clone())
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| st(old.get("FACT CORE ITEM ID")));
    let done = c.out.get(account);
    let res = done.and_then(|d| d.results.get(&core)).cloned().unwrap_or_default();
    let mut result = if res.result.is_empty() {
        done.and_then(|d| d.reasons.get(&core)).cloned().unwrap_or_default()
    } else {
        res.result.clone()
    };
    if result.is_empty() && !core.is_empty() && done.is_none() && !c.why_not.is_empty() {
        result = format!("NOT CHECKED TODAY ({})", c.why_not);
    }
    if result.is_empty() {
        result = st(old.get("BOT RESULT"));
        if result.is_empty() && core.is_empty() {
            result = NO_CORE.into();
        }
    }
    let ticket = c
        .by_key
        .get(&(account.to_string(), core.clone()))
        .or_else(|| c.by_key.get(&(account.to_string(), oli.clone())));
    let mut row = row.clone();
    let mut put = |k: &str, v: String| {
        if v.is_empty() {
            row.remove(k);
        } else {
            row.insert(k.into(), V::s(v));
        }
    };
    put("FACT CORE ITEM ID", core.clone());
    put(
        "MYNTRA STOCK",
        if res.stock.is_empty() {
            st(old.get("MYNTRA STOCK"))
        } else {
            res.stock.clone()
        },
    );
    put(
        "LAST CHECKED",
        if res.checked.is_empty() {
            st(old.get("LAST CHECKED"))
        } else {
            res.checked.clone()
        },
    );
    put("BOT RESULT", result.clone());
    put(
        "BOT JOB",
        res.job.map_or_else(|| st(old.get("BOT JOB")), |j| j.to_string()),
    );
    let status = claim_status(&row, &result, ticket.is_some());
    row.insert("CLAIM STATUS".into(), V::s(status));
    if status == "ELIGIBLE" || status == "UPCOMING CLAIM" || result == tk::SJIT_RAISED {
        let cat = if res.category.is_empty() {
            tk::sjit_category()
        } else {
            res.category.clone()
        };
        row.insert("CLAIM TYPE".into(), V::s(format!("SJIT: {}", tk::category_name(&cat))));
    }
    if let Some(t) = ticket {
        let created = t.created.map(|d| d.date());
        let start = day(row.get("return_created_date"));
        let (_, hi) = tk::sjit_window();
        row.insert("TICKET ID".into(), V::s(t.get("TICKET ID")));
        row.insert("STATUS".into(), V::s(t.get("STATUS")));
        row.insert("CLAIM TYPE".into(), V::s(format!("SJIT: {}", t.get("CATEGORY"))));
        let reason = t.get("REASON");
        if !reason.is_empty() {
            row.insert("REJECTION REASON".into(), V::s(reason));
        }
        if let (Some(cr), Some(sd)) = (created, start) {
            row.insert(
                "CLAIM TAT".into(),
                V::s(if (cr - sd).num_days() <= hi {
                    "WITHIN TAT"
                } else {
                    "OUTSIDE TAT"
                }),
            );
        }
    }
    if let Some(V::Dt(t)) = row.get("return_created_date").cloned() {
        row.insert("AGE (DAYS)".into(), V::Int((c.today - t.date()).num_days()));
    }
    row
}

fn short_row(account: &str, item: &Item) -> SRow {
    let mut row = SRow::new();
    row.insert("model".into(), V::s("SJIT"));
    let oli = &item.order_line_id;
    if !oli.is_empty() {
        row.insert(
            "order_line_id".into(),
            if oli.bytes().all(|b| b.is_ascii_digit()) {
                oli.parse::<i64>().map_or_else(|_| V::s(oli.as_str()), V::Int)
            } else {
                V::s(oli.as_str())
            },
        );
    }
    if let Some(d) = item.created {
        row.insert("return_created_date".into(), V::Dt(midnight(d)));
        row.insert("RETURN MONTH".into(), V::s(d.format("%Y-%m").to_string()));
    }
    if let Some(k) = &item.kind {
        row.insert("type".into(), V::s(k.as_str()));
    }
    if let Some(s) = &item.status {
        row.insert("status".into(), V::s(s.as_str()));
    }
    let _ = account;
    row
}

type Block = (&'static str, BTreeMap<String, V>);

fn add(a: &mut V, b: V) {
    *a = match (&*a, &b) {
        (V::Int(x), V::Int(y)) => V::Int(x + y),
        (x, y) => V::Float(x.num().unwrap_or(0.0) + y.num().unwrap_or(0.0)),
    };
}

fn summary(per: &[(String, Vec<SRow>)], transit: &[SRow]) -> Vec<Block> {
    let mut month: BTreeMap<(String, String), BTreeMap<String, V>> = BTreeMap::new();
    for (account, rows) in per {
        let t: Vec<&SRow> = transit.iter().filter(|r| st(r.get("ACCOUNT")) == *account).collect();
        for (in_transit, src) in [(false, rows.iter().collect::<Vec<_>>()), (true, t)] {
            for r in src {
                let fin = st(r.get("FINAL RETURN STATUS"));
                let amt = num(r.get("ORDER AMOUNT"));
                let m = month
                    .entry((account.clone(), st(r.get("RETURN MONTH"))))
                    .or_insert_with(|| SUMMARY_COLS[2..].iter().map(|c| (c.to_string(), V::Int(0))).collect());
                let claim = st(r.get("CLAIM STATUS"));
                let mut inc = |k: &str, v: V| add(m.get_mut(k).expect("col"), v);
                inc("TOTAL RETURNS", V::Int(1));
                inc("RETURN RECEIVED", V::Int(i64::from(fin == "Return Received")));
                if fin.is_empty() {
                    let k = if in_transit { "IN TRANSIT" } else { "DELIVERED PENDING" };
                    inc(k, V::Int(1));
                    inc(&format!("{k} AMT"), V::Float(amt));
                }
                if claim == "ELIGIBLE" {
                    inc("ELIGIBLE CLAIMS", V::Int(1));
                    inc("ELIGIBLE CLAIM AMT", V::Float(amt));
                }
                inc(
                    "SPF / PAYMENT SETTLED",
                    V::Int(i64::from(
                        ["SPF Paid", "SPF Accepted", "Payment Received"].contains(&fin.as_str()),
                    )),
                );
                inc(
                    "UPCOMING CLAIM AMT",
                    if claim == "UPCOMING CLAIM" {
                        V::Float(amt)
                    } else {
                        V::Int(0)
                    },
                );
                inc("CLAIM DONE", V::Int(i64::from(claim == "CLAIM DONE")));
                inc("SPF PAID AMT", V::Float(num(r.get("SPF PAID"))));
            }
        }
    }
    let blank = || -> BTreeMap<String, V> { SUMMARY_COLS[2..].iter().map(|c| (c.to_string(), V::Int(0))).collect() };
    let mut out = Vec::new();
    let mut grand = blank();
    let accounts: std::collections::BTreeSet<&String> = month.keys().map(|(a, _)| a).collect();
    for account in accounts {
        let mut total = blank();
        for ((a, key), x) in month.iter().filter(|((a, _), _)| a == account) {
            let mut row = x.clone();
            row.insert("ACCOUNT".into(), V::s(a.as_str()));
            row.insert("RETURN MONTH".into(), V::s(key.as_str()));
            out.push(("", row));
            for (c, v) in x {
                add(total.get_mut(c).expect("col"), v.clone());
            }
        }
        for (c, v) in &total {
            add(grand.get_mut(c).expect("col"), v.clone());
        }
        let mut row = total;
        row.insert("ACCOUNT".into(), V::s(account.as_str()));
        row.insert("RETURN MONTH".into(), V::s("TOTAL"));
        out.push(("total", row));
        out.push(("gap", BTreeMap::new()));
    }
    let mut row = grand;
    row.insert("ACCOUNT".into(), V::s("ALL"));
    row.insert("RETURN MONTH".into(), V::s("GRAND TOTAL"));
    out.push(("all", row));
    out
}

struct Fmts {
    head: Format,
    plain_head: Format,
    sub: Format,
    total: Format,
    total_amt: Format,
    all: Format,
    all_amt: Format,
    day: Format,
    id: Format,
    amt: Format,
    money: Format,
}

fn fmts() -> Fmts {
    let y = Color::RGB(0xFFFF00);
    let b = Color::RGB(0xD9E1F2);
    Fmts {
        head: Format::new()
            .set_bold()
            .set_background_color(y)
            .set_border(FormatBorder::Thin),
        plain_head: Format::new().set_bold().set_border(FormatBorder::Thin),
        sub: Format::new().set_bold().set_background_color(b).set_num_format("0.00"),
        total: Format::new().set_bold().set_background_color(b),
        total_amt: Format::new()
            .set_bold()
            .set_background_color(b)
            .set_num_format("#,##0.00"),
        all: Format::new().set_bold().set_background_color(y),
        all_amt: Format::new()
            .set_bold()
            .set_background_color(y)
            .set_num_format("#,##0.00"),
        day: Format::new().set_num_format("dd-mm-yyyy"),
        id: Format::new().set_num_format("0"),
        amt: Format::new().set_num_format("0.00"),
        money: Format::new().set_num_format("#,##0.00"),
    }
}

fn cell(ws: &mut Worksheet, r: u32, c: u16, v: Option<&V>, fmt: Option<&Format>, f: &Fmts) -> Result<()> {
    match v {
        None => {}
        Some(V::Str(x)) if x.is_empty() => {}
        Some(V::Dt(t)) => {
            ws.write_number_with_format(r, c, dt_serial(t), fmt.unwrap_or(&f.day))?;
        }
        Some(V::Bool(b)) => {
            ws.write_boolean(r, c, *b)?;
        }
        Some(V::Int(_) | V::Float(_)) => {
            let n = v.and_then(V::num).unwrap_or(0.0);
            match fmt {
                Some(x) => ws.write_number_with_format(r, c, n, x)?,
                None => ws.write_number(r, c, n)?,
            };
        }
        Some(V::Str(x)) => book::write_text(ws, r, c, x, fmt)?,
    }
    Ok(())
}

fn master_sheet(wb: &mut Workbook, f: &Fmts, name: &str, head: &[String], rows: &[SRow]) -> Result<()> {
    let ws = wb.add_worksheet().set_name(name)?;
    let mut cols: Vec<String> = head.to_vec();
    cols.extend(
        SJIT_COLS
            .iter()
            .filter(|c| !head.iter().any(|h| h == *c))
            .map(|c| c.to_string()),
    );
    let mut yellow: HashSet<String> = HashSet::new();
    if let (Some(a), Some(b)) = (
        head.iter().position(|h| h == "AGE (DAYS)"),
        head.iter().position(|h| h == "UTR NO"),
    ) && a <= b
    {
        yellow.extend(head[a..=b].iter().cloned());
    }
    yellow.extend(SJIT_COLS.iter().map(|c| c.to_string()));
    ws.set_row_height(0, 18)?;
    ws.set_row_height(1, 18)?;
    for (c, h) in cols.iter().enumerate() {
        let c16 = c as u16;
        book::write_text(
            ws,
            1,
            c16,
            h,
            Some(if yellow.contains(h) { &f.head } else { &f.plain_head }),
        )?;
        ws.set_column_width(c16, width(h))?;
        if SUBTOTAL_COLS.contains(&h.as_str()) {
            let letter = col_name(c);
            let total = crate::shadow_kit::py_round(rows.iter().map(|r| num(r.get(h))).sum(), 2);
            book::formula(
                ws,
                0,
                c16,
                &format!("=SUBTOTAL(9,{letter}3:{letter}{})", rows.len() + 2),
                Some(&f.sub),
                &V::Float(total),
            )?;
        }
    }
    for (r, row) in rows.iter().enumerate() {
        for (c, h) in cols.iter().enumerate() {
            let fmt = if ID_COLS.contains(&h.as_str()) {
                Some(&f.id)
            } else if AMOUNT_COLS.contains(&h.as_str()) {
                Some(&f.amt)
            } else {
                None
            };
            cell(ws, (r + 2) as u32, c as u16, row.get(h), fmt, f)?;
        }
    }
    ws.set_freeze_panes(2, 0)?;
    ws.autofilter(1, 0, (rows.len() + 1).max(1) as u32, (cols.len() - 1) as u16)?;
    Ok(())
}

/// sjit_master `build`: the SJIT master to dest (and its data file next to it) from the PPMP master's SJIT / FBM rows;
/// per account: (rows, eligible, claims).
#[allow(clippy::too_many_arguments)]
pub fn build(
    ppmp: &Path,
    work: &Path,
    today: NaiveDate,
    sjit: &BTreeMap<String, Vec<Value>>,
    out: &BTreeMap<String, Out>,
    previous: Option<&Path>,
    dest: &Path,
    why_not: &str,
) -> Result<Vec<(String, usize, usize, usize)>> {
    let mut book = read_book(ppmp)?;
    for (name, (dh, rows)) in read_book(&ppmp.with_file_name(DATA_NAME))? {
        if name == "TICKETS" || name == "INPUT LOG" {
            continue;
        }
        let entry = book.entry(name).or_insert((dh, Vec::new()));
        entry.1.extend(rows);
    }
    let mut extra: Vec<String> = sjit.keys().cloned().collect();
    if let Ok(d) = std::fs::read_dir(work.join("sjit")) {
        extra.extend(
            d.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned()),
        );
    }
    extra.sort();
    extra.dedup();
    let mut accounts: Vec<String> = SHEETS.iter().map(|s| s.to_string()).collect();
    accounts.extend(extra.into_iter().filter(|a| !SHEETS.contains(&a.as_str())));
    let mut head: Vec<String> = Vec::new();
    let mut per: Vec<(String, Vec<SRow>)> = Vec::new();
    for account in &accounts {
        if let Some((h, rows)) = book.get(account) {
            if head.is_empty() {
                head = h.clone();
            }
            per.push((account.clone(), rows.iter().filter(|r| is_model(r)).cloned().collect()));
        }
    }
    let transit: Vec<SRow> = book
        .get(TRANSIT_SHEET)
        .map(|b| b.1.iter().filter(|r| is_model(r)).cloned().collect())
        .unwrap_or_default();
    let transit_head = book.get(TRANSIT_SHEET).map_or_else(
        || {
            let mut h = head.clone();
            h.push("ACCOUNT".into());
            h
        },
        |b| b.0.clone(),
    );
    let old = match previous {
        Some(p) => read_book(p)?,
        None => Book::new(),
    };
    let mut prev: HashMap<(String, String), SRow> = HashMap::new();
    let mut prev_order: Vec<(String, String)> = Vec::new();
    for (name, (_, rows)) in &old {
        if !accounts.contains(name) && name != TRANSIT_SHEET {
            continue;
        }
        for r in rows {
            if !st(r.get("FACT CORE ITEM ID")).is_empty() && !id(r.get("order_line_id")).is_empty() {
                let acc = st(r.get("ACCOUNT"));
                let k = (
                    if acc.is_empty() { name.clone() } else { acc },
                    id(r.get("order_line_id")),
                );
                if !prev.contains_key(&k) {
                    prev_order.push(k.clone());
                }
                prev.insert(k, r.clone());
            }
        }
    }
    let old_data = match previous.map(|p| p.with_file_name(SJIT_DATA)) {
        Some(p) if p.exists() => read_book(&p)?,
        _ => old.clone(),
    };
    let mut input_log: Vec<SRow> = old_data.get("INPUT LOG").map(|b| b.1.clone()).unwrap_or_default();
    let mut items: HashMap<(String, String), Item> = HashMap::new();
    let mut item_order: Vec<(String, String)> = Vec::new();
    for account in &accounts {
        let folder = work.join("sjit").join(account);
        for r in tk::sjit_returns(&folder)? {
            let k = (account.clone(), r.order_line_id.clone());
            if !items.contains_key(&k) {
                item_order.push(k.clone());
            }
            items.insert(k, r);
        }
        let mut files: Vec<_> = std::fs::read_dir(&folder)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        for p in files {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let m = FILE_DATES.captures(&name);
            let mut e = SRow::new();
            e.insert("ACCOUNT".into(), V::s(account.as_str()));
            e.insert("REPORT".into(), V::s("SJIT RETURNS (70)"));
            if let Some(m) = &m {
                e.insert("FROM".into(), V::s(&m[1]));
                e.insert("TO".into(), V::s(&m[2]));
            }
            e.insert("FILE".into(), V::s(name));
            e.insert("PROCESSED ON".into(), V::s(today.format("%d-%m-%Y").to_string()));
            input_log.push(e);
        }
    }
    let tix = ticket_rows(sjit);
    let mut by_key: HashMap<(String, String), Tix> = HashMap::new();
    let mut asc = tix.clone();
    asc.sort_by_key(|t| t.get("TICKET ID"));
    for t in &asc {
        for k in [t.get("FACT CORE ITEM ID"), t.get("ORDER LINE ID")] {
            if !k.is_empty() {
                by_key.insert((t.get("ACCOUNT"), k), t.clone());
            }
        }
    }
    let ctx = Ctx {
        today,
        items: &items,
        prev: &prev,
        out,
        by_key: &by_key,
        why_not,
    };
    let seen: std::cell::RefCell<HashSet<(String, String)>> = std::cell::RefCell::new(HashSet::new());
    let done = |account: &str, row: SRow| -> SRow {
        seen.borrow_mut()
            .insert((account.to_string(), id(row.get("order_line_id"))));
        row
    };
    let mut per: Vec<(String, Vec<SRow>)> = accounts
        .iter()
        .map(|a| {
            let rows = per
                .iter()
                .find(|(x, _)| x == a)
                .map(|(_, r)| r.clone())
                .unwrap_or_default();
            (a.clone(), rows.iter().map(|r| done(a, enrich(r, a, &ctx))).collect())
        })
        .collect();
    let transit: Vec<SRow> = transit
        .iter()
        .map(|r| {
            let a = st(r.get("ACCOUNT"));
            done(&a, enrich(r, &a, &ctx))
        })
        .collect();
    let push =
        |per: &mut Vec<(String, Vec<SRow>)>, account: &str, row: SRow| match per.iter_mut().find(|(a, _)| a == account)
        {
            Some((_, rows)) => rows.push(row),
            None => per.push((account.to_string(), vec![row])),
        };
    for k in &item_order {
        if seen.borrow().contains(k) {
            continue;
        }
        let row = done(&k.0, enrich(&short_row(&k.0, &items[k]), &k.0, &ctx));
        push(&mut per, &k.0, row);
    }
    for k in &prev_order {
        if seen.borrow().contains(k) {
            continue;
        }
        let mut row = prev[k].clone();
        row.remove("ACCOUNT");
        let row = done(&k.0, enrich(&row, &k.0, &ctx));
        push(&mut per, &k.0, row);
    }
    per.retain(|(a, rows)| !rows.is_empty() || SHEETS.contains(&a.as_str()));
    let account_head = if head.is_empty() {
        transit_head[..transit_head.len().saturating_sub(1)].to_vec()
    } else {
        head
    };
    let f = fmts();
    let mut wb = Workbook::new();
    {
        let ws = wb.add_worksheet().set_name("SUMMARY")?;
        for (c, h) in SUMMARY_COLS.iter().enumerate() {
            book::write_text(ws, 0, c as u16, h, Some(&f.head))?;
        }
        let mut r = 0u32;
        for (kind, row) in summary(&per, &transit) {
            r += 1;
            if kind == "gap" {
                continue;
            }
            for (c, h) in SUMMARY_COLS.iter().enumerate() {
                let money = h.ends_with("AMT");
                let fmt = match kind {
                    "total" => Some(if money { &f.total_amt } else { &f.total }),
                    "all" => Some(if money { &f.all_amt } else { &f.all }),
                    _ => money.then_some(&f.money),
                };
                cell(ws, r, c as u16, row.get(*h), fmt, &f)?;
            }
        }
        ws.set_freeze_panes(1, 2)?;
        for c in 0..2 {
            ws.set_column_width(c, 12.7)?;
        }
        for c in 2..SUMMARY_COLS.len() {
            ws.set_column_width(c as u16, 19.7)?;
        }
    }
    for (account, rows) in &per {
        master_sheet(&mut wb, &f, account, &account_head, rows)?;
    }
    master_sheet(&mut wb, &f, TRANSIT_SHEET, &transit_head, &transit)?;
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    wb.save(dest)?;
    let mut dwb = Workbook::new();
    let dh = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0xFFFF00))
        .set_border(FormatBorder::Thin);
    {
        let ws = dwb.add_worksheet().set_name("TICKETS")?;
        let widths = [
            ("ACCOUNT", 8.7),
            ("TICKET ID", 11.7),
            ("ORDER LINE ID", 14.7),
            ("CATEGORY", 40.7),
            ("CREATED", 17.7),
            ("LAST UPDATED", 17.7),
            ("REASON", 40.7),
            ("DESCRIPTION", 40.7),
            ("FACT CORE ITEM ID", 18.7),
        ];
        for (c, h) in TICKET_COLS.iter().enumerate() {
            book::write_text(ws, 0, c as u16, h, Some(&dh))?;
            ws.set_column_width(c as u16, widths.iter().find(|(k, _)| k == h).map_or(14.7, |(_, w)| *w))?;
        }
        for (r, t) in tix.iter().enumerate() {
            for (c, h) in TICKET_COLS.iter().enumerate() {
                let v = if *h == "COMPENSATION" {
                    tk::json_v(&t.compensation)
                } else {
                    Some(V::s(t.get(h)))
                };
                let v = v.map(|v| match v {
                    V::Float(x) if x.fract() == 0.0 => V::Int(x as i64),
                    o => o,
                });
                cell(ws, (r + 1) as u32, c as u16, v.as_ref(), None, &f)?;
            }
        }
        ws.set_freeze_panes(1, 2)?;
        ws.autofilter(0, 0, tix.len() as u32, (TICKET_COLS.len() - 1) as u16)?;
    }
    {
        let ws = dwb.add_worksheet().set_name("INPUT LOG")?;
        for (c, h) in LOG_COLS.iter().enumerate() {
            book::write_text(ws, 0, c as u16, h, Some(&dh))?;
            ws.set_column_width(
                c as u16,
                match *h {
                    "REPORT" => 20.7,
                    "FILE" => 42.7,
                    _ => 14.7,
                },
            )?;
        }
        for (r, e) in input_log.iter().enumerate() {
            for (c, h) in LOG_COLS.iter().enumerate() {
                cell(ws, (r + 1) as u32, c as u16, e.get(*h), None, &f)?;
            }
        }
        ws.set_freeze_panes(1, 0)?;
        ws.autofilter(0, 0, input_log.len() as u32, (LOG_COLS.len() - 1) as u16)?;
    }
    dwb.save(dest.with_file_name(SJIT_DATA))?;
    Ok(per
        .iter()
        .map(|(a, rows)| {
            let all: Vec<&SRow> = rows
                .iter()
                .chain(transit.iter().filter(|r| st(r.get("ACCOUNT")) == *a))
                .collect();
            let eligible = all.iter().filter(|r| st(r.get("CLAIM STATUS")) == "ELIGIBLE").count();
            (
                a.clone(),
                all.len(),
                eligible,
                tix.iter().filter(|t| t.get("ACCOUNT") == *a).count(),
            )
        })
        .collect())
}

/// sjit_master `publish`'s note line.
pub fn note(stats: &[(String, usize, usize, usize)]) -> String {
    format!(
        "SJIT SPF master (SPF CLAIMS/{SJIT_MASTER}): {}",
        stats
            .iter()
            .map(|(a, n, e, c)| format!("{a} {n} returns, {e} eligible, {c} SJIT claims"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// An SJIT ticket's order line or core id as Python prints it (for the tickets' sets).
pub fn ticket_key(v: &Value) -> String {
    pystr(v).trim().to_string()
}
