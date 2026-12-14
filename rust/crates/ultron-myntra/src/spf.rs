//! Myntra SPF master (Python `src/ultron/workings/myntra_spf/engine.py`): the values the master's formula columns
//! are saved with (`row_values`: RETURN MONTH, AGE, FINAL RETURN STATUS, CLAIM TYPE, CLAIM STATUS, NET, a cell
//! overwritten by hand kept), one row per order line (`drop_duplicates`) and the SUMMARY sheet's cells
//! (`write_summary`). Reading the reports, OMSGuru, the portal's tickets and Drive stay in Python.

use std::collections::{BTreeSet, HashSet};

use anyhow::{Result, anyhow};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Value, json};

use crate::bundle::Bundle;
use crate::compare::Report;
use crate::pyfmt;

pub const SHEETS: [&str; 3] = ["MAIN", "DBCC", "FMCC"];
pub const FIELDS: [&str; 16] = [
    "order_line_id",
    "return_created_date",
    "deliver_to_seller_date",
    "SPF PAID",
    "TICKET ID",
    "STATUS",
    "OMSGURU STATUS",
    "MANUAL RETURN STATUS",
    "ORDER SETTLEMENT",
    "RETURN DEBIT",
    "RETURN CHARGE",
    "status",
    "type",
    "return_tracking_number",
    "model",
    "ORDER AMOUNT",
];
pub const FORMULA_COLS: [&str; 6] = [
    "RETURN MONTH",
    "AGE (DAYS)",
    "CLAIM STATUS",
    "CLAIM TYPE",
    "FINAL RETURN STATUS",
    "NET",
];
const NOT_WORKED_MODELS: [&str; 2] = ["SJIT", "FBM"];

/// A Python cell value.
#[derive(Debug, Clone, PartialEq)]
pub enum Py {
    None,
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Date(NaiveDate),
    DateTime(NaiveDateTime),
}

impl Py {
    /// A recorded `[kind, value]` (null: None).
    pub fn from_typed(v: &Value) -> Py {
        let (Some(kind), Some(x)) = (v.get(0).and_then(Value::as_str), v.get(1)) else {
            return Py::None;
        };
        let s = x.as_str().unwrap_or_default();
        match kind {
            "str" => Py::Str(s.to_string()),
            "int" => x.as_i64().map_or(Py::None, Py::Int),
            "float" => x.as_f64().map_or(Py::None, Py::Float),
            "bool" => x.as_bool().map_or(Py::None, Py::Bool),
            "date" => NaiveDate::parse_from_str(s, "%Y-%m-%d").map_or(Py::None, Py::Date),
            "datetime" => NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").map_or(Py::None, Py::DateTime),
            _ => Py::None,
        }
    }

    pub fn typed(&self) -> Value {
        match self {
            Py::None => Value::Null,
            Py::Str(s) => json!(["str", s]),
            Py::Int(n) => json!(["int", n]),
            Py::Float(f) => json!(["float", f]),
            Py::Bool(b) => json!(["bool", b]),
            Py::Date(d) => json!(["date", d.format("%Y-%m-%d").to_string()]),
            Py::DateTime(t) => json!(["datetime", t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()]),
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Py::None => false,
            Py::Str(s) => !s.is_empty(),
            Py::Int(n) => *n != 0,
            Py::Float(f) => *f != 0.0,
            Py::Bool(b) => *b,
            Py::Date(_) | Py::DateTime(_) => true,
        }
    }

    /// Python `str(v)`.
    fn text(&self) -> String {
        match self {
            Py::None => "None".into(),
            Py::Str(s) => s.clone(),
            Py::Int(n) => n.to_string(),
            Py::Float(f) => pyfmt::float_str(*f),
            Py::Bool(b) => (if *b { "True" } else { "False" }).into(),
            Py::Date(d) => d.format("%Y-%m-%d").to_string(),
            Py::DateTime(t) => {
                if t.and_utc().timestamp_subsec_micros() == 0 {
                    t.format("%Y-%m-%d %H:%M:%S").to_string()
                } else {
                    t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
                }
            }
        }
    }

    /// Python `str(v or '')`.
    fn or_text(&self) -> String {
        if self.truthy() { self.text() } else { String::new() }
    }

    /// engine `_blank`.
    fn blank(&self) -> bool {
        match self {
            Py::None => true,
            Py::Str(s) => s.trim().is_empty(),
            _ => false,
        }
    }

