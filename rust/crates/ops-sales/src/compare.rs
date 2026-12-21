//! One shadow run's comparisons with Python: each check has a public summary (counts only, safe for the public run
//! log) and a detail (names, values) that goes only to the encrypted output (`<dir>/diff.json`).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Value, json};

/// Differences listed in full (the count is always whole).
pub const LIST_CAP: usize = 200;

#[derive(Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub same: bool,
    pub summary: String,
    pub detail: Value,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub bot: String,
    pub checks: Vec<Check>,
}

impl Report {
    pub fn new(bot: &str) -> Self {
        Self {
            bot: bot.into(),
            checks: Vec::new(),
        }
    }

    pub fn add(&mut self, name: &str, same: bool, summary: String, detail: Value) {
        self.checks.push(Check {
            name: name.into(),
            same,
            summary,
            detail,
        });
    }

    pub fn differences(&self) -> usize {
        self.checks.iter().filter(|c| !c.same).count()
    }

    /// One line per check, counts only: safe for a public log.
    pub fn public_lines(&self) -> Vec<String> {
        self.checks
            .iter()
            .map(|c| format!("{} {}: {}", if c.same { "same" } else { "DIFF" }, c.name, c.summary))
            .collect()
    }

    /// Two texts line by line (a Telegram message, a note).
    pub fn text(&mut self, name: &str, python: &str, rust: &str) {
        let (p, q): (Vec<&str>, Vec<&str>) = (python.lines().collect(), rust.lines().collect());
        let first = (0..p.len().max(q.len())).find(|&i| p.get(i) != q.get(i));
        let summary = match first {
            None => format!("{} lines", p.len()),
            Some(i) => format!(
                "python {} lines, rust {} lines, first difference at line {}",
                p.len(),
                q.len(),
                i + 1
            ),
        };
        let detail = match first {
            None => Value::Null,
            Some(i) => json!({"line": i + 1, "python": p.get(i), "rust": q.get(i)}),
        };
        self.add(name, first.is_none(), summary, detail);
    }

    /// Two lists of names (order counts when `ordered`).
    pub fn list(&mut self, name: &str, python: &[String], rust: &[String], ordered: bool) {
        let (p, q): (HashSet<&String>, HashSet<&String>) = (python.iter().collect(), rust.iter().collect());
        let only_py: Vec<&&String> = p.difference(&q).take(LIST_CAP).collect();
        let only_rs: Vec<&&String> = q.difference(&p).take(LIST_CAP).collect();
        let (n_py, n_rs) = (p.difference(&q).count(), q.difference(&p).count());
        let order = python == rust;
        let same = n_py == 0 && n_rs == 0 && python.len() == rust.len() && (order || !ordered);
        self.add(
            name,
            same,
            format!(
                "python {}, rust {}, only python {n_py}, only rust {n_rs}{}",
                python.len(),
                rust.len(),
                if order { "" } else { ", order differs" }
            ),
            json!({"only_python": only_py, "only_rust": only_rs}),
        );
    }

    /// Two JSON values (counts, a small result) as a whole.
    pub fn value(&mut self, name: &str, python: &Value, rust: &Value) {
        let same = loose_eq(python, rust);
        self.add(
            name,
            same,
            if same { "same".into() } else { "differ".into() },
            if same {
                Value::Null
            } else {
                json!({"python": python, "rust": rust})
            },
        );
    }

    /// Two grids of keyed cells (key -> column -> value): every cell, keys only in one side named.
    pub fn grid(&mut self, name: &str, python: &Grid, rust: &Grid) {
        let mut cells = Vec::new();
        let mut n_cells = 0usize;
        let mut by_col: BTreeMap<String, usize> = BTreeMap::new();
        let only_py: Vec<&String> = python.keys().filter(|k| !rust.contains_key(*k)).collect();
        let only_rs: Vec<&String> = rust.keys().filter(|k| !python.contains_key(*k)).collect();
        for (k, prow) in python {
            let Some(rrow) = rust.get(k) else { continue };
            let cols: std::collections::BTreeSet<&String> = prow.keys().chain(rrow.keys()).collect();
            for c in cols {
                let (a, b) = (prow.get(c).unwrap_or(&Value::Null), rrow.get(c).unwrap_or(&Value::Null));
                if !loose_eq(a, b) {
                    n_cells += 1;
                    *by_col.entry(c.clone()).or_default() += 1;
                    if cells.len() < LIST_CAP {
                        cells.push(json!({"key": k, "column": c, "python": a, "rust": b}));
                    }
                }
            }
        }
        let cols: Vec<String> = by_col.iter().map(|(c, n)| format!("{c} {n}")).collect();
        let same = n_cells == 0 && only_py.is_empty() && only_rs.is_empty();
        self.add(
            name,
            same,
            format!(
                "python {} rows, rust {} rows, {n_cells} cells differ{}{}",
                python.len(),
                rust.len(),
                if cols.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", cols.join(", "))
                },
                if only_py.is_empty() && only_rs.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", rows only in python {}, only in rust {}",
                        only_py.len(),
                        only_rs.len()
                    )
                }
            ),
            json!({"cells": cells, "rows_only_python": only_py.iter().take(LIST_CAP).collect::<Vec<_>>(),
                   "rows_only_rust": only_rs.iter().take(LIST_CAP).collect::<Vec<_>>()}),
        );
    }
}

/// Rows by key, each a map of column -> value.
pub type Grid = BTreeMap<String, BTreeMap<String, Value>>;

/// Numbers equal within a cent's thousandth (a float sum can differ in its last bits), 3 and 3.0 equal; the rest
/// exactly.
pub fn loose_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0),
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| loose_eq(a, b)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| loose_eq(v, w)))
        }
        _ => a == b,
    }
}

/// A recorded table (`{"columns", "rows"}`) as a grid keyed by the given columns joined with " | " (a repeated key
/// gets " #2", " #3" ...).
pub fn table_grid(v: &Value, key_cols: &[&str]) -> Grid {
    let cols: Vec<String> = v
        .get("columns")
        .and_then(Value::as_array)
        .map(|c| c.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
        .unwrap_or_default();
    let rows = v.get("rows").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Grid::new();
    for (i, row) in rows.iter().enumerate() {
        let row = row.as_array().cloned().unwrap_or_default();
        let key = if key_cols.is_empty() {
            format!("row {}", i + 1)
        } else {
            key_cols
                .iter()
                .map(|k| {
                    cols.iter()
                        .position(|c| c == k)
                        .and_then(|j| row.get(j))
                        .map(show)
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" | ")
        };
        let n = seen.entry(key.clone()).or_default();
        *n += 1;
        let key = if *n > 1 { format!("{key} #{n}") } else { key };
        out.insert(
            key,
            cols.iter()
                .zip(row.iter().chain(std::iter::repeat(&Value::Null)))
                .map(|(c, v)| (c.clone(), v.clone()))
                .collect(),
        );
    }
    out
}

/// A JSON cell as plain text (no quotes around a string).
pub fn show(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
