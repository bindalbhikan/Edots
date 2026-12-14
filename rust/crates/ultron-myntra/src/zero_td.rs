//! Myntra zero TD (Python `src/ultron/workings/myntra_zero_td/pipeline.py`): the styles of the zero TD sheet with
//! BRAND / SKU from the MasterSheet, each style once under its first account, each style's buyer-side answer read
//! into a status (ZERO TD, PART ZERO TD, DISCOUNTED, OUT OF STOCK, NOT FOUND, NOT CHECKED), the ASP table and its
//! 999-1100 band, the workbook's tabs and the two Telegram texts. Reading the sheets, asking myntra.com (or the
//! phone) and the MYNTRA ZERO TD SUMMARY SHEET history stay in Python.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle, Table};
use crate::compare::Report;
use crate::pyfmt;

pub const SHEET_COLUMNS: [&str; 8] = [
    "ARTICLE TYPE",
    "BRAND",
    "STYLE ID",
    "ACCOUNTS",
    "MY SKU",
    "FINAL SKU",
    "COST",
    "LIQ STYLES",
];
const FROM_MASTER: [&str; 3] = ["BRAND", "MY SKU", "FINAL SKU"];
pub const CHECK_COLUMNS: [&str; 9] = [
    "STATUS",
    "MRP",
    "SELLING PRICE",
    "ASP",
    "SIZES AT MRP",
    "STOCK AT MRP",
    "TOTAL STOCK",
    "SELLER",
    "LINK",
];
const FLAGGED: [&str; 2] = ["ZERO TD", "PART ZERO TD"];
const ALL_TAB: &str = "ALL ACCOUNTS";
const ASP_TAB: &str = "ASP 999-1100";
const TOP: usize = 5;
const ASP_COLUMNS: [&str; 12] = [
    "STYLE ID",
    "IN",
    "ACCOUNTS",
    "BRAND",
    "SKU",
    "STATUS",
    "MRP",
    "ASP",
    "SELLING PRICE",
    "TP WITH GST",
    "TOTAL STOCK",
    "LINK",
];

/// Rows by column name: a table cut to `columns` (a column it lacks: null).
#[derive(Debug, Clone)]
pub struct Frame {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Frame {
    fn new(columns: &[&str]) -> Self {
        Self {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows: vec![],
        }
    }

    fn of(t: &Table, columns: &[&str]) -> Self {
        let mut f = Self::new(columns);
        f.rows = t
            .rows
            .iter()
            .map(|r| columns.iter().map(|c| t.cell(r, c).clone()).collect())
            .collect();
        f
    }

    fn at(&self, name: &str) -> usize {
        self.columns.iter().position(|c| c == name).unwrap_or(usize::MAX)
    }

    fn get<'a>(&self, row: &'a [Value], name: &str) -> &'a Value {
        row.get(self.at(name)).unwrap_or(&Value::Null)
    }

    /// The table as the texts of its cells (Python's `str()`; null stays null): Polars relaxes a column's type
    /// when the accounts' tables are joined (an int next to a text becomes "5"), so tables compare as text.
    fn texts(&self) -> Value {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|r| Value::Array(r.iter().map(norm).collect()))
            .collect();
        json!({"columns": self.columns, "rows": rows})
    }
}

fn norm(v: &Value) -> Value {
    bundle::text(v).map_or(Value::Null, Value::String)
}

fn table_texts(t: &Table) -> Value {
    let rows: Vec<Value> = t
        .rows
        .iter()
        .map(|r| Value::Array(r.iter().map(norm).collect()))
        .collect();
    json!({"columns": t.columns, "rows": rows})
}

fn id_of(v: &Value) -> Option<i64> {
    v.as_i64()
}

/// Python truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `x or y`.
fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) { a } else { b }
}

/// Python `float(x)`.
fn float(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        _ => 0.0,
    }
}

/// Python `int(x)`.
fn int(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0).trunc() as i64),
        Value::Bool(b) => i64::from(*b),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// Polars' cast to text of a sheet cell (an int as "5", a float as Python writes it).
