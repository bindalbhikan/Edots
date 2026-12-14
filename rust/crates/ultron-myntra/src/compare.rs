//! Rust's answers against Python's, cell by cell. A report holds one check per output (a table, a sheet's rows, a
//! Telegram text, a summary); each lists where the two differ. The public log gets counts only (`public_lines`): the
//! details hold order data and stay in the run's encrypted output (shadow/diff.json).

use serde::Serialize;
use serde_json::Value;

/// At most this many differences are kept per check.
pub const KEEP: usize = 200;

#[derive(Debug, Serialize)]
pub struct Check {
    pub name: String,
    /// cells (or lines) compared
    pub compared: usize,
    /// cells (or lines) that differ
    pub differ: usize,
    pub details: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub bot: String,
    pub checks: Vec<Check>,
    /// what the Rust port could not do (a missing input); counted as a difference
    pub errors: Vec<String>,
}

impl Report {
    pub fn new(bot: &str) -> Self {
        Self {
            bot: bot.to_string(),
            ..Self::default()
        }
    }

    /// Two JSON values (tables, rows, maps), cell by cell; numbers equal within a rounding hair.
    pub fn value(&mut self, name: &str, rust: &Value, python: &Value) {
        let mut c = Check {
            name: name.into(),
            compared: 0,
            differ: 0,
            details: vec![],
        };
        walk("", rust, python, &mut c);
        self.checks.push(c);
    }

    /// Two texts (a Telegram message), line by line.
    pub fn text(&mut self, name: &str, rust: &str, python: &str) {
        let (r, p): (Vec<&str>, Vec<&str>) = (rust.lines().collect(), python.lines().collect());
        let mut c = Check {
            name: name.into(),
            compared: r.len().max(p.len()),
            differ: 0,
            details: vec![],
        };
        for i in 0..c.compared {
            let (a, b) = (r.get(i).copied(), p.get(i).copied());
            if a != b {
                c.differ += 1;
                if c.details.len() < KEEP {
                    c.details.push(format!("line {}: rust {:?} python {:?}", i + 1, a, b));
                }
            }
        }
        self.checks.push(c);
    }

    /// The Rust port failed on something: named, and counted as a difference.
    pub fn error(&mut self, what: impl Into<String>) {
        self.errors.push(what.into());
    }

    pub fn differences(&self) -> usize {
        self.checks.iter().map(|c| c.differ).sum::<usize>() + self.errors.len()
    }

    /// Counts only: nothing of the data.
    pub fn public_lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .checks
            .iter()
            .map(|c| {
                if c.differ == 0 {
                    format!("{}: same ({} compared)", c.name, c.compared)
                } else {
                    format!("{}: {} of {} differ", c.name, c.differ, c.compared)
                }
            })
            .collect();
        if !self.errors.is_empty() {
            out.push(format!("{} part(s) the Rust port could not run", self.errors.len()));
        }
        out
    }
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn show(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 120 {
        format!("{}…", s.chars().take(120).collect::<String>())
    } else {
        s
    }
}

fn note(c: &mut Check, path: &str, rust: &Value, python: &Value) {
    c.differ += 1;
    if c.details.len() < KEEP {
        c.details.push(format!(
            "{}: rust {} python {}",
            if path.is_empty() { "." } else { path },
            show(rust),
            show(python)
        ));
    }
}

fn walk(path: &str, rust: &Value, python: &Value, c: &mut Check) {
    match (rust, python) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = b.keys().collect();
            keys.extend(a.keys().filter(|k| !b.contains_key(*k)));
            for k in keys {
                let p = format!("{path}.{k}");
                walk(
                    &p,
                    a.get(k).unwrap_or(&Value::Null),
                    b.get(k).unwrap_or(&Value::Null),
                    c,
                );
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                note(
                    c,
                    &format!("{path} length"),
                    &Value::from(a.len()),
                    &Value::from(b.len()),
                );
            }
            for i in 0..a.len().max(b.len()) {
                let p = format!("{path}[{i}]");
                walk(
                    &p,
                    a.get(i).unwrap_or(&Value::Null),
                    b.get(i).unwrap_or(&Value::Null),
                    c,
                );
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            c.compared += 1;
            if !close(a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN)) {
                note(c, path, rust, python);
            }
        }
        _ => {
            c.compared += 1;
            if rust != python {
                note(c, path, rust, python);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_each_cell() {
        let mut r = Report::new("x");
        r.value(
            "t",
            &json!({"a": [1, 2.0, "x"], "b": 3}),
            &json!({"a": [1, 2, "y"], "b": 3, "c": null}),
        );
        assert_eq!(r.checks[0].differ, 1);
        assert_eq!(r.checks[0].compared, 5);
        r.text("m", "a\nb", "a\nc\nd");
        assert_eq!(r.differences(), 3);
        assert!(r.public_lines()[1].contains("2 of 3"));
    }
}
