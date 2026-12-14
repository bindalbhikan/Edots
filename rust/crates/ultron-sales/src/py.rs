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
    }
}
