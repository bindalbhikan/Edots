//! Myntra SPF master, whole in Rust (Python `src/ultron/workings/myntra_spf/`): the master build of the hand-run
//! tool (`engine`, a port of engine.py), the claim, dispute and reply rules and the TICKETS rows (`tickets`), the
//! SJIT / FBM master (`sjit`) and the payment export (`payments`). The run itself (Drive, the portal, the ERP,
//! OMSGuru, Telegram) is `ultron run myntra-spf` (crates/ultron-cli/src/run_myntra_spf.rs).

pub mod book;
pub mod engine;
pub mod payments;
pub mod sjit;
pub mod tickets;

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use serde_json::{Value, json};

use crate::shadow_kit::py_float;

/// A cell value as the Python engine holds it (None is `Option::None`).
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Dt(NaiveDateTime),
}

impl V {
    pub fn s(t: impl Into<String>) -> Self {
        V::Str(t.into())
    }

    /// Python `str(v)`.
    pub fn text(&self) -> String {
        match self {
            V::Str(s) => s.clone(),
            V::Int(n) => n.to_string(),
            V::Float(f) => py_float(*f),
            V::Bool(b) => (if *b { "True" } else { "False" }).into(),
            V::Dt(t) => dt_text(t),
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            V::Int(n) => Some(*n as f64),
            V::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn dt(&self) -> Option<NaiveDateTime> {
        match self {
            V::Dt(t) => Some(*t),
            _ => None,
        }
    }

    /// As JSON (a time as "YYYY-MM-DD HH:MM:SS.ffffff", as myntra_shadow encodes it).
    pub fn json(&self) -> Value {
        match self {
            V::Str(s) => json!(s),
            V::Int(n) => json!(n),
            V::Float(f) => json!(f),
            V::Bool(b) => json!(b),
            V::Dt(t) => json!(t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()),
        }
    }

    /// The shadow's `[kind, value]` (pipeline._typed).
    pub fn typed(&self) -> Value {
        match self {
            V::Str(s) => json!(["str", s]),
            V::Int(n) => json!(["int", n]),
            V::Float(f) => json!(["float", f]),
            V::Bool(b) => json!(["bool", b]),
            V::Dt(t) => json!(["datetime", t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()]),
        }
    }
}

/// Python `str(datetime)`.
pub fn dt_text(t: &NaiveDateTime) -> String {
    if t.and_utc().timestamp_subsec_micros() == 0 {
        t.format("%Y-%m-%d %H:%M:%S").to_string()
    } else {
        t.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
    }
}

/// `str(v)` of an optional value ("None" for None).
pub fn text(v: Option<&V>) -> String {
    v.map_or_else(|| "None".into(), V::text)
}

/// `str(v or '')`.
pub fn or_text(v: Option<&V>) -> String {
    match v {
        None => String::new(),
        Some(V::Str(s)) => s.clone(),
        Some(V::Int(0)) | Some(V::Bool(false)) => String::new(),
        Some(V::Float(f)) if *f == 0.0 => String::new(),
        Some(v) => v.text(),
    }
}

/// engine `norm`: `str(v).strip()`, a whole "123.0" as "123", upper case; None as "".
pub fn norm(v: Option<&V>) -> String {
    let Some(v) = v else { return String::new() };
    norm_text(&v.text())
}

pub fn norm_text(t: &str) -> String {
    let mut s = t.trim();
    if let Some(head) = s.strip_suffix(".0")
        && !head.is_empty()
        && head.bytes().all(|b| b.is_ascii_digit())
    {
        s = head;
    }
    s.to_uppercase()
}

/// engine `_blank`: None or blank text.
pub fn blank(v: Option<&V>) -> bool {
    match v {
        None => true,
        Some(V::Str(s)) => s.trim().is_empty(),
        _ => false,
    }
}

/// Python truthiness.
pub fn truthy(v: Option<&V>) -> bool {
    match v {
        None => false,
        Some(V::Str(s)) => !s.is_empty(),
        Some(V::Int(n)) => *n != 0,
        Some(V::Float(f)) => *f != 0.0,
        Some(V::Bool(b)) => *b,
        Some(V::Dt(_)) => true,
    }
}

pub fn excel_base() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(1899, 12, 30)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or_default()
}

/// A sheet's date serial as a time (to the millisecond, as openpyxl and calamine round it).
pub fn serial_dt(serial: f64) -> Option<NaiveDateTime> {
    let millis = (serial * 86_400_000.0).round() as i64;
    excel_base().checked_add_signed(TimeDelta::milliseconds(millis))
}

/// A time as xlsxwriter writes it (`_datetime_to_excel_datetime`).
pub fn dt_serial(t: &NaiveDateTime) -> f64 {
    let d = *t - excel_base();
    let days = d.num_days();
    let rest = d - TimeDelta::days(days);
    days as f64 + rest.num_microseconds().unwrap_or(0) as f64 / 86_400_000_000.0
}

pub fn midnight(d: NaiveDate) -> NaiveDateTime {
    d.and_hms_opt(0, 0, 0).unwrap_or_default()
}

/// Python's `datetime.min`.
pub fn dt_min() -> NaiveDateTime {
    midnight(NaiveDate::from_ymd_opt(1, 1, 1).unwrap_or_default())
}

/// The first `n` characters (Python `s[:n]`).
pub fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_like_python() {
        assert_eq!(norm(Some(&V::s(" 12.0 "))), "12");
        assert_eq!(norm(Some(&V::Float(12.0))), "12");
        assert_eq!(norm(Some(&V::Float(12.5))), "12.5");
        assert_eq!(norm(Some(&V::s("ab.0"))), "AB.0");
        assert_eq!(norm(None), "");
        assert_eq!(or_text(Some(&V::Int(0))), "");
    }

    #[test]
    fn serials_round_trip() {
        let t = NaiveDate::from_ymd_opt(2026, 12, 10)
            .and_then(|d| d.and_hms_opt(14, 5, 0))
            .expect("a time");
        assert_eq!(serial_dt(dt_serial(&t)), Some(t));
    }
}
