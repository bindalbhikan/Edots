//! The AJIO master engine's row rules (`ajio_spf/master_engine.py`): how a cell reads as text, date and number,
//! when a report value is the same as the one the master holds, the SKU and "received" matches, and the four
//! values computed for every return line (return month, age, claim status, claim type, final return status).
//!
//! Only the rules: reading the AJIO report, the OMSGuru and ERP lookups and writing the master workbook stay
//! Python's. Tested against the Python rules on made-up return lines (no run of its own yet).

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

use crate::shadow_kit::py_float;

const RECEIVED_WORDS: [&str; 5] = ["RECD", "REDC", "RED", "RECEIVED", "RETURNRECEIVED"];
pub const RECEIVED: &str = "Return Received";
pub const PAYMENT_DONE: &str = "Payment Done";
pub const MANUAL_CLAIM: &str = "MANUAL CLAIM";
const DELIVERED_STATUSES: [&str; 3] = ["RETURN_DELIVERED", "RETURN_PROCESSED", "CREDIT_NOTE_CREATED"];
const DISPUTE_AFTER_DAYS: i64 = 6;
const NO_PICKUP: [&str; 3] = ["NOT PICKED UP", "PICKUP CANCELLED", "PICKUP FAILED"];
const WEEKDAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

/// Python's `str()` of a JSON value (a whole float keeps its ".0").
fn py_str(v: &Value) -> String {
    crate::shadow_kit::py_str(v)
}

/// Python's `str(value or "")`: a falsy value (None, "", 0, False) is "".
fn str_or_empty(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        other => py_str(other),
    }
}

/// `text`: the comparable text form of a cell (a whole float without its ".0", trimmed, upper case).
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            if x.is_finite() && x.fract() == 0.0 {
                format!("{x:.0}")
            } else {
                py_float(x).to_uppercase()
            }
        }
        other => py_str(other).trim().to_uppercase(),
    }
}

/// `parse_date` on text: the first of master_engine's DATE_PATTERNS that reads it.
pub fn parse_date_text(s: &str) -> Option<NaiveDate> {
    let s = s.trim();
    // "%a %b %d %H:%M:%S IST %Y": Python does not check the weekday against the date.
    if let Some((day, rest)) = s.split_once(' ')
        && WEEKDAYS.contains(&day.to_ascii_uppercase().as_str())
        && let Ok(d) = NaiveDate::parse_from_str(rest, "%b %d %H:%M:%S IST %Y")
        && is_short_month(rest)
    {
        return Some(d);
    }
    if let Some(d) = timed(s, true).or_else(|| timed(s, false)) {
        return Some(d);
    }
    ["%Y-%m-%d", "%d-%m-%Y", "%d/%m/%Y", "%d.%m.%Y"]
        .iter()
        .find_map(|p| NaiveDate::parse_from_str(s, p).ok())
}

/// The month name of "Dec 05 ..." is three letters (Python's %b), a full one for %B.
fn is_short_month(s: &str) -> bool {
    s.split(' ').next().is_some_and(|m| m.len() == 3)
}

/// "%B %d %Y %I:%M:%S %p" (full month name) or "%b ..." (short).
fn timed(s: &str, full: bool) -> Option<NaiveDate> {
    let month = s.split(' ').next()?;
    let names = [
        "JANUARY",
        "FEBRUARY",
        "MARCH",
        "APRIL",
        "MAY",
        "JUNE",
        "JULY",
        "AUGUST",
        "SEPTEMBER",
        "OCTOBER",
        "NOVEMBER",
        "DECEMBER",
    ];
    let upper = month.to_ascii_uppercase();
    let ok = if full {
        names.contains(&upper.as_str())
    } else {
        names.iter().any(|n| n[..3] == upper)
    };
    if !ok {
        return None;
    }
    NaiveDate::parse_from_str(
        s,
        if full {
            "%B %d %Y %I:%M:%S %p"
        } else {
            "%b %d %Y %I:%M:%S %p"
        },
    )
    .ok()
}

/// `parse_date`: only text is read (the recorder writes dates as "YYYY-MM-DD" text).
pub fn parse_date(v: &Value) -> Option<NaiveDate> {
    v.as_str().and_then(parse_date_text)
}

/// `same_sku`: the report sells LEA-COORD-1-M where OMSGuru stores COORD-1-M.
pub fn same_sku(report: &str, oms: &str) -> bool {
    !report.is_empty() && !oms.is_empty() && (report == oms || report.ends_with(&format!("-{oms}")))
}