    /// engine `_num`.
    fn num(&self) -> Option<f64> {
        match self {
            Py::Int(n) => Some(*n as f64),
            Py::Float(f) => Some(*f),
            _ => None,
        }
    }

    fn day(&self) -> Option<NaiveDate> {
        match self {
            Py::Date(d) => Some(*d),
            Py::DateTime(t) => Some(t.date()),
            _ => None,
        }
    }
}

/// Python's `sum()` of numbers: an int when every one is, else the float (compensated, Python 3.12).
fn py_sum(values: &[Py]) -> Py {
    if values.iter().all(|v| matches!(v, Py::Int(_))) {
        return Py::Int(values.iter().map(|v| if let Py::Int(n) = v { *n } else { 0 }).sum());
    }
    Py::Float(pyfmt::sum(values.iter().filter_map(Py::num)))
}

/// `total += v`, starting from the int 0.
fn add(total: Py, v: &Py) -> Py {
    match (&total, v) {
        (Py::Int(a), Py::Int(b)) => Py::Int(a + b),
        _ => Py::Float(total.num().unwrap_or(0.0) + v.num().unwrap_or(0.0)),
    }
}

/// One master row: the fields the rules read, the formula columns' own cells, the hand-overwritten ones.
#[derive(Debug, Clone)]
pub struct Row {
    pub fields: Vec<Py>,
    pub formula: Vec<Py>,
    pub locked: Vec<String>,
}

impl Row {
    pub fn get(&self, h: &str) -> &Py {
        static NONE: Py = Py::None;
        match FIELDS.iter().position(|f| *f == h) {
            Some(i) => &self.fields[i],
            None => FORMULA_COLS
                .iter()
                .position(|f| *f == h)
                .map_or(&NONE, |i| &self.formula[i]),
        }
    }
}

/// engine `row_values`: the six formula values, in FORMULA_COLS order.
pub fn row_values(rec: &Row, today: NaiveDate) -> Vec<Py> {
    let locked = |h: &str| rec.locked.iter().any(|l| l == h);
    let get = |h: &str, calc: &dyn Fn() -> Py| if locked(h) { rec.get(h).clone() } else { calc() };
    let rcd = rec.get("return_created_date");
    let dlv = rec.get("deliver_to_seller_date");
    let month_day = (if dlv.blank() { None } else { dlv.day() }).or_else(|| rcd.day());
    let month = get("RETURN MONTH", &|| {
        Py::Str(month_day.map_or(String::new(), |d| d.format("%Y-%m").to_string()))
    });
    let start = if dlv.blank() { rcd.day() } else { dlv.day() };
    let age = get("AGE (DAYS)", &|| {
        start.map_or(Py::Str(String::new()), |s| Py::Int((today - s).num_days().max(0)))
    });
    let upper = |h: &str| rec.get(h).or_text().to_uppercase();
    let fin = get("FINAL RETURN STATUS", &|| {
        let s = if !rec.get("SPF PAID").blank() {
            "SPF Paid"
        } else if !rec.get("TICKET ID").blank()
            && ["ACCEPT", "INVOICE_INITIATED", "PAYMENT_COMPLETED"].contains(&upper("STATUS").as_str())
        {
            "SPF Accepted"
        } else {
            let (oms, man) = (upper("OMSGURU STATUS"), upper("MANUAL RETURN STATUS"));
            if oms.contains("RECEIVED") || man.contains("RECEIVED") || man.contains("PICKUP NOT DONE") {
                "Return Received"
            } else if rec.get("ORDER SETTLEMENT").num().is_some()
                && rec.get("RETURN DEBIT").blank()
                && rec.get("RETURN CHARGE").blank()
            {
                "Payment Received"
            } else {
                ""
            }
        };
        Py::Str(s.into())
    });
    let ctype = get("CLAIM TYPE", &|| {
        let st = rec.get("status").or_text().to_lowercase();
        let s = if fin == Py::Str("Return Received".into()) {
            "RECEIVED"
        } else if !dlv.blank() || st == "ret delivered" || st == "delivered" {
            "RETURN NOT RECEIVED"
        } else if ["ret created", "ret dispatched", "rto created", "dispatched"].contains(&st.as_str()) {
            "RETURN IN TRANSIT"
        } else if rec.get("type").or_text().to_lowercase() == "return" && rec.get("return_tracking_number").blank() {
            "NO RETURN TRACKING"
        } else {
            "RETURN IN TRANSIT"
        };
        Py::Str(s.into())
    });
    let status = get("CLAIM STATUS", &|| {
        let s = if !rec.get("TICKET ID").blank() {
            "CLAIM DONE"
        } else if NOT_WORKED_MODELS.contains(&upper("model").as_str())
            || age.num().is_none()
            || !["", "Payment Received"].contains(&fin.or_text().trim())
        {
            "NON ELIGIBLE"
        } else {
            let a = age.num().unwrap_or(0.0);
            if !dlv.blank() {
                if a <= 7.0 { "ELIGIBLE" } else { "EXPIRED" }
            } else if a < 60.0 {
                "UPCOMING CLAIM"
            } else if a <= 120.0 {
                "ELIGIBLE"
            } else {
                "EXPIRED"
            }
        };
        Py::Str(s.into())
    });
    let net = get("NET", &|| {
        let legs: Vec<Py> = ["ORDER SETTLEMENT", "RETURN DEBIT", "SPF PAID"]
            .iter()
            .map(|h| rec.get(h).clone())
            .filter(|v| v.num().is_some())
            .collect();
        if legs.is_empty() {
            Py::Str(String::new())
        } else {
            py_sum(&legs)
        }
    });
    vec![month, age, status, ctype, fin, net]
}