fn cast_text(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::Bool(b) => Value::String(if *b { "true" } else { "false" }.into()),
        other => norm(other),
    }
}

fn accounts_tables(v: Option<&Value>) -> Vec<(String, Table)> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((bundle::text(p.get(0)?)?, Table::from_value(p.get(1)?))))
                .collect()
        })
        .unwrap_or_default()
}

/// Python `with_master`: BRAND / MY SKU / FINAL SKU from the master (the sheet's own where it has none); an account
/// with no tab: every style the master has for it.
pub fn with_master(sheets: &[(String, Table)], master: Option<&[(String, Table)]>) -> Vec<(String, Frame)> {
    let Some(master) = master else {
        return sheets
            .iter()
            .map(|(a, t)| (a.clone(), Frame::of(t, &SHEET_COLUMNS)))
            .collect();
    };
    let mut out: Vec<(String, Frame)> = vec![];
    for (account, t) in sheets {
        let mut f = Frame::of(t, &SHEET_COLUMNS);
        if let Some((_, m)) = master.iter().find(|(a, _)| a == account) {
            let mut by_id: HashMap<i64, &Vec<Value>> = HashMap::new();
            for r in &m.rows {
                if let Some(i) = id_of(m.cell(r, "STYLE ID")) {
                    by_id.entry(i).or_insert(r);
                }
            }
            let sid = f.at("STYLE ID");
            for row in &mut f.rows {
                let mine = row.get(sid).and_then(id_of).and_then(|i| by_id.get(&i));
                for c in FROM_MASTER {
                    let j = SHEET_COLUMNS.iter().position(|x| *x == c).unwrap_or(0);
                    let from_master = mine.map(|r| m.cell(r, c).clone()).unwrap_or(Value::Null);
                    row[j] = if from_master.is_null() {
                        cast_text(&row[j])
                    } else {
                        from_master
                    };
                }
            }
        }
        out.push((account.clone(), f));
    }
    for (account, m) in master {
        if !out.iter().any(|(a, _)| a == account) {
            out.push((account.clone(), Frame::of(m, &SHEET_COLUMNS)));
        }
    }
    out
}

/// Python `merge_accounts`: each style id once, under the first account in `order` that has it; ACCOUNTS names
/// every account that has it.
pub fn merge_accounts(sheets: &[(String, Frame)], order: &[String]) -> Vec<(String, Frame)> {
    let mut names: Vec<&String> = order.iter().filter(|a| sheets.iter().any(|(s, _)| s == *a)).collect();
    names.extend(sheets.iter().map(|(s, _)| s).filter(|s| !order.contains(s)));
    let mut every: Vec<(&String, &Vec<Value>, &Frame)> = vec![];
    for a in &names {
        if let Some((_, f)) = sheets.iter().find(|(s, _)| s == *a) {
            every.extend(f.rows.iter().map(|r| (*a, r, f)));
        }
    }
    let key = |f: &Frame, r: &[Value]| norm(f.get(r, "STYLE ID")).to_string();
    let mut accounts: HashMap<String, Vec<String>> = HashMap::new();
    for (a, r, f) in &every {
        accounts.entry(key(f, r)).or_default().push((*a).clone());
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<(String, Frame)> = names
        .iter()
        .map(|a| ((*a).clone(), Frame::new(&SHEET_COLUMNS)))
        .collect();
    for (a, r, src) in &every {
        let k = key(src, r);
        if !seen.insert(k.clone()) {
            continue;
        }
        let row: Vec<Value> = SHEET_COLUMNS
            .iter()
            .map(|c| {
                if *c == "ACCOUNTS" {
                    json!(accounts.get(&k).map(|v| v.join(", ")).unwrap_or_default())
                } else {
                    src.get(r, c).clone()
                }
            })
            .collect();
        if let Some((_, f)) = out.iter_mut().find(|(b, _)| b == *a) {
            f.rows.push(row);
        }
    }
    out.retain(|(_, f)| !f.rows.is_empty());
    out
}

/// One size that can be bought now.
#[derive(Debug, Clone)]
struct Size {
    label: String,
    stock: i64,
    mrp: f64,
    price: f64,
}

fn sizes_in_stock(style: &Value) -> Vec<Size> {
    let mut out = vec![];
    for size in style
        .get("sizes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let sellers: Vec<&Value> = size
            .get("sizeSellerData")
            .and_then(Value::as_array)
            .map(|s| {
                s.iter()
                    .filter(|x| int(x.get("availableCount").unwrap_or(&Value::Null)) > 0)
                    .collect()
            })
            .unwrap_or_default();
        if !truthy(size.get("available").unwrap_or(&Value::Null)) || sellers.is_empty() {
            continue;
        }
        let null = Value::Null;
        fn get<'a>(s: &'a Value, k: &str) -> &'a Value {
            static NULL: Value = Value::Null;
            s.get(k).unwrap_or(&NULL)
        }
        let smrp = style.get("mrp").unwrap_or(&null);
        let mrp = sellers
            .iter()
            .map(|s| float(or(or(get(s, "mrp"), smrp), &json!(0))))
            .fold(f64::NEG_INFINITY, f64::max);
        let m = json!(mrp);
        let price = sellers
            .iter()
            .map(|s| float(or(or(get(s, "discountedPrice"), get(s, "mrp")), &m)))
            .fold(f64::INFINITY, f64::min);
        out.push(Size {
            label: bundle::or_empty(size.get("label").unwrap_or(&null)),
            stock: sellers.iter().map(|s| int(get(s, "availableCount"))).sum(),
            mrp,
            price,
        });
    }
    out
}

