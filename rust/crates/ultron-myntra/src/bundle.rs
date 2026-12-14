//! The shadow bundle a Python Myntra run writes (`src/ultron/workings/core/myntra_shadow.py`): the inputs its rules
//! read and what Python made of them. A table is `{"columns", "dtypes", "rows"}`, a time "YYYY-MM-DD HH:MM:SS.ffffff",
//! a date "YYYY-MM-DD", bytes `{"bytes": hex}`, a float that is not a number the text "nan" / "inf".

use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Map, Value};

pub const VERSION: i64 = 1;

/// One Python run's bundle.
#[derive(Debug, Clone)]
pub struct Bundle {
    pub raw: Map<String, Value>,
}

impl Bundle {
    pub fn read(path: &Path) -> Result<Self> {
        let body = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&body)
    }

    pub fn parse(body: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(body).context("the bundle is not JSON")?;
        let Value::Object(raw) = v else {
            bail!("the bundle is not a JSON object")
        };
        let version = raw.get("version").and_then(Value::as_i64).unwrap_or(0);
        if version != VERSION {
            bail!("bundle version {version}, this build reads {VERSION}");
        }
        Ok(Self { raw })
    }

    pub fn bot(&self) -> &str {
        self.raw.get("bot").and_then(Value::as_str).unwrap_or_default()
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.raw.get(key)
    }

    /// A key that must be there.
    pub fn need(&self, key: &str) -> Result<&Value> {
        self.raw.get(key).with_context(|| format!("the bundle has no {key}"))
    }

    pub fn str(&self, key: &str) -> Result<String> {
        Ok(self
            .need(key)?
            .as_str()
            .with_context(|| format!("{key} is not text"))?
            .to_string())
    }

    pub fn date(&self, key: &str) -> Result<NaiveDate> {
        date(self.need(key)?).with_context(|| format!("{key} is not a date"))
    }

    pub fn time(&self, key: &str) -> Result<NaiveDateTime> {
        time(self.need(key)?).with_context(|| format!("{key} is not a time"))
    }

    pub fn table(&self, key: &str) -> Result<Table> {
        Ok(Table::from_value(self.need(key)?))
    }
}

/// A recorded Polars table.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub dtypes: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    pub fn from_value(v: &Value) -> Self {
        let strings = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|c| c.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
                .unwrap_or_default()
        };
        let rows = v
            .get("rows")
            .and_then(Value::as_array)
            .map(|r| {
                r.iter()
                    .map(|row| row.as_array().cloned().unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            columns: strings("columns"),
            dtypes: strings("dtypes"),
            rows,
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::json!({"columns": self.columns, "dtypes": self.dtypes, "rows": self.rows})
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn at(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }

    /// One cell by column name (a missing column or cell: null).
    pub fn cell<'a>(&'a self, row: &'a [Value], name: &str) -> &'a Value {
        self.at(name).and_then(|i| row.get(i)).unwrap_or(&Value::Null)
    }

    /// The rows as name -> cell maps.
    pub fn records(&self) -> Vec<Map<String, Value>> {
        self.rows
            .iter()
            .map(|r| self.columns.iter().cloned().zip(r.iter().cloned()).collect())
            .collect()
    }
}

/// A recorded date ("YYYY-MM-DD", or the date part of a recorded time).
pub fn date(v: &Value) -> Option<NaiveDate> {
    let s = v.as_str()?;
    NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

/// A recorded time ("YYYY-MM-DD HH:MM:SS.ffffff"), or a date at midnight.
pub fn time(v: &Value) -> Option<NaiveDateTime> {
    let s = v.as_str()?;
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S"))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// A time as a bundle writes it.
pub fn time_text(t: &NaiveDateTime) -> String {
    t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

/// A cell as a number (an int, a float, a numeric text, "nan" / "inf"); null and anything else: None.
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// A cell as Python's `str(value)` writes it (None for null).
pub fn text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.into()),
        Value::Number(n) => Some(match n.as_i64() {
            Some(i) => i.to_string(),
            None => crate::pyfmt::float_str(n.as_f64().unwrap_or(f64::NAN)),
        }),
        other => Some(other.to_string()),
    }
}

/// `{"bytes": hex}` back to bytes.
pub fn bytes(v: &Value) -> Option<Vec<u8>> {
    let hex = v.get("bytes")?.as_str()?;
    (0..hex.len())
        .step_by(2)
        .map(|i| hex.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
        .collect()
}

/// Python's `str(x or "")`.
pub fn or_empty(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        other => text(other).unwrap_or_default(),
    }
}