fn line_key(v: &Py) -> Option<String> {
    match v {
        Py::None => None,
        Py::Str(s) if s.is_empty() => None,
        _ => Some(v.text().trim().to_string()),
    }
}

/// engine `drop_duplicates`: which order lines stay, per account sheet and per account's in-transit rows.
pub fn drop_duplicates(accounts: &[Vec<Py>], transit: &[Vec<Py>]) -> (Vec<Vec<Py>>, Vec<Vec<Py>>) {
    let mut on_accounts: HashSet<String> = HashSet::new();
    let mut acc_out = vec![];
    for lines in accounts {
        let (mut seen, mut keep) = (HashSet::new(), vec![]);
        for l in lines {
            match line_key(l) {
                None => keep.push(l.clone()),
                Some(k) => {
                    if seen.insert(k) {
                        keep.push(l.clone());
                    }
                }
            }
        }
        on_accounts.extend(seen);
        acc_out.push(keep);
    }
    let mut tr_out = vec![];
    for lines in transit {
        let (mut seen, mut keep) = (HashSet::new(), vec![]);
        for l in lines {
            if let Some(k) = line_key(l) {
                if on_accounts.contains(&k) || seen.contains(&k) {
                    continue;
                }
                seen.insert(k);
            }
            keep.push(l.clone());
        }
        tr_out.push(keep);
    }
    (acc_out, tr_out)
}

/// (label, where: "" both / "t" in transit only / "a" account sheets only, sum column, criteria)
type Col = (
    &'static str,
    &'static str,
    Option<&'static str>,
    Vec<(&'static str, Vec<&'static str>)>,
);

fn summary_cols() -> Vec<Col> {
    let pending = || vec![("FINAL RETURN STATUS", vec![""])];
    vec![
        ("TOTAL RETURNS", "", None, vec![]),
        (
            "RETURN RECEIVED",
            "",
            None,
            vec![("FINAL RETURN STATUS", vec!["Return Received"])],
        ),
        (
            "SPF / PAYMENT SETTLED",
            "",
            None,
            vec![(
                "FINAL RETURN STATUS",
                vec!["SPF Paid", "SPF Accepted", "Payment Received"],
            )],
        ),
        ("IN TRANSIT", "t", None, pending()),
        ("IN TRANSIT AMT", "t", Some("ORDER AMOUNT"), pending()),
        ("DELIVERED PENDING", "a", None, pending()),
        ("DELIVERED PENDING AMT", "a", Some("ORDER AMOUNT"), pending()),
        ("ELIGIBLE CLAIMS", "", None, vec![("CLAIM STATUS", vec!["ELIGIBLE"])]),
        (
            "ELIGIBLE CLAIM AMT",
            "",
            Some("ORDER AMOUNT"),
            vec![("CLAIM STATUS", vec!["ELIGIBLE"])],
        ),
        (
            "UPCOMING CLAIM AMT",
            "",
            Some("ORDER AMOUNT"),
            vec![("CLAIM STATUS", vec!["UPCOMING CLAIM"])],
        ),
        ("CLAIM DONE", "", None, vec![("CLAIM STATUS", vec!["CLAIM DONE"])]),
        ("SPF PAID AMT", "", Some("SPF PAID"), vec![]),
    ]
}

