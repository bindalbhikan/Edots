//! What every shadow run shares (rust/docs/shadows.md): the bundle a Python run recorded
//! (`edots.workings.core.rust_shadow`, output/shadow/<bot>/bundle.json), the report of checks, and the comparisons.
//!
//! A shadow run reads the inputs the Python rules read, runs the Rust rules on them and compares the answers. It sends
//! nothing (no Telegram, no Drive, no portal, OMSGuru or ERP write) and never fails the Python run. A check's `summary`
//! holds counts only (it goes to the public log); `detail` may name orders or SKUs and goes only to diff.json, inside
//! the run's encrypted output.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;
use serde_json::{Map, Value, json};

/// Differences listed in full in a check's detail (the count is always whole).
pub const LIST_CAP: usize = 200;

/// The bundle a Python run saved: its keys as JSON.
#[derive(Debug, Clone)]
pub struct Bundle {
    pub data: Map<String, Value>,
}

impl Bundle {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        match serde_json::from_str::<Value>(text).context("shadow bundle is not JSON")? {
            Value::Object(data) => Ok(Self { data }),
            _ => bail!("shadow bundle is not a JSON object"),
        }
    }

    pub fn bot(&self) -> &str {
        self.data.get("bot").and_then(Value::as_str).unwrap_or("")
    }

    pub fn has(&self, key: &str) -> bool {
        self.data.get(key).is_some_and(|v| !v.is_null())
    }

    pub fn get(&self, key: &str) -> Result<&Value> {
        self.data
            .get(key)
            .with_context(|| format!("shadow bundle has no {key}"))
    }

    pub fn value(&self, key: &str) -> &Value {
        self.data.get(key).unwrap_or(&Value::Null)
    }

    pub fn text(&self, key: &str) -> Result<String> {
        Ok(as_text(self.get(key)?))
    }

    pub fn int(&self, key: &str) -> Result<i64> {
        num_i64(self.get(key)?).with_context(|| format!("{key} is not a number"))
    }

    pub fn float(&self, key: &str) -> Result<f64> {
        self.get(key)?
            .as_f64()
            .with_context(|| format!("{key} is not a number"))
    }

    pub fn date(&self, key: &str) -> Result<NaiveDate> {
        parse_date(&self.text(key)?).with_context(|| format!("{key} is not a date"))
    }

    pub fn time(&self, key: &str) -> Result<NaiveDateTime> {
        parse_time(&self.text(key)?).with_context(|| format!("{key} is not a time"))
    }
}

/// A JSON value as Python's `str()` of it would read for text and numbers; "" for null.
pub fn as_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        other => other.to_string(),
    }
}

pub fn num_i64(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
}

/// "YYYY-MM-DD" (or the date of a recorded time).
pub fn parse_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()
}

/// A time as the recorder writes it ("YYYY-MM-DD HH:MM:SS.ffffff"); a bare date is midnight.
pub fn parse_time(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S"))
        .ok()
        .or_else(|| parse_date(text).and_then(|d| d.and_hms_opt(0, 0, 0)))
}

/// How the recorder writes a time.
pub fn time_text(t: &NaiveDateTime) -> String {
    t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

/// One comparison.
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

    /// Two JSON answers, compared as values (numbers within 1e-9, object keys in any order, lists in order). The
    /// summary counts the places that differ; the detail lists them (path, Python, Rust).
    pub fn same_value(&mut self, name: &str, python: &Value, rust: &Value) -> bool {
        let mut diffs = Vec::new();
        diff_values("", python, rust, &mut diffs);
        let n = diffs.len();
        let summary = if n == 0 {
            format!("{} {}", size_of(python), noun(python))
        } else {
            format!("{n} places differ (python {}, rust {})", size_of(python), size_of(rust))
        };
        diffs.truncate(LIST_CAP);
        let detail = if n == 0 {
            Value::Null
        } else {
            json!({ "differences": n, "first": diffs })
        };
        self.add(name, n == 0, summary, detail);
        n == 0
    }

    /// Two texts (a Telegram message), line by line: the first line that differs.
    pub fn same_text(&mut self, name: &str, python: &str, rust: &str) -> bool {
        let (p, q): (Vec<&str>, Vec<&str>) = (python.lines().collect(), rust.lines().collect());
        let first = (0..p.len().max(q.len())).find(|&i| p.get(i) != q.get(i));
        self.add(
            name,
            first.is_none(),
            match first {
                None => format!("{} lines", p.len()),
                Some(i) => format!(
                    "python {} lines, rust {} lines, first difference at line {}",
                    p.len(),
                    q.len(),
                    i + 1
                ),
            },
            match first {
                None => Value::Null,
                Some(i) => json!({"line": i + 1, "python": p.get(i), "rust": q.get(i)}),
            },
        );
        first.is_none()
    }

    /// Two sets of keys (orders, SKUs): which are only on one side.
    pub fn same_set(&mut self, name: &str, python: &BTreeSet<String>, rust: &BTreeSet<String>) -> bool {
        let only_py: Vec<&String> = python.difference(rust).collect();
        let only_rs: Vec<&String> = rust.difference(python).collect();
        let same = only_py.is_empty() && only_rs.is_empty();
        self.add(
            name,
            same,
            format!(
                "python {}, rust {}, only python {}, only rust {}",
                python.len(),
                rust.len(),
                only_py.len(),
                only_rs.len()
            ),
            if same {
                Value::Null
            } else {
                json!({"only_python": only_py.iter().take(LIST_CAP).collect::<Vec<_>>(),
                       "only_rust": only_rs.iter().take(LIST_CAP).collect::<Vec<_>>()})
            },
        );
        same
    }

    /// A step the Rust rules could not run on this bundle: a difference, named.
    pub fn failed(&mut self, name: &str, err: &anyhow::Error) {
        self.add(
            name,
            false,
            "not run (see diff.json)".into(),
            json!({ "error": format!("{err:#}") }),
        );
    }
}

