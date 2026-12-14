//! The shadow bundle a Python AJIO TAT run writes (`src/ultron/workings/ajio_tat/shadow.py`): every input its rules
//! read and what Python made of them. A table is `{"columns", "dtypes", "rows"}`, a time "YYYY-MM-DD HH:MM:SS.ffffff".

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::NaiveDateTime;
use serde_json::Value;

use super::rules::{AjioLine, Dt, Event, OmsHist, OmsLine, Row, Summary, parse_when};

pub const VERSION: i64 = 1;

/// A recorded Polars table.
#[derive(Debug, Default)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    pub fn from_value(v: &Value) -> Self {
        let columns = v
            .get("columns")
            .and_then(Value::as_array)
            .map(|c| c.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
            .unwrap_or_default();
        let rows = v
            .get("rows")
            .and_then(Value::as_array)
            .map(|r| {
                r.iter()
                    .map(|row| row.as_array().cloned().unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        Self { columns, rows }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }

    /// A column's cells as Polars would cast them to text (a missing column: all empty).
    pub fn text(&self, name: &str) -> Vec<Option<String>> {
        let i = self.at(name);
        self.rows
            .iter()
            .map(|r| i.and_then(|i| r.get(i)).and_then(text))
            .collect()
    }

    pub fn time(&self, name: &str) -> Vec<Option<Dt>> {
        let i = self.at(name);
        self.rows
            .iter()
            .map(|r| i.and_then(|i| r.get(i)).and_then(time))
            .collect()
    }

    pub fn flag(&self, name: &str) -> Vec<Option<bool>> {
        let i = self.at(name);
        self.rows
            .iter()
            .map(|r| i.and_then(|i| r.get(i)).and_then(Value::as_bool))
            .collect()
    }

    pub fn int(&self, name: &str) -> Vec<Option<i64>> {
        let i = self.at(name);
        self.rows
            .iter()
            .map(|r| {
                i.and_then(|i| r.get(i))
                    .and_then(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()))
            })
            .collect()
    }
}

/// A JSON cell as text, the way Python's `str` / a Polars cast to Utf8 writes it.
pub fn text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(if *b { "true" } else { "false" }.into()),
        Value::Number(n) => Some(match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => i.to_string(),
            (None, Some(f)) if f.fract() == 0.0 && f.abs() < 1e16 => format!("{f:.1}"),
            _ => n.to_string(),
        }),
        other => Some(other.to_string()),
    }
}

/// A recorded time ("YYYY-MM-DD HH:MM:SS.ffffff"); a text time as `parse_when` reads it.
pub fn time(v: &Value) -> Option<Dt> {
    let s = v.as_str()?;
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .ok()
        .or_else(|| parse_when(Some(s)))
}

/// One Python run's bundle.
pub struct Bundle {
    pub raw: serde_json::Map<String, Value>,
}

impl Bundle {
    pub fn read(path: &Path) -> Result<Self> {
        let body = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let raw: Value = serde_json::from_str(&body).context("the shadow bundle is not JSON")?;
        let Value::Object(raw) = raw else {
            bail!("the shadow bundle is not a JSON object")
        };
        let version = raw.get("version").and_then(Value::as_i64).unwrap_or(0);
        if version != VERSION {
            bail!("shadow bundle version {version}, this build reads {VERSION}");
        }
        Ok(Self { raw })
    }

    pub fn has(&self, key: &str) -> bool {
        self.raw.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.raw.get(key)
    }

    pub fn need(&self, key: &str) -> Result<&Value> {
        self.raw
            .get(key)
            .with_context(|| format!("the shadow bundle has no {key}"))
    }

    pub fn table(&self, key: &str) -> Table {
        self.raw.get(key).map(Table::from_value).unwrap_or_default()
    }

    pub fn time(&self, key: &str) -> Result<Dt> {
        self.need(key)
            .and_then(|v| time(v).with_context(|| format!("{key} is not a time")))
    }

    pub fn opt_time(&self, key: &str) -> Option<Dt> {
        self.raw.get(key).and_then(time)
    }

    /// A setting as Python's `num(name, default)`: an int, the default when blank or not a number.
    pub fn num(&self, name: &str, default: i64) -> i64 {
        let v = self.setting(name);
        if v.is_empty() {
            return default;
        }
        v.parse().unwrap_or(default)
    }

    /// A setting as Python's `env(name)` read it in that run ("" when unset).
    pub fn setting(&self, name: &str) -> String {
        self.raw
            .get("env")
            .and_then(|e| e.get(name))
            .and_then(text)
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    pub fn strings(&self, key: &str) -> Vec<String> {
        self.raw
            .get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(text).collect())
            .unwrap_or_default()
    }
}