/// A row with the formula values it is saved with.
pub struct Worked<'a> {
    pub row: &'a Row,
    pub calc: Vec<Py>,
}

impl Worked<'_> {
    /// engine `_value`.
    fn value(&self, h: &str) -> &Py {
        match FORMULA_COLS.iter().position(|f| *f == h) {
            Some(i) => &self.calc[i],
            None => self.row.get(h),
        }
    }

    fn excluded(&self) -> bool {
        NOT_WORKED_MODELS.contains(&self.row.get("model").or_text().to_uppercase().as_str())
    }
}

fn same(a: &Py, b: &str) -> bool {
    let a = if matches!(a, Py::None) { String::new() } else { a.text() };
    a.trim().to_uppercase() == b.trim().to_uppercase()
}

/// engine `write_summary` (by return month): its cells as [row, column, value].
pub fn summary(accounts: &[Vec<Worked>], transit: &[Vec<Worked>]) -> Vec<Value> {
    let cols = summary_cols();
    let mut cells: Vec<Value> = vec![];
    let head: Vec<&str> = ["ACCOUNT", "RETURN MONTH"]
        .into_iter()
        .chain(cols.iter().map(|c| c.0))
        .collect();
    for (i, h) in head.iter().enumerate() {
        cells.push(json!([0, i, Py::Str((*h).into()).typed()]));
    }
    let num = |v: &Py| match v {
        Py::Int(n) => json!(n),
        Py::Float(f) => json!(f),
        _ => json!(0),
    };
    let mut values: std::collections::HashMap<(usize, usize), Py> = std::collections::HashMap::new();
    let put_total = |cells: &mut Vec<Value>,
                     values: &mut std::collections::HashMap<(usize, usize), Py>,
                     r: usize,
                     account: &str,
                     label: &str,
                     span: Vec<usize>| {
        cells.push(json!([r - 1, 0, Py::Str(account.into()).typed()]));
        cells.push(json!([r - 1, 1, Py::Str(label.into()).typed()]));
        for j in 3..3 + cols.len() {
            let parts: Vec<Py> = span
                .iter()
                .map(|x| values.get(&(*x, j)).cloned().unwrap_or(Py::Int(0)))
                .collect();
            let v = py_sum(&parts);
            cells.push(json!([r - 1, j - 1, num(&v)]));
            values.insert((r, j), v);
        }
    };
    let n_transit: usize = transit.iter().map(Vec::len).sum();
    let mut r = 2;
    let mut totals = vec![];
    for (k, name) in SHEETS.iter().enumerate() {
        let empty = vec![];
        let acc = accounts.get(k).unwrap_or(&empty);
        let tr = transit.get(k).unwrap_or(&empty);
        let buckets: BTreeSet<String> = acc
            .iter()
            .chain(tr.iter())
            .filter(|w| !w.excluded())
            .map(|w| w.value("RETURN MONTH"))
            .filter(|m| !m.or_text().trim().is_empty())
            .map(|m| m.text().trim().to_string())
            .collect();
        if buckets.is_empty() {
            continue;
        }
        let transit_recs: &[Worked] = if n_transit > 0 { tr } else { &[] };
        let first = r;
        for bk in &buckets {
            cells.push(json!([r - 1, 0, Py::Str((*name).into()).typed()]));
            cells.push(json!([r - 1, 1, Py::Str(bk.clone()).typed()]));
            for (j, (_, place, val, crit)) in cols.iter().enumerate().map(|(i, c)| (i + 3, c)) {
                let parts: Vec<&[Worked]> = match *place {
                    "t" => vec![transit_recs],
                    "a" => vec![acc.as_slice()],
                    _ => vec![acc.as_slice(), transit_recs],
                };
                let mut total = Py::Int(0);
                for w in parts.into_iter().flatten() {
                    if w.excluded() || !same(w.value("RETURN MONTH"), bk) {
                        continue;
                    }
                    if !crit.iter().all(|(ch, cv)| cv.iter().any(|x| same(w.value(ch), x))) {
                        continue;
                    }
                    total = match val {
                        Some(h) => {
                            let v = w.value(h);
                            if v.num().is_some() {
                                add(total, v)
                            } else {
                                add(total, &Py::Int(0))
                            }
                        }
                        None => add(total, &Py::Int(1)),
                    };
                }
                cells.push(json!([r - 1, j - 1, num(&total)]));
                values.insert((r, j), total);
            }
            r += 1;
        }
        put_total(&mut cells, &mut values, r, name, "TOTAL", (first..r).collect());
        totals.push(r);
        r += 2;
    }
    if !totals.is_empty() {
        put_total(&mut cells, &mut values, r, "ALL", "GRAND TOTAL", totals);
    }
    cells
}