/// `is_received`: the manual file's RECD / REDC / RED spellings, not its "1-NOT RECD".
pub fn is_received(v: &Value) -> bool {
    RECEIVED_WORDS.contains(&text(v).replace(' ', "").as_str())
}

/// `as_number`: the value as a float, or None (a bool is not a number).
pub fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => crate::shadow_kit::py_float_of(&Value::String(s.clone())),
        _ => None,
    }
}

/// `same_value`: does the report still say what the master holds? Dates as dates, numbers with a hair of
/// relative slack (long EAN codes stored as numbers), text without its spaces.
pub fn same_value(new: &Value, old: &Value, is_date: bool) -> bool {
    if is_date {
        let (a, b) = (parse_date(new), parse_date(old));
        if a.is_some() || b.is_some() {
            return a == b;
        }
    }
    if let (Some(a), Some(b)) = (as_number(new), as_number(old)) {
        return (a - b).abs() <= 1e-15 * a.abs().max(b.abs());
    }
    text(new).replace(' ', "") == text(old).replace(' ', "")
}

fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

/// `delivered_to_us`: AJIO marks the return delivered to us.
pub fn delivered_to_us(get: &dyn Fn(&str) -> Value) -> bool {
    !empty(&get("Return Delivered Date"))
        || str_or_empty(&get("3PL Delivery Status")).trim().to_uppercase() == "RETURN DELIVERED"
        || DELIVERED_STATUSES.contains(&str_or_empty(&get("Return Status")).trim().to_uppercase().as_str())
}

/// `computed_values`: the master's four computed columns for one return line.
pub fn computed_values(get: &dyn Fn(&str) -> Value, today: NaiveDate) -> Value {
    let number = |h: &str| as_number(&get(h)).unwrap_or(0.0);
    let created = parse_date(&get("Return Created Date"));
    let carrier = str_or_empty(&get("3PL Delivery Status"));
    let delivered = delivered_to_us(get);
    let since = if !empty(&get("Return Delivered Date")) {
        parse_date(&get("Return Delivered Date"))
    } else {
        parse_date(&get("Delivery Challan Date"))
    };
    let back = delivered && since.is_some();
    let start = if back { since } else { created };
    let age = start.map(|s| (today - s).num_days().max(0));
    let a = age.unwrap_or(0);
    let mut claim = if NO_PICKUP.contains(&str_or_empty(&get("COURIER PICKUP")).trim().to_uppercase().as_str()) {
        "NON ELIGIBLE"
    } else if back {
        if a < DISPUTE_AFTER_DAYS {
            "UPCOMING CLAIM"
        } else if a <= 365 {
            "ELIGIBLE"
        } else {
            "NON ELIGIBLE"
        }
    } else if created.is_some() {
        if a < 60 {
            "UPCOMING CLAIM"
        } else if a <= 90 {
            "ELIGIBLE"
        } else {
            "NON ELIGIBLE"
        }
    } else {
        ""
    };
    let oms = str_or_empty(&get("OMSGURU STATUS")).to_uppercase();
    let manual = str_or_empty(&get("MANUAL RETURN STATUS")).trim().to_uppercase();
    let final_status = if oms.contains("RECEIVED") || manual == RECEIVED.to_uppercase() {
        RECEIVED
    } else if number("G4 PAYMENT") != 0.0 && number("IC REVERSE") == 0.0 && !delivered {
        PAYMENT_DONE
    } else {
        ""
    };
    let claim_type = if final_status == RECEIVED {
        ""
    } else if delivered {
        "RETURN NOT RECEIVED"
    } else if carrier.to_uppercase().contains("CANCEL") {
        "RETURN CANCELLED"
    } else {
        "RETURN IN TRANSIT"
    };
    if final_status == RECEIVED {
        claim = "";
    } else if claim == "ELIGIBLE" && !empty(&get("Credit Note Acceptance date")) {
        claim = MANUAL_CLAIM;
    }
    json!({
        "RETURN MONTH": start.map_or(String::new(), |s| format!("{:04}-{:02}", s.year(), s.month())),
        "AGE (DAYS)": age.map_or(json!(""), |a| json!(a)),
        "CLAIM STATUS": claim,
        "CLAIM TYPE": claim_type,
        "FINAL RETURN STATUS": final_status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = |s: &str| parse_date_text(s).map(|d| d.to_string());
        assert_eq!(d("Mon Dec 01 10:00:00 IST 2026").as_deref(), Some("2026-12-01"));
        assert_eq!(d("5/12/2026").as_deref(), Some("2026-12-05"));
        assert_eq!(d("12/31/2026"), None);
    }
}