/// Master rows from a recorded master (DATA_COLS, and the statuses when there).
pub fn rows(t: &Table) -> Vec<Row> {
    let (inv, oid, cust, awb, cour) = (
        t.text("Invoice No"),
        t.text("Order ID"),
        t.text("Cust Order No"),
        t.text("AWB"),
        t.text("Courier"),
    );
    let (ot, dl, pt, rts) = (
        t.time("Order Time"),
        t.time("Dispatch Deadline"),
        t.time("Processed Time"),
        t.time("RTS Time"),
    );
    let exact = t.flag("RTS Exact");
    let (pa, pk) = (t.time("Pickup Attempt Time"), t.time("Pickup Time"));
    let (item, cs) = (t.text("OMS Item Status"), t.text("Courier Status"));
    let (lt, lb, tk, lu) = (
        t.time("ERP Label Time"),
        t.text("ERP Label By"),
        t.text("Pickup Ticket"),
        t.time("Last Updated"),
    );
    let (ps, ks, tr, lp) = (
        t.text("Process Status"),
        t.text("Pickup Status"),
        t.text("TAT Result"),
        t.text("Label Printed"),
    );
    (0..t.len())
        .map(|i| Row {
            invoice_no: inv[i].clone(),
            order_id: oid[i].clone(),
            cust_order_no: cust[i].clone(),
            awb: awb[i].clone(),
            courier: cour[i].clone(),
            order_time: ot[i],
            dispatch_deadline: dl[i],
            processed_time: pt[i],
            rts_time: rts[i],
            rts_exact: exact[i],
            pickup_attempt_time: pa[i],
            pickup_time: pk[i],
            oms_item_status: item[i].clone(),
            courier_status: cs[i].clone(),
            erp_label_time: lt[i],
            erp_label_by: lb[i].clone(),
            pickup_ticket: tk[i].clone(),
            last_updated: lu[i],
            process_status: ps[i].clone(),
            pickup_status: ks[i].clone(),
            tat_result: tr[i].clone(),
            label_printed: lp[i].clone(),
        })
        .collect()
}

pub fn oms_lines(t: &Table) -> Vec<OmsLine> {
    let c = |n| t.text(n);
    let (a, b, d, e, f, g, h, i, j) = (
        c("Input Identifier"),
        c("Internal Order ID"),
        c("Channel Order ID"),
        c("Item Status"),
        c("Order Date"),
        c("Invoice Date"),
        c("Dispatch Log"),
        c("AWB / Shipment Tracker"),
        c("Shipping Company"),
    );
    (0..t.len())
        .map(|k| OmsLine {
            input_identifier: a[k].clone(),
            internal_order_id: b[k].clone(),
            channel_order_id: d[k].clone(),
            item_status: e[k].clone(),
            order_date: f[k].clone(),
            invoice_date: g[k].clone(),
            dispatch_log: h[k].clone(),
            awb_tracker: i[k].clone(),
            shipping_company: j[k].clone(),
        })
        .collect()
}

pub fn oms_hist(t: &Table) -> Vec<OmsHist> {
    let (a, b, c) = (t.text("Internal Order ID"), t.text("Status"), t.text("Timestamp"));
    (0..t.len())
        .map(|i| OmsHist {
            internal_order_id: a[i].clone(),
            status: b[i].clone(),
            timestamp: c[i].clone(),
        })
        .collect()
}

pub fn summaries(t: &Table) -> Vec<Summary> {
    let (a, s) = (t.text("AWB"), t.text("STATUS"));
    (0..t.len())
        .map(|i| Summary {
            awb: a[i].clone(),
            status: s[i].clone(),
        })
        .collect()
}

pub fn events(t: &Table) -> Vec<Event> {
    let (a, q, ts, s) = (t.text("AWB"), t.int("SEQ"), t.text("TIMESTAMP"), t.text("STATUS"));
    (0..t.len())
        .map(|i| Event {
            awb: a[i].clone(),
            seq: q[i],
            timestamp: ts[i].clone(),
            status: s[i].clone(),
            ts: None,
        })
        .collect()
}

pub fn ajio_lines(t: &Table) -> Vec<AjioLine> {
    let c = |n| t.text(n);
    let (a, b, d, e, f) = (
        c("Cust Order No"),
        c("FWD Seller Order NO"),
        c("FWD AWB"),
        c("Seller Invoice No"),
        c("Pickup Timestamp"),
    );
    (0..t.len())
        .map(|i| AjioLine {
            cust_order_no: a[i].clone(),
            seller_order_no: b[i].clone(),
            awb: d[i].clone(),
            seller_invoice_no: e[i].clone(),
            pickup_timestamp: f[i].clone(),
        })
        .collect()
}

/// AWB -> (print time, printed by), as Python's erp_labels recorded them.
pub fn labels(v: Option<&Value>) -> HashMap<String, (Option<String>, Option<String>)> {
    let mut out = HashMap::new();
    if let Some(Value::Object(m)) = v {
        for (k, pair) in m {
            let a = pair.as_array();
            let get = |i: usize| a.and_then(|a| a.get(i)).and_then(text);
            out.insert(k.clone(), (get(0), get(1)));
        }
    }
    out
}

/// Order ID -> its pickup ticket ids (in Python's order).
pub fn ticket_ids(v: Option<&Value>) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    if let Some(Value::Object(m)) = v {
        for (k, ids) in m {
            let ids = ids
                .as_array()
                .map(|a| a.iter().filter_map(text).collect())
                .unwrap_or_default();
            out.push((k.clone(), ids));
        }
    }
    out
}

pub fn string_map(v: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(Value::Object(m)) = v {
        for (k, x) in m {
            out.insert(k.clone(), text(x).unwrap_or_default());
        }
    }
    out
}

pub fn flag_map(v: Option<&Value>) -> HashMap<String, bool> {
    let mut out = HashMap::new();
    if let Some(Value::Object(m)) = v {
        for (k, x) in m {
            out.insert(k.clone(), x.as_bool().unwrap_or(false));
        }
    }
    out
}
