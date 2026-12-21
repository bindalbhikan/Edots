//! Myntra payments of one account (Python `myntra_spf/payments.py`, the QUIRY "Payment and UTR export" in Chrome):
//! every payout of the window, each with its line rows from the signed detail link (Azure blob), a link whose blob
//! path was encoded once too often probed as issued and repaired, else the payment breakup API; one CSV the
//! engine reads as a PAYMENT report.

#![allow(clippy::type_complexity)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::Result;
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Value, json};

use super::cut;
use super::tickets::s;

const PAY_COLS: [&str; 8] = [
    "paymentDate",
    "paymentMethod",
    "utrNumber",
    "paymentAmount",
    "yearMonth",
    "adviceId",
    "detailSource",
    "detailStatus",
];
const BROKEN: &str = "no detail file (Myntra link defect)";

/// What the payments step needs of the portal.
pub trait PayPortal {
    fn payment_history(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>>;
    fn payment_advices(&self) -> Result<Vec<(String, Vec<Value>)>>;
    fn payment_breakup(&self, advice_id: &Value) -> Result<Vec<Value>>;
}

/// payments `shape`: legacy, encoded or none.
pub fn shape(link: &str) -> &'static str {
    static ENC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)%2Futr_no%3D|%2Fmonthly%2F|%2Fprod%2F").expect("re"));
    if link.is_empty() {
        return "none";
    }
    if ENC.is_match(link.split('?').next().unwrap_or_default()) {
        "encoded"
    } else {
        "legacy"
    }
}

/// payments `repair`: an encoded link rebuilt in the shape Azure stores the blob under.
pub fn repair(link: &str) -> Option<String> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*/utr_no=)(.*)(/part-[^/]*)$").expect("re"));
    let (path, qs) = link.split_once('?').unwrap_or((link, ""));
    let (scheme, rest) = path.split_once("://")?;
    let (netloc, upath) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let decoded = unquote(upath);
    let m = PART.captures(&decoded)?;
    let utr = unquote(&m[2]).replace('%', "%25").replace('/', "%252F");
    Some(format!(
        "{scheme}://{netloc}{}{utr}{}{}",
        &m[1],
        &m[3],
        if qs.is_empty() { String::new() } else { format!("?{qs}") }
    ))
}

/// Python `urllib.parse.unquote`.
fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

type Lines = Vec<Vec<(String, String)>>;

/// payments `blob`: (rows, "") or (None, error code); a passing error tried 3 times, a 4xx once.
pub fn blob(get: &dyn Fn(&str) -> Result<(u16, Vec<u8>)>, url: &str) -> (Option<Lines>, String) {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<Code>(.*?)</Code>").expect("re"));
    let mut code = String::new();
    for _ in 0..3 {
        let (status, body) = match get(url) {
            Ok(r) => r,
            Err(e) => {
                code = cut(&format!("{e:#}"), 80);
                continue;
            }
        };
        if (200..300).contains(&status) {
            let text = String::from_utf8_lossy(body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&body)).into_owned();
            let rows = crate::master_files::csv_rows(&text, ',');
            let Some(head) = rows.first() else {
                return (Some(Vec::new()), String::new());
            };
            let out = rows[1..]
                .iter()
                .filter(|r| r.iter().any(|v| !v.is_empty()))
                .map(|r| {
                    head.iter()
                        .enumerate()
                        .map(|(i, h)| (h.clone(), r.get(i).cloned().unwrap_or_default()))
                        .collect()
                })
                .collect();
            return (Some(out), String::new());
        }
        let text = String::from_utf8_lossy(&body);
        code = CODE
            .captures(&text)
            .map_or_else(|| format!("HTTP {status}"), |c| c[1].to_string());
        if [400, 401, 403, 404, 410].contains(&status) {
            break;
        }
    }
    (None, code)
}

/// What one account's payments came to.
#[derive(Debug, Clone, Default)]
pub struct Got {
    pub payouts: usize,
    pub rows: usize,
    pub without_lines: usize,
    pub missing_amount: i64,
    pub mode: String,
}

fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// A JSON value as Python's csv writes it (`str(v)`, None as empty).
fn py_cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(n) if n.is_f64() => crate::shadow_kit::py_float(n.as_f64().unwrap_or(0.0)),
        other => s(other),
    }
}