/// Python `check`: the CHECK_COLUMNS (and ERROR) of one style's buyer-side answer.
pub fn check(answer: &Value) -> Vec<Value> {
    if !answer.is_object() {
        let e = bundle::text(answer).unwrap_or_else(|| "None".into());
        let status = if e == "NOT FOUND" { "NOT FOUND" } else { "NOT CHECKED" };
        let mut row = vec![Value::Null; CHECK_COLUMNS.len()];
        row[0] = json!(status);
        row.push(json!(e));
        return row;
    }
    let sizes = sizes_in_stock(answer);
    let at_mrp: Vec<&Size> = sizes.iter().filter(|s| s.price >= s.mrp && s.mrp > 0.0).collect();
    let status = if sizes.is_empty() {
        "OUT OF STOCK"
    } else if at_mrp.len() == sizes.len() {
        "ZERO TD"
    } else if !at_mrp.is_empty() {
        "PART ZERO TD"
    } else {
        "DISCOUNTED"
    };
    let sellers: BTreeSet<String> = answer
        .get("sellers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|s| {
                    let n = or(
                        s.get("displayName").unwrap_or(&Value::Null),
                        s.get("sellerName").unwrap_or(&Value::Null),
                    );
                    bundle::or_empty(n).trim().to_string()
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mrp = if sizes.is_empty() {
        answer.get("mrp").and_then(|m| match m {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        })
    } else {
        Some(sizes.iter().map(|s| s.mrp).fold(f64::NEG_INFINITY, f64::max))
    };
    let opt = |x: Option<f64>| x.map_or(Value::Null, |v| json!(v));
    vec![
        json!(status),
        opt(mrp),
        opt((!sizes.is_empty()).then(|| sizes.iter().map(|s| s.price).fold(f64::INFINITY, f64::min))),
        opt((!sizes.is_empty())
            .then(|| pyfmt::round(pyfmt::sum(sizes.iter().map(|s| s.price)) / sizes.len() as f64, 2))),
        json!(at_mrp.iter().map(|s| s.label.as_str()).collect::<Vec<_>>().join(", ")),
        json!(at_mrp.iter().map(|s| s.stock).sum::<i64>()),
        json!(sizes.iter().map(|s| s.stock).sum::<i64>()),
        json!(sellers.into_iter().collect::<Vec<_>>().join(", ")),
        json!(format!(
            "https://www.myntra.com/{}",
            bundle::text(answer.get("id").unwrap_or(&Value::Null)).unwrap_or_else(|| "None".into())
        )),
        Value::Null,
    ]
}

fn with_check_columns(f: &Frame, found: &HashMap<i64, Vec<Value>>) -> Frame {
    let mut cols: Vec<&str> = f.columns.iter().map(String::as_str).collect();
    cols.extend(CHECK_COLUMNS);
    cols.push("ERROR");
    let mut out = Frame::new(&cols);
    let empty = vec![Value::Null; CHECK_COLUMNS.len() + 1];
    for r in &f.rows {
        let c = id_of(f.get(r, "STYLE ID"))
            .and_then(|i| found.get(&i))
            .unwrap_or(&empty);
        let mut row = r.clone();
        row.extend(c.iter().cloned());
        out.rows.push(row);
    }
    out
}

fn sku(f: &Frame, r: &[Value]) -> Value {
    let fin = f.get(r, "FINAL SKU");
    if fin.is_null() {
        f.get(r, "MY SKU").clone()
    } else {
        fin.clone()
    }
}

fn flagged_of(f: &Frame) -> Vec<Vec<Value>> {
    let mut rows: Vec<Vec<Value>> = f
        .rows
        .iter()
        .filter(|r| f.get(r, "STATUS").as_str().is_some_and(|s| FLAGGED.contains(&s)))
        .cloned()
        .collect();
    let stock = |r: &[Value]| f.get(r, "STOCK AT MRP").as_i64();
    rows.sort_by(|a, b| match (stock(a), stock(b)) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    rows
}

const SUMMARY_COLUMNS: [&str; 9] = [
    "ACCOUNT",
    "STYLES",
    "ZERO TD",
    "PART ZERO TD",
    "STOCK AT MRP",
    "DISCOUNTED",
    "OUT OF STOCK",
    "NOT FOUND",
    "NOT CHECKED",
];

/// Python `summarise`: [ACCOUNT, STYLES, ZERO TD, PART ZERO TD, STOCK AT MRP, DISCOUNTED, OUT OF STOCK, NOT FOUND,
/// NOT CHECKED].
fn summarise(account: &str, f: &Frame) -> (String, [i64; 8]) {
    let n = |s: &str| f.rows.iter().filter(|r| f.get(r, "STATUS").as_str() == Some(s)).count() as i64;
    let stock: i64 = f.rows.iter().filter_map(|r| f.get(r, "STOCK AT MRP").as_i64()).sum();
    (
        account.to_string(),
        [
            f.rows.len() as i64,
            n("ZERO TD"),
            n("PART ZERO TD"),
            stock,
            n("DISCOUNTED"),
            n("OUT OF STOCK"),
            n("NOT FOUND"),
            n("NOT CHECKED"),
        ],
    )
}

fn short_sku(v: &Value) -> String {
    esc(&bundle::or_empty(v).chars().take(22).collect::<String>())
}

/// Python `message`.
pub fn message(checked: &[(String, Frame)], when: NaiveDateTime, times: Option<&HashMap<i64, i64>>) -> String {
    let rows: Vec<(String, [i64; 8])> = checked.iter().map(|(a, f)| summarise(a, f)).collect();
    let flagged: i64 = rows.iter().map(|r| r.1[1] + r.1[2]).sum();
    let mut out = vec![
        format!("🏷 <b>Myntra zero TD · {}</b>", when.format("%d %b, %I:%M %p")),
        String::new(),
    ];
    out.push(if flagged > 0 {
        format!("⚠️ {flagged} styles live at MRP")
    } else {
        "✅ No style live at MRP".into()
    });
    for ((account, s), (_, f)) in rows.iter().zip(checked) {
        let n = s[1] + s[2];
        out.push(String::new());
        out.push(
            format!("<b>{account}</b>: {n} at MRP")
                + &if s[2] > 0 {
                    format!(" ({} some sizes)", s[2])
                } else {
                    String::new()
                }
                + &if n > 0 {
                    format!(", {} pcs", pyfmt::thousands(s[3]))
                } else {
                    String::new()
                },
        );
        for r in flagged_of(f).iter().take(TOP) {
            let id = f.get(r, "STYLE ID");
            let times_n = id_of(id).and_then(|i| times.and_then(|t| t.get(&i)).copied());
            out.push(
                format!(
                    "• <a href=\"{}\">{}</a> {}: ₹{}, {} pcs",
                    bundle::text(f.get(r, "LINK")).unwrap_or_else(|| "None".into()),
                    bundle::text(id).unwrap_or_default(),
                    short_sku(&sku(f, r)),
                    pyfmt::thousands_fixed(float(f.get(r, "MRP")), 0),
                    pyfmt::thousands(int(f.get(r, "STOCK AT MRP")))
                ) + &match times_n {
                    Some(t) if t > 1 => format!(" · {t}x in {}", when.format("%b")),
                    _ => String::new(),
                },
            );
        }
    }
    let checked_n: i64 = rows.iter().map(|r| r.1[0] - r.1[7]).sum();
    let unchecked: i64 = rows.iter().map(|r| r.1[7]).sum();
    out.push(String::new());
    out.push(format!(
        "🔎 {} styles checked on myntra.com",
        pyfmt::thousands(checked_n)
    ));
    if unchecked > 0 {
        out.push(format!("⚠️ {unchecked} styles not checked (no answer)"));
    }
    if flagged > 0 {
        out.push("👉 Put the TD on these styles (sheet attached)".into());
    }
    out.join("\n")
}

/// Python `asp_table`.
pub fn asp_table(
    checked: &[(String, Frame)],
    price: Option<&Table>,
    found: &HashMap<i64, Vec<Value>>,
    master: Option<&[(String, Table)]>,
) -> Frame {
    // (id, ACCOUNTS, BRAND, SKU, TP WITH GST, IN)
    let mut zero: Vec<(Value, Value, Value, Value)> = vec![];
    for (_, f) in checked {
        for r in &f.rows {
            zero.push((
                f.get(r, "STYLE ID").clone(),
                f.get(r, "ACCOUNTS").clone(),
                f.get(r, "BRAND").clone(),
                sku(f, r),
            ));
        }
    }
    let prices: Vec<(Value, Value)> = price
        .map(|t| {
            t.rows
                .iter()
                .map(|r| (t.cell(r, "STYLE ID").clone(), t.cell(r, "TP WITH GST").clone()))
                .collect()
        })
        .unwrap_or_default();
    let zero_ids: HashSet<String> = zero.iter().map(|z| z.0.to_string()).collect();
    let price_ids: HashSet<String> = prices.iter().map(|p| p.0.to_string()).collect();
    let mut rows: Vec<[Value; 6]> = vec![];
    let mut matched: HashSet<String> = HashSet::new();
    for (id, acc, brand, s) in &zero {
        let tps: Vec<&Value> = prices
            .iter()
            .filter(|p| !id.is_null() && p.0 == *id)
            .map(|p| &p.1)
            .collect();
        if !tps.is_empty() {
            matched.insert(id.to_string());
        }
        let tp_list: Vec<Value> = if tps.is_empty() {
            vec![Value::Null]
        } else {
            tps.into_iter().cloned().collect()
        };
        for tp in tp_list {
            rows.push([id.clone(), acc.clone(), brand.clone(), s.clone(), tp, Value::Null]);
        }
    }
    for (id, tp) in &prices {
        if !matched.contains(&id.to_string()) {
            rows.push([
                id.clone(),
                Value::Null,
                Value::Null,
                Value::Null,
                tp.clone(),
                Value::Null,
            ]);
        }
    }
    for r in &mut rows {
        let k = r[0].to_string();
        r[5] = json!(match (zero_ids.contains(&k), price_ids.contains(&k)) {
            (true, true) => "BOTH",
            (true, false) => "ZERO TD SHEET",
            _ => "PRICE CHECK",
        });
    }
    let mut seen: HashSet<String> = HashSet::new();
    rows.retain(|r| seen.insert(r[0].to_string()));
    if let Some(master) = master.filter(|m| !m.is_empty()) {
        // style -> (accounts, brand, sku) over the master's accounts
        let mut by: Vec<(String, Vec<String>, Value, Value)> = vec![];
        let mut at: HashMap<String, usize> = HashMap::new();
        for (a, t) in master {
            for r in &t.rows {
                let k = t.cell(r, "STYLE ID").to_string();
                let i = *at.entry(k.clone()).or_insert_with(|| {
                    by.push((k, vec![], Value::Null, Value::Null));
                    by.len() - 1
                });
                let e = &mut by[i];
                if !e.1.contains(a) {
                    e.1.push(a.clone());
                }
                let brand = t.cell(r, "BRAND");
                if e.2.is_null() && !brand.is_null() {
                    e.2 = brand.clone();
                }
                let fin = t.cell(r, "FINAL SKU");
                let s = if fin.is_null() { t.cell(r, "MY SKU") } else { fin };
                if e.3.is_null() && !s.is_null() {
                    e.3 = s.clone();
                }
            }
        }
        for r in &mut rows {
            if let Some(e) = at.get(&r[0].to_string()).map(|i| &by[*i]) {
                if r[1].is_null() {
                    r[1] = json!(e.1.join(", "));
                }
                if r[2].is_null() {
                    r[2] = e.2.clone();
                }
                if r[3].is_null() {
                    r[3] = e.3.clone();
                }
            }
        }
    }
    let mut out = Frame::new(&ASP_COLUMNS);
    let empty = vec![Value::Null; CHECK_COLUMNS.len() + 1];
    for r in rows {
        let c = id_of(&r[0]).and_then(|i| found.get(&i)).unwrap_or(&empty);
        let ck = |name: &str| c[CHECK_COLUMNS.iter().position(|x| *x == name).unwrap_or(0)].clone();
        out.rows.push(vec![
            r[0].clone(),
            r[5].clone(),
            r[1].clone(),
            r[2].clone(),
            r[3].clone(),
            ck("STATUS"),
            ck("MRP"),
            ck("ASP"),
            ck("SELLING PRICE"),
            r[4].clone(),
            ck("TOTAL STOCK"),
            ck("LINK"),
        ]);
    }
    out
}

/// Python `asp_band`: ASP from low to high, highest first.
pub fn asp_band(asp: &Frame, low: f64, high: f64) -> Frame {
    let a = asp.at("ASP");
    let mut out = Frame {
        columns: asp.columns.clone(),
        rows: vec![],
    };
    out.rows = asp
        .rows
        .iter()
        .filter(|r| r[a].as_f64().is_some_and(|x| x >= low && x <= high))
        .cloned()
        .collect();
    out.rows
        .sort_by(|x, y| y[a].as_f64().unwrap_or(0.0).total_cmp(&x[a].as_f64().unwrap_or(0.0)));
    out
}

/// Python `asp_message`.
pub fn asp_message(asp: &Frame, when: NaiveDateTime, low: f64, high: f64) -> String {
    let band = asp_band(asp, low, high);
    let priced = asp.rows.iter().filter(|r| !asp.get(r, "ASP").is_null()).count() as i64;
    let (lo, hi) = (pyfmt::g(low), pyfmt::g(high));
    let mut out = vec![
        format!("💰 <b>Myntra ASP {lo}-{hi} · {}</b>", when.format("%d %b, %I:%M %p")),
        String::new(),
        format!(
            "{} styles with ASP ₹{lo}-{hi} (of {} in stock, {} checked)",
            pyfmt::thousands(band.rows.len() as i64),
            pyfmt::thousands(priced),
            pyfmt::thousands(asp.rows.len() as i64)
        ),
    ];
    let mut counts: Vec<(String, i64)> = vec![];
    for r in &band.rows {
        let k = bundle::text(band.get(r, "IN")).unwrap_or_else(|| "None".into());
        match counts.iter_mut().find(|c| c.0 == k) {
            Some(c) => c.1 += 1,
            None => counts.push((k, 1)),
        }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    out.extend(counts.iter().map(|(k, n)| format!("• {k}: {}", pyfmt::thousands(*n))));
    for r in band.rows.iter().take(10) {
        let mrp = band.get(r, "MRP");
        out.push(format!(
            "• <a href=\"{}\">{}</a> {}: ASP ₹{}, MRP ₹{}",
            bundle::text(band.get(r, "LINK")).unwrap_or_else(|| "None".into()),
            bundle::text(band.get(r, "STYLE ID")).unwrap_or_else(|| "None".into()),
            short_sku(band.get(r, "SKU")),
            pyfmt::thousands_fixed(float(band.get(r, "ASP")), 0),
            pyfmt::thousands_fixed(if truthy(mrp) { float(mrp) } else { 0.0 }, 0)
        ));
    }
    let missing = asp
        .rows
        .iter()
        .filter(|r| asp.get(r, "STATUS").as_str() == Some("NOT CHECKED"))
        .count();
    if missing > 0 {
        out.push(format!("⚠️ {missing} styles not checked (no answer): no ASP"));
    }
    out.push("Full list in the sheet attached".into());
    out.join("\n")
}

/// The group lines ("• BOTH: 3") come from an unordered Polars group-by: equal counts may come in any order, so
/// each run of them is sorted before the texts are compared.
fn steady(text: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let group = |l: &str| {
        ["• BOTH: ", "• ZERO TD SHEET: ", "• PRICE CHECK: "]
            .iter()
            .any(|p| l.starts_with(p))
    };
    let mut i = 0;
    while i < lines.len() {
        let j = (i..lines.len()).find(|k| !group(&lines[*k])).unwrap_or(lines.len());
        if j > i {
            lines[i..j].sort();
            i = j;
        } else {
            i += 1;
        }
    }
    lines.join("\n")
}

/// The workbook's tabs: SUMMARY, ALL ACCOUNTS, a tab per account, the ASP band, NOT CHECKED.
fn tabs(checked: &[(String, Frame)], asp: Option<&Frame>, low: f64, high: f64) -> Vec<(String, Frame)> {
    let mut summary = Frame::new(&SUMMARY_COLUMNS);
    for (a, f) in checked {
        let (acc, s) = summarise(a, f);
        let mut row = vec![json!(acc)];
        row.extend(s.iter().map(|x| json!(x)));
        summary.rows.push(row);
    }
    let mut cols: Vec<&str> = SHEET_COLUMNS.to_vec();
    cols.extend(CHECK_COLUMNS);
    let flagged: Vec<(String, Frame)> = checked
        .iter()
        .map(|(a, f)| {
            let mut t = Frame::new(&cols);
            t.rows = flagged_of(f)
                .iter()
                .map(|r| cols.iter().map(|c| f.get(r, c).clone()).collect())
                .collect();
            (a.clone(), t)
        })
        .collect();
    let mut all = Frame::new(&["STYLE ID", "SKU", "SELLING PRICE"]);
    let mut seen: HashSet<String> = HashSet::new();
    for (_, f) in &flagged {
        for r in &f.rows {
            if seen.insert(f.get(r, "STYLE ID").to_string()) {
                all.rows.push(vec![
                    f.get(r, "STYLE ID").clone(),
                    sku(f, r),
                    f.get(r, "SELLING PRICE").clone(),
                ]);
            }
        }
    }
    let mut unchecked = Frame::new(&["ACCOUNT", "STYLE ID", "MY SKU", "ERROR"]);
    for (a, f) in checked {
        for r in f
            .rows
            .iter()
            .filter(|r| f.get(r, "STATUS").as_str() == Some("NOT CHECKED"))
        {
            unchecked.rows.push(vec![
                json!(a),
                f.get(r, "STYLE ID").clone(),
                f.get(r, "MY SKU").clone(),
                f.get(r, "ERROR").clone(),
            ]);
        }
    }
    let mut out = vec![("SUMMARY".to_string(), summary), (ALL_TAB.to_string(), all)];
    out.extend(flagged);
    if let Some(asp) = asp {
        out.push((ASP_TAB.to_string(), asp_band(asp, low, high)));
    }
    if !unchecked.rows.is_empty() {
        out.push(("NOT CHECKED".to_string(), unchecked));
    }
    out
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-zero-td");
    let accounts: Vec<String> = b
        .get("accounts")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(bundle::text).collect())
        .unwrap_or_default();
    let sheets = accounts_tables(b.get("sheets"));
    let master_v = b.get("master").filter(|v| !v.is_null());
    let master = master_v.map(|v| accounts_tables(Some(v)));
    let limit = b.get("limit").and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut mine = merge_accounts(&with_master(&sheets, master.as_deref()), &accounts);
    if limit > 0 {
        for (_, f) in &mut mine {
            f.rows.truncate(limit);
        }
    }
    let py_merged = accounts_tables(b.get("merged"));
    let as_texts = |v: Vec<(String, Value)>| json!(v.into_iter().map(|(a, t)| json!([a, t])).collect::<Vec<_>>());
    rep.value(
        "styles once each, with the master",
        &as_texts(mine.iter().map(|(a, f)| (a.clone(), f.texts())).collect()),
        &as_texts(py_merged.iter().map(|(a, t)| (a.clone(), table_texts(t))).collect()),
    );
    // the checks run on Python's own merged tables, so a difference above is not counted again below
    let merged: Vec<(String, Frame)> = py_merged
        .iter()
        .map(|(a, t)| {
            let cols: Vec<&str> = t.columns.iter().map(String::as_str).collect();
            (a.clone(), Frame::of(t, &cols))
        })
        .collect();
    let Some(answers) = b.get("answers").and_then(Value::as_array) else {
        return Ok(rep); // the run stopped before asking myntra.com
    };
    let found: HashMap<i64, Vec<Value>> = answers
        .iter()
        .filter_map(|p| Some((p.get(0)?.as_i64()?, check(p.get(1)?))))
        .collect();
    let checked: Vec<(String, Frame)> = merged
        .iter()
        .map(|(a, f)| (a.clone(), with_check_columns(f, &found)))
        .collect();
    let Some(py_checked) = b.get("checked") else {
        return Ok(rep);
    };
    let to_v = |v: &[(String, Frame)]| {
        json!(
            v.iter()
                .map(|(a, f)| json!([a, {"columns": f.columns, "rows": f.rows}]))
                .collect::<Vec<_>>()
        )
    };
    let py_c: Vec<(String, Frame)> = accounts_tables(Some(py_checked))
        .iter()
        .map(|(a, t)| {
            let cols: Vec<&str> = t.columns.iter().map(String::as_str).collect();
            (a.clone(), Frame::of(t, &cols))
        })
        .collect();
    rep.value("styles checked", &to_v(&checked), &to_v(&py_c));
    let when = b.time("when")?;
    let range = b.need("asp_range")?;
    let low = bundle::num(range.get(0).context("asp low")?).context("asp low")?;
    let high = bundle::num(range.get(1).context("asp high")?).context("asp high")?;
    let price = b.get("price").filter(|v| !v.is_null()).map(Table::from_value);
    let asp = asp_table(&checked, price.as_ref(), &found, master.as_deref());
    rep.value("ASP table", &asp.texts(), &table_texts(&b.table("asp")?));
    let times: Option<HashMap<i64, i64>> = b.get("times").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(|p| Some((p.get(0)?.as_i64()?, p.get(1)?.as_i64()?)))
            .collect()
    });
    rep.text(
        "telegram",
        &message(&checked, when, times.as_ref()),
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
    );
    if let Some(book) = b.get("book") {
        let mine: Vec<(String, Value)> = tabs(&checked, Some(&asp), low, high)
            .into_iter()
            .map(|(n, f)| (n, f.texts()))
            .collect();
        let py: Vec<(String, Value)> = accounts_tables(Some(book))
            .iter()
            .map(|(n, t)| (n.clone(), table_texts(t)))
            .collect();
        rep.value("workbook tabs", &as_texts(mine), &as_texts(py));
    }
    if let Some(text) = b.get("asp_text").and_then(Value::as_str) {
        rep.text(
            "ASP telegram",
            &steady(&asp_message(&asp, when, low, high)),
            &steady(text),
        );
    }
    Ok(rep)
}