fn noun(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "items",
        Value::Object(_) => "keys",
        _ => "value",
    }
}

fn size_of(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        Value::Null => 0,
        _ => 1,
    }
}

fn numbers_same(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn diff_values(path: &str, p: &Value, q: &Value, out: &mut Vec<Value>) {
    match (p, q) {
        (Value::Number(a), Value::Number(b)) => {
            if !numbers_same(a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN)) {
                out.push(json!({"path": path, "python": p, "rust": q}));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for i in 0..a.len().max(b.len()) {
                match (a.get(i), b.get(i)) {
                    (Some(x), Some(y)) => diff_values(&format!("{path}[{i}]"), x, y, out),
                    (x, y) => out.push(json!({"path": format!("{path}[{i}]"), "python": x, "rust": y})),
                }
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys {
                match (a.get(k), b.get(k)) {
                    (Some(x), Some(y)) => diff_values(&format!("{path}.{k}"), x, y, out),
                    (x, y) => out.push(json!({"path": format!("{path}.{k}"), "python": x, "rust": y})),
                }
            }
        }
        _ => {
            if p != q {
                out.push(json!({"path": path, "python": p, "rust": q}));
            }
        }
    }
}

/// Python's `repr` of a float (shortest round trip; a whole number keeps ".0"; exponent past 1e16 or under 1e-4).
pub fn py_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    let a = x.abs();
    if a != 0.0 && !(1e-4..1e16).contains(&a) {
        let s = format!("{x:e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let e: i32 = e.parse().unwrap_or(0);
        return format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    if x.fract() == 0.0 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

/// Python's `str()` of a value read from a sheet (calamine): None, True / False, a float as its repr, text as is.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => i.to_string(),
            _ => py_float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Python's `repr()` of such a value (text in quotes).
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let quote = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(quote);
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == quote => {
                        out.push('\\');
                        out.push(c);
                    }
                    c => out.push(c),
                }
            }
            out.push(quote);
            out
        }
        other => py_str(other),
    }
}

/// Python's `float()` of such a value: a number, a bool, or text that reads as one (spaces around allowed).
pub fn py_float_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => {
            let t = s.trim().replace('_', "");
            let l = t.to_ascii_lowercase();
            match l.trim_start_matches(['+', '-']) {
                "inf" | "infinity" => Some(if l.starts_with('-') {
                    f64::NEG_INFINITY
                } else {
                    f64::INFINITY
                }),
                "nan" => Some(f64::NAN),
                _ if t.is_empty() => None,
                _ => t.parse().ok(),
            }
        }
        _ => None,
    }
}

/// Python's `round(x, digits)` (round half to even on the exact value, as `format`).
pub fn py_round(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}