/// payments `account_payments`: the account's payouts start..end with their line rows into dest (CSV).
pub fn account_payments(
    portal: &dyn PayPortal,
    get: &dyn Fn(&str) -> Result<(u16, Vec<u8>)>,
    start: NaiveDate,
    end: NaiveDate,
    dest: &Path,
) -> Result<Got> {
    let pays = portal.payment_history(start, end)?;
    let link = |p: &Value| s(&p["utrDetailsLink"]);
    let mut mode = "none";
    for p in pays.iter().filter(|p| shape(&link(p)) == "encoded").take(3) {
        if blob(get, &link(p)).0.is_some() {
            mode = "direct";
            break;
        }
        if let Some(fixed) = repair(&link(p))
            && blob(get, &fixed).0.is_some()
        {
            mode = "repair";
            break;
        }
        mode = "skip";
    }
    let mut details: Vec<(Option<Lines>, String, String)> = pays
        .iter()
        .map(|p| {
            let l = link(p);
            match shape(&l) {
                "none" => (None, "no detail link on this payment".to_string(), String::new()),
                "encoded" if mode == "skip" => (None, BROKEN.to_string(), String::new()),
                sh => {
                    let url = if sh == "encoded" && mode == "repair" {
                        repair(&l).unwrap_or(l)
                    } else {
                        l
                    };
                    match blob(get, &url) {
                        (None, err) => (
                            None,
                            if err == "BlobNotFound" { BROKEN.into() } else { err },
                            String::new(),
                        ),
                        (Some(rows), _) => {
                            let status = if rows.is_empty() { "empty" } else { "ok" };
                            (Some(rows), status.into(), "blob".into())
                        }
                    }
                }
            }
        })
        .collect();
    if details.iter().any(|d| d.0.is_none()) {
        let advices = portal.payment_advices()?;
        for (i, d) in details.iter_mut().enumerate() {
            if d.0.is_some() {
                continue;
            }
            let utr = s(&pays[i]["utrNumber"]);
            let ids = advices
                .iter()
                .find(|(u, _)| *u == utr)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let mut rows: Lines = Vec::new();
            for a in &ids {
                for r in portal.payment_breakup(a)? {
                    if let Some(o) = r.as_object() {
                        rows.push(o.iter().map(|(k, v)| (k.clone(), py_cell(v))).collect());
                    }
                }
            }
            if !rows.is_empty() {
                *d = (Some(rows), "ok".into(), "api".into());
            }
        }
    }
    let mut cols: Vec<String> = PAY_COLS.iter().map(|c| c.to_string()).collect();
    let mut rows: Vec<BTreeMap<String, String>> = Vec::new();
    for (p, (lines, status, src)) in pays.iter().zip(&details) {
        let advice = if s(&p["adviceId"]).is_empty() || p["adviceId"] == json!(0) {
            String::new()
        } else {
            py_cell(&p["adviceId"])
        };
        let base = [
            ("paymentDate", py_cell(&p["paymentDate"])),
            ("paymentMethod", py_cell(&p["paymentMethod"])),
            ("utrNumber", py_cell(&p["utrNumber"])),
            ("paymentAmount", py_cell(&p["amount"])),
            ("yearMonth", py_cell(&p["yearMonth"])),
            ("adviceId", advice),
            ("detailSource", src.clone()),
            ("detailStatus", status.clone()),
        ];
        let empty = vec![Vec::new()];
        for line in lines.as_ref().filter(|l| !l.is_empty()).unwrap_or(&empty) {
            for (c, _) in line {
                if !cols.contains(c) {
                    cols.push(c.clone());
                }
            }
            let mut row: BTreeMap<String, String> = base.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            for (k, v) in line {
                row.insert(k.clone(), v.clone());
            }
            rows.push(row);
        }
    }
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut out = String::from("\u{feff}");
    out += &cols.iter().map(|c| csv_field(c)).collect::<Vec<_>>().join(",");
    out += "\r\n";
    for r in &rows {
        out += &cols
            .iter()
            .map(|c| csv_field(r.get(c).map_or("", String::as_str)))
            .collect::<Vec<_>>()
            .join(",");
        out += "\r\n";
    }
    std::fs::write(dest, out)?;
    let missing: Vec<&Value> = pays
        .iter()
        .zip(&details)
        .filter(|(_, d)| d.0.as_ref().is_none_or(Vec::is_empty))
        .map(|(p, _)| p)
        .collect();
    let amount: f64 = missing
        .iter()
        .map(|p| super::engine::py_float_parse(&s(&p["amount"])).unwrap_or(0.0))
        .sum();
    Ok(Got {
        payouts: pays.len(),
        rows: rows.len(),
        without_lines: missing.len(),
        missing_amount: crate::evening::py_round0(amount),
        mode: mode.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        assert_eq!(shape(""), "none");
        assert_eq!(shape("https://x.blob/a/utr_no=U1/part-0.csv?sig=1"), "legacy");
        let enc = "https://x.blob.core.windows.net/c/prod%2Fmonthly%2Futr_no%3DAB%2F12%2Fpart-0.csv?sig=1";
        assert_eq!(shape(enc), "encoded");
        assert_eq!(
            repair(enc).as_deref(),
            Some("https://x.blob.core.windows.net/c/prod/monthly/utr_no=AB%252F12/part-0.csv?sig=1")
        );
    }
}