fn work(rs: &[Vec<Row>], today: NaiveDate) -> Vec<Vec<Worked<'_>>> {
    rs.iter()
        .map(|s| {
            s.iter()
                .map(|row| Worked {
                    row,
                    calc: row_values(row, today),
                })
                .collect()
        })
        .collect()
}

fn row_of(v: &Value) -> Row {
    let list = |i: usize| -> Vec<Py> {
        v.get(i)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(Py::from_typed).collect())
            .unwrap_or_default()
    };
    let locked = v
        .get(2)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    Row {
        fields: list(0),
        formula: list(1),
        locked,
    }
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-spf");
    let today = b.date("today")?;
    let sheets = |key: &str| -> Result<Vec<(String, String, Vec<Value>)>> {
        b.need(key)?
            .as_array()
            .ok_or_else(|| anyhow!("{key}: not a list"))?
            .iter()
            .map(|s| {
                Ok((
                    s.get(0).and_then(Value::as_str).unwrap_or_default().to_string(),
                    s.get(1).and_then(Value::as_str).unwrap_or_default().to_string(),
                    s.get(2).and_then(Value::as_array).cloned().unwrap_or_default(),
                ))
            })
            .collect()
    };
    let part = |list: &[(String, String, Vec<Value>)], sheet: &str| -> Vec<Vec<Value>> {
        SHEETS
            .iter()
            .map(|n| {
                list.iter()
                    .find(|(name, s, _)| name == n && s == sheet)
                    .map(|x| x.2.clone())
                    .unwrap_or_default()
            })
            .collect()
    };
    // one row per order line
    let before = sheets("before")?;
    let typed = |rows: Vec<Vec<Value>>| -> Vec<Vec<Py>> {
        rows.into_iter()
            .map(|r| r.iter().map(Py::from_typed).collect())
            .collect()
    };
    let (acc_kept, tr_kept) = drop_duplicates(&typed(part(&before, "account")), &typed(part(&before, "in transit")));
    let rows = sheets("rows")?;
    let acc_rows: Vec<Vec<Row>> = part(&rows, "account")
        .iter()
        .map(|s| s.iter().map(row_of).collect())
        .collect();
    let tr_rows: Vec<Vec<Row>> = part(&rows, "in transit")
        .iter()
        .map(|s| s.iter().map(row_of).collect())
        .collect();
    let ids = |kept: &[Vec<Py>]| {
        json!(
            kept.iter()
                .map(|s| s.iter().map(Py::typed).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        )
    };
    let py_ids = |rs: &[Vec<Row>]| {
        json!(
            rs.iter()
                .map(|s| s.iter().map(|r| r.fields[0].typed()).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        )
    };
    rep.value(
        "order lines kept on the account sheets",
        &ids(&acc_kept),
        &py_ids(&acc_rows),
    );
    rep.value("order lines kept in transit", &ids(&tr_kept), &py_ids(&tr_rows));
    // the formula values
    let (acc_w, tr_w) = (work(&acc_rows, today), work(&tr_rows, today));
    for (sheet, worked, list) in [("account", &acc_w, &rows), ("in transit", &tr_w, &rows)] {
        for (k, name) in SHEETS.iter().enumerate() {
            let mine: Vec<Value> = worked[k]
                .iter()
                .map(|w| json!(w.calc.iter().map(Py::typed).collect::<Vec<_>>()))
                .collect();
            let py: Vec<Value> = part(list, sheet)[k]
                .iter()
                .map(|r| r.get(3).cloned().unwrap_or(Value::Null))
                .collect();
            if !mine.is_empty() || !py.is_empty() {
                rep.value(&format!("{name} {sheet} formula values"), &json!(mine), &json!(py));
            }
        }
    }
    // the SUMMARY sheet
    let py_cells = b
        .get("summary")
        .and_then(|s| s.get("cells"))
        .cloned()
        .unwrap_or(Value::Null);
    rep.value("SUMMARY sheet", &json!(summary(&acc_w, &tr_w)), &py_cells);
    Ok(rep)
}
