//! Small pieces of Python's behaviour the ported rules lean on, so a number or a line comes out the same.

use chrono::NaiveDate;
use serde_json::Value;

/// Python's `round(x)`: to the nearest whole number, a half to the even one.
pub fn round_half_even(x: f64) -> i64 {
    let r = x.round();
    let r = if (x - x.trunc()).abs() == 0.5 && r % 2.0 != 0.0 {
        r - x.signum()
    } else {
        r
    };
    #[allow(clippy::cast_possible_truncation)]
    {
        r as i64
    }
}

/// Python's `a // b` for whole numbers (floor, also for a negative result).
pub fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b) - i64::from(b < 0 && a.rem_euclid(b) != 0)
}

/// The first `n` characters (Python `s[:n]`).
pub fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A recorded date ("YYYY-MM-DD", or a time whose day it is).
pub fn date(v: &Value) -> Option<NaiveDate> {
    let s = v.as_str()?;
    NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

/// A recorded whole number (a float with no fraction too).
pub fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| {
        v.as_f64().filter(|f| f.fract() == 0.0).map(|f| {
            #[allow(clippy::cast_possible_truncation)]
            {
                f as i64
            }
        })
    })
}

/// A cell cast to a number the way Polars' `cast(Float64, strict=False)` does: a number as it is, a text that is a
/// number ("12.5", "1e3", "nan") as that number, anything else none.
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse::<f64>().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Polars' `round(decimals)`: the number times 10^decimals, a half to the even whole number, divided back
/// (2.675 -> 2.68 because 2.675 * 100 is 267.5; 9.995 -> 9.99 because 9.995 * 100 is 999.4999...).
pub fn polars_round(x: f64, decimals: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let m = 10f64.powi(decimals);
    (x * m).round_ties_even() / m
}

/// A whole number with thousands commas (Python `f"{n:,}"`).
pub fn commas(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Python `f"{x:,.0f}"`: to a whole number (a half to the even one), with thousands commas.
pub fn commas_f0(x: f64) -> String {
    let text = format!("{x:.0}");
    let neg = text.starts_with('-');
    let n: i64 = text.trim_start_matches('-').parse().unwrap_or(0);
    let body = commas(n);
    if neg { format!("-{body}") } else { body }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_and_division_as_python() {
        assert_eq!(round_half_even(2.5), 2);
        assert_eq!(round_half_even(3.5), 4);
        assert_eq!(round_half_even(-2.5), -2);
        assert_eq!(round_half_even(-0.4), 0);
        assert_eq!(round_half_even(66.666), 67);
        assert_eq!(floor_div(7, 2), 3);
        assert_eq!(floor_div(-7, 2), -4);
        assert_eq!(head("Myntra FMCC extra", 11), "Myntra FMCC");
        assert_eq!(commas(1234567), "1,234,567");
        assert_eq!(commas(-999), "-999");
        assert_eq!(commas_f0(1524.88), "1,525");
        assert_eq!(commas_f0(2.5), "2");
    }

    #[test]
    fn rounding_as_polars() {
        for (x, want) in [
            (0.125, 0.12),
            (0.135, 0.14),
            (2.675, 2.68),
            (-0.125, -0.12),
            (1.005, 1.0),
            (0.015, 0.02),
            (0.025, 0.02),
            (0.045, 0.04),
            (1.115, 1.12),
            (12345.675, 12345.68),
            (-2.675, -2.68),
            (0.285, 0.28),
            (1e-7, 0.0),
            (123456789.125, 123456789.12),
            (0.1 + 0.2, 0.3),
            (5.0, 5.0),
            (2.6750000001, 2.68),
            (9.995, 9.99),
            (0.995, 1.0),
            (8.995, 8.99),
            (99.995, 100.0),
            (0.135, 0.14),
            (-264.88, -264.88),
        ] {
            assert_eq!(polars_round(x, 2), want, "{x}");
        }
    }
}
