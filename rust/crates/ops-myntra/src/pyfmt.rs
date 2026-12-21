//! Numbers written the way the Python workings write them: `round`, `f"{x:.2f}"`, `str(float)`, `f"{n:,}"` and the
//! Indian rupee grouping (12,35,291.89). Rust's `{:.N}` rounds the exact binary value half to even, as Python does.

/// Python 3.12's `sum()` of floats: Neumaier's compensated sum (it can differ from a plain loop in the last bit).
pub fn sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let (mut total, mut c) = (0.0_f64, 0.0_f64);
    for x in values {
        let t = total + x;
        if total.abs() >= x.abs() {
            c += (total - t) + x;
        } else {
            c += (x - t) + total;
        }
        total = t;
    }
    if c != 0.0 && c.is_finite() { total + c } else { total }
}

/// Python's `round(x, n)` for a float.
pub fn round(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.n$}").parse().unwrap_or(x)
}

/// Python's `round(x)` (no digits): the nearest whole number, halves to even.
pub fn round_int(x: f64) -> i64 {
    format!("{x:.0}").parse::<f64>().unwrap_or(x) as i64
}

/// Python's `f"{x:.{n}f}"`.
pub fn fixed(x: f64, n: usize) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    format!("{x:.n$}")
}

/// Python's `str(x)` / `repr(x)` for a float: the shortest text that reads back, "1.0", "1e-05", "1e+16".
pub fn float_str(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    let sci = format!("{x:e}"); // "-1.2345e3": the shortest digits
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let point = exp + 1; // digits before the decimal point
        let body = if point <= 0 {
            format!("0.{}{}", "0".repeat((-point) as usize), digits)
        } else if point as usize >= digits.len() {
            format!("{}{}.0", digits, "0".repeat(point as usize - digits.len()))
        } else {
            format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
        };
        format!("{sign}{body}")
    } else {
        let m = if digits.len() > 1 {
            format!("{}.{}", &digits[..1], &digits[1..])
        } else {
            digits
        };
        let e = if exp < 0 {
            format!("-{:02}", -exp)
        } else {
            format!("+{exp:02}")
        };
        format!("{sign}{m}e{e}")
    }
}

/// Python's `f"{n:,}"` for a whole number.
/// Python's `f"{x:g}"` (6 significant digits, no trailing zeros, scientific below 1e-4 and from 1e6).
pub fn g(x: f64) -> String {
    if !x.is_finite() {
        return fixed(x, 0);
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let sci = format!("{x:.5e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let strip = |s: &str| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if (-4..6).contains(&exp) {
        strip(&format!("{x:.p$}", p = (5 - exp) as usize))
    } else {
        format!("{}e{}{:02}", strip(mant), if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

pub fn thousands(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Python's `f"{x:,.{n}f}"`.
pub fn thousands_fixed(x: f64, n: usize) -> String {
    let body = fixed(x.abs(), n);
    let (whole, frac) = body
        .split_once('.')
        .map_or((body.as_str(), None), |(w, f)| (w, Some(f)));
    let grouped = thousands(whole.parse::<i64>().unwrap_or(0));
    // Python keeps the sign of a negative number that rounds to zero: f"{-0.4:,.0f}" is "-0"
    let sign = if x.is_sign_negative() && !x.is_nan() { "-" } else { "" };
    match frac {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

/// Indian grouping of a whole-number text: "1235291" -> "12,35,291".
pub fn indian_group(whole: &str) -> String {
    if whole.len() <= 3 {
        return whole.to_string();
    }
    let (mut head, tail) = whole.split_at(whole.len() - 3);
    let mut out = tail.to_string();
    while head.len() > 2 {
        let (h, two) = head.split_at(head.len() - 2);
        out = format!("{two},{out}");
        head = h;
    }
    if head.is_empty() { out } else { format!("{head},{out}") }
}

/// ₹ with Indian grouping and paise, as the Myntra workings' `_rs`: "₹12,35,291.89", "-₹5.00".
pub fn rupees(v: f64) -> String {
    let body = fixed(v.abs(), 2);
    let (whole, paise) = body.split_once('.').unwrap_or((&body, "00"));
    format!("{}₹{}.{}", if v < 0.0 { "-" } else { "" }, indian_group(whole), paise)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_g_and_signs() {
        for (x, want) in [
            (12.0, "12"),
            (3.5, "3.5"),
            (0.1, "0.1"),
            (1234567.0, "1.23457e+06"),
            (0.00001, "1e-05"),
            (99999.95, "99999.9"),
            (999999.5, "1e+06"),
            (-2.5, "-2.5"),
            (123456.0, "123456"),
        ] {
            assert_eq!(g(x), want, "{x}");
        }
        assert_eq!(thousands_fixed(-0.4, 0), "-0");
        assert_eq!(thousands_fixed(-1234.5, 0), "-1,234");
    }

    #[test]
    fn compensated_sum() {
        assert_eq!(sum(vec![0.1; 10]), 1.0);
        assert_eq!(sum([1e16, 1.0, -1e16]), 1.0);
    }

    #[test]
    fn python_float_text() {
        for (x, want) in [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (1e16, "1e+16"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (123456.789, "123456.789"),
            (-2.5, "-2.5"),
            (1.2345e20, "1.2345e+20"),
            (100.0, "100.0"),
        ] {
            assert_eq!(float_str(x), want, "{x}");
        }
    }

    #[test]
    fn rupee_grouping() {
        assert_eq!(rupees(1235291.894), "₹12,35,291.89");
        assert_eq!(rupees(-5.0), "-₹5.00");
        assert_eq!(rupees(999.0), "₹999.00");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands_fixed(-1234.5, 2), "-1,234.50");
        assert_eq!(round(2.675, 2), 2.67);
        assert_eq!(round_int(2.5), 2);
    }
}