/// Python's `f"{n:,}"` for a whole number.
pub fn commas(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Python's `f"{x:g}"` for the settings the workings show (a whole number without ".0", else up to 6 digits).
pub fn py_g(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e16 {
        return format!("{}", x as i64);
    }
    let s = format!("{x:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// A JSON number for a whole or a fractional value, as Python would write the same value (an int stays an int).
pub fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// Write `<dir>/diff.json` and print the public lines; true when every check matched.
pub fn finish(report: &Report, dir: &Path) -> Result<bool> {
    let path = dir.join("diff.json");
    std::fs::write(&path, serde_json::to_string_pretty(report)?)
        .with_context(|| format!("writing {}", path.display()))?;
    for line in report.public_lines() {
        println!("shadow {} {line}", report.bot);
    }
    let n = report.differences();
    println!(
        "shadow {}: {} checks, {n} differ (details in the run's encrypted output, shadow/{}/diff.json)",
        report.bot,
        report.checks.len(),
        report.bot
    );
    Ok(n == 0)
}

/// The bots with a shadow in this crate (`edots-ops shadow <bot>` tries ops-sales first, then these).
pub const BOTS: [&str; 24] = [
    "ajio-ads",
    "ajio-master",
    "ajio-spf",
    "deadstock",
    "erp-oms-return",
    "evening",
    "inv-push",
    "inv-retry",
    "labels",
    "listings",
    "login-check",
    "master-sheet",
    "mis",
    "portal-reports",
    "ready-stock-orders",
    "reports",
    "returns",
    "sla",
    "sms-catchup",
    "stock",
    "stock-update",
    "ticket-followup",
    "vms",
    "weekly",
];

/// The bots `edots-ops shadow <bot>` knows, with the function that compares one of their bundles.
pub fn compare(bot: &str, b: &Bundle) -> Result<Report> {
    match bot {
        "ajio-ads" => crate::ajio_ads::shadow(b),
        "ajio-master" => crate::ajio_engine::shadow(b),
        "ajio-spf" => crate::ajio_spf::shadow(b),
        "deadstock" => crate::deadstock::shadow(b),
        "erp-oms-return" => crate::erp_oms_return::shadow(b),
        "evening" => crate::evening::shadow(b),
        "inv-push" => crate::inv_push::shadow(b),
        "inv-retry" => crate::inv_retry::shadow(b),
        "listings" => crate::listings::shadow(b),
        "labels" => crate::labels::shadow(b),
        "login-check" => crate::login_check::shadow(b),
        "ready-stock-orders" => crate::ready_stock::shadow(b),
        "reports" => crate::reports_batch::shadow(b),
        "returns" => crate::returns::shadow(b),
        "sla" => crate::sla::shadow(b),
        "sms-catchup" => crate::sms_catchup::shadow(b),
        "stock" => crate::stock_out::shadow(b),
        "stock-update" => crate::stock_update::shadow(b),
        "ticket-followup" => crate::ticket_followup::shadow(b),
        "vms" => crate::vms::shadow(b),
        "weekly" => crate::weekly::shadow(b),
        "master-sheet" => crate::master_sheet::shadow(b),
        "mis" => crate::mis::shadow(b),
        "portal-reports" => crate::portal_reports::shadow(b),
        other => bail!("no Rust shadow for {other} yet"),
    }
}

/// `edots-ops shadow <bot> <dir>`: the bundle in `dir`, compared; Ok(true) when every check matched.
pub fn run(bot: &str, dir: &Path) -> Result<bool> {
    let b = Bundle::read(&dir.join("bundle.json"))?;
    if !b.bot().is_empty() && b.bot() != bot {
        bail!("the bundle in {} is of {}, not {bot}", dir.display(), b.bot());
    }
    let report = compare(bot, &b)?;
    finish(&report, dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_python() {
        assert_eq!(commas(1234567), "1,234,567");
        assert_eq!(commas(-1000), "-1,000");
        assert_eq!(commas(999), "999");
        assert_eq!(py_g(3.0), "3");
        assert_eq!(py_g(2.5), "2.5");
        assert!((py_round(2.675, 2) - 2.67).abs() < 1e-12);
        assert!((py_round(0.125, 2) - 0.12).abs() < 1e-12);
        assert_eq!(py_float(5.0), "5.0");
        assert_eq!(py_float(0.1), "0.1");
        assert_eq!(py_float(1e16), "1e+16");
        assert_eq!(py_str(&json!(null)), "None");
        assert_eq!(py_repr(&json!("a'b")), "\"a'b\"");
        assert_eq!(py_repr(&json!("x")), "'x'");
        assert_eq!(py_float_of(&json!(" 5 ")), Some(5.0));
    }

    #[test]
    fn values_compare_numbers_loosely_and_keys_in_any_order() {
        let mut r = Report::new("t");
        assert!(r.same_value(
            "a",
            &json!({"x": 1, "y": [1.0, "a"]}),
            &json!({"y": [1, "a"], "x": 1.0})
        ));
        assert!(!r.same_value("b", &json!([1, 2]), &json!([1, 3])));
        assert_eq!(r.differences(), 1);
    }
}
