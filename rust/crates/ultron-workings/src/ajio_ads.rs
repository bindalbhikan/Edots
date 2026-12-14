//! AJIO ads / TOT gap (workings/ajio_ads: engine.py's rules, pipeline.py's summary) as a shadow: the monthly G4
//! against the TOT marketing charge from the SRM statement, the report's table as the saved sheet reads back, the
//! Telegram table and the dashboard's month lines. Sends nothing and writes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text, parse_date, py_float, py_round};

/// A decimal number as Python's `Decimal(str(v))`: mantissa and number of places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dec {
    m: i128,
    s: u32,
}

impl Dec {
    /// `Decimal(text)` for the plain and exponent forms a number's text takes.
    pub fn parse(text: &str) -> Result<Dec> {
        let t = text.trim();
        let (body, exp) = match t.split_once(['e', 'E']) {
            Some((b, e)) => (b, e.parse::<i32>().context("exponent")?),
            None => (t, 0),
        };
        let (neg, body) = match body.strip_prefix('-') {
            Some(b) => (true, b),
            None => (false, body.strip_prefix('+').unwrap_or(body)),
        };
        let (int, frac) = body.split_once('.').unwrap_or((body, ""));
        if int.is_empty() && frac.is_empty() || !(int.chars().chain(frac.chars()).all(|c| c.is_ascii_digit())) {
            bail!("not a decimal: {text:?}");
        }
        let mut m: i128 = format!("{int}{frac}").parse().context("digits")?;
        let mut s = i32::try_from(frac.len()).context("places")? - exp;
        while s < 0 {
            m *= 10;
            s += 1;
        }
        if neg {
            m = -m;
        }
        Ok(Dec { m, s: s.unsigned_abs() })
    }

    /// `D(v)`: `Decimal(str(v or 0))` on a recorded value.
    pub fn of(v: &Value) -> Result<Dec> {
        match v {
            Value::Null => Ok(Dec::default()),
            Value::Bool(b) => Ok(Dec {
                m: i128::from(*b),
                s: 0,
            }),
            Value::Number(n) => match n.as_i64() {
                Some(i) => Ok(Dec { m: i128::from(i), s: 0 }),
                None => {
                    let x = n.as_f64().context("number")?;
                    if x == 0.0 {
                        Ok(Dec::default())
                    } else {
                        Dec::parse(&py_float(x))
                    }
                }
            },
            Value::String(t) if t.is_empty() => Ok(Dec::default()),
            Value::String(t) => Dec::parse(t),
            other => bail!("not a number: {other}"),
        }
    }

    fn scaled(self, s: u32) -> i128 {
        self.m * 10i128.pow(s - self.s)
    }

    pub fn plus(self, o: Dec) -> Dec {
        let s = self.s.max(o.s);
        Dec {
            m: self.scaled(s) + o.scaled(s),
            s,
        }
    }

    pub fn negated(self) -> Dec {
        Dec { m: -self.m, s: self.s }
    }

    pub fn is_zero(self) -> bool {
        self.m == 0
    }

    /// `float(d)`: the nearest double.
    pub fn to_f64(self) -> f64 {
        let digits = self.m.unsigned_abs().to_string();
        let s = self.s as usize;
        let text = if s == 0 {
            digits
        } else {
            let padded = format!("{digits:0>width$}", width = s + 1);
            let (a, b) = padded.split_at(padded.len() - s);
            format!("{a}.{b}")
        };
        let x: f64 = text.parse().unwrap_or(0.0);
        if self.m < 0 { -x } else { x }
    }

    /// `round2(self / Decimal("1.18"))`, half away from zero.
    pub fn without_gst(self) -> Dec {
        let num = self.m.abs() * 10_000;
        let den = 118 * 10i128.pow(self.s);
        let q = (2 * num + den) / (2 * den);
        Dec {
            m: if self.m < 0 { -q } else { q },
            s: 2,
        }
    }
}

/// One statement line as the engine reads it.
#[derive(Debug, Clone)]
pub struct Entry {
    pub dt: String,
    pub day: Option<String>,
    pub amount: Dec,
    pub text: String,
    pub vendor: String,
}

fn entry(v: &Value) -> Result<Entry> {
    let s = |k: &str| match &v[k] {
        Value::Null => String::new(),
        x => as_text(x),
    };
    Ok(Entry {
        dt: s("DT"),
        day: match &v["DOCDATE"] {
            Value::Null => None,
            Value::String(t) if t.is_empty() => None,
            x => Some(as_text(x)),
        },
        amount: Dec::of(&v["AMOUNT"]).context("AMOUNT")?,
        text: s("TEXT"),
        vendor: s("VENDORCODE"),
    })
}

static SERVICE_MONTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([IVX]+)\s*'?\s*(\d{2})(?:\D|$)").expect("service month pattern"));
const ROMAN: [&str; 12] = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII"];

/// `service_month`: "TOT Mkt Contrn_ VII 26-NJ" -> "2026-07".
pub fn service_month(text: &str) -> Result<String> {
    let c = SERVICE_MONTH
        .captures(text)
        .with_context(|| format!("Cannot read service month from narration: {text:?}"))?;
    let n = ROMAN
        .iter()
        .position(|r| *r == &c[1])
        .with_context(|| format!("Cannot read service month from narration: {text:?}"))?;
    Ok(format!("20{}-{:02}", &c[2], n + 1))
}

fn doc_date(t: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(t, "%d.%m.%Y").with_context(|| format!("DOCDATE {t:?}"))
}

const NOTES: [&str; 5] = [
    "G4 month = statement document date. Marketing month = service month in the TOT Mkt narration (charge is posted in the following month).",
    "*18% GST assumed: no tax invoice supplied. Without GST = actual charge / 1.18; GST = actual minus without GST.",
    "G4 = actual forward statement amount, shown positive; IC returns are not deducted. Do not read G4 as sales before commission.",
    "Charge / G4 % is only a ratio of actual amounts; it does not directly verify the agreed 3% marketing rate.",
    "Marketing / Ads here is the TOT marketing contribution; separate commission, cancellation and campaign spend are not included.",
];

fn row(cells: Vec<Value>) -> Value {
    let mut cells = cells;
    cells.resize(7, Value::Null);
    Value::Array(cells)
}

/// `build_report` as the saved sheet reads back (`report_table`): title, header, a row per G4 month, the total, the
/// notes; every row 7 cells, a month as its first day's time.
pub fn table(ledger: &[Entry]) -> Result<Vec<Value>> {
    let vendors: BTreeSet<&str> = ledger
        .iter()
        .filter(|r| !r.vendor.is_empty())
        .map(|r| r.vendor.as_str())
        .collect();
    let end = ledger
        .iter()
        .filter_map(|r| r.day.as_deref())
        .map(doc_date)
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .max()
        .context("no DOCDATE in the statement")?;
    let (mut g4, mut ads): (BTreeMap<String, Dec>, BTreeMap<String, Dec>) = Default::default();
    for r in ledger {
        if r.dt == "G4" {
            let day = doc_date(r.day.as_deref().context("G4 line without DOCDATE")?)?;
            let m = g4.entry(day.format("%Y-%m").to_string()).or_default();
            *m = m.plus(r.amount.negated());
        }
        if r.text.contains("TOT Mkt") {
            let m = ads.entry(service_month(&r.text)?).or_default();
            *m = m.plus(r.amount);
        }
    }
    let ratio = |a: Dec, b: Dec| {
        if b.is_zero() {
            Value::Null
        } else {
            json!(a.to_f64() / b.to_f64())
        }
    };
    let mut out = vec![
        row(vec![json!("AJIO - Monthly actual G4 vs TOT marketing / ads charge")]),
        row(vec![
            json!("Month"),
            json!("Actual G4 amount (statement)"),
            json!("Marketing / Ads without GST*"),
            json!("GST @18%*"),
            json!("Actual Marketing / Ads total"),
            json!("Charge / G4 %"),
            json!("Status"),
        ]),
    ];
    for (m, g) in &g4 {
        let month = json!(format!("{m}-01 00:00:00.000000"));
        match ads.get(m) {
            None => out.push(row(vec![
                month,
                json!(g.to_f64()),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                json!("No charge entry found"),
            ])),
            Some(a) => {
                let base = a.without_gst();
                out.push(row(vec![
                    month,
                    json!(g.to_f64()),
                    json!(base.to_f64()),
                    json!(a.plus(base.negated()).to_f64()),
                    json!(a.to_f64()),
                    ratio(*a, *g),
                    json!("Posted charge found"),
                ]));
            }
        }
    }
    let tot_base = ads.values().fold(Dec::default(), |t, a| t.plus(a.without_gst()));
    let tot_ads = ads.values().fold(Dec::default(), |t, a| t.plus(*a));
    let tot_g4 = g4.values().fold(Dec::default(), |t, a| t.plus(*a));
    out.push(row(vec![
        json!("TOTAL"),
        json!(tot_g4.to_f64()),
        json!(tot_base.to_f64()),
        json!(tot_ads.plus(tot_base.negated()).to_f64()),
        json!(tot_ads.to_f64()),
        ratio(tot_ads, tot_g4),
        json!("Includes all shown G4 months"),
    ]));
    for n in NOTES {
        out.push(row(vec![json!(n)]));
    }
    out.push(row(vec![json!(format!(
        "Vendor {} only. Statement through {}; the last month may be partial. A blank charge does not mean zero liability.",
        vendors.into_iter().collect::<Vec<_>>().join(", "),
        end.format("%d-%b-%Y")
    ))]));
    Ok(out)
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// `f"{x:,.0f}"`.
fn comma0(x: f64) -> String {
    let s = format!("{x:.0}");
    let (sign, digits) = s.strip_prefix('-').map_or(("", s.as_str()), |d| ("-", d));
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

/// `summary_text`: Month | G4 (lakh) | marketing charge | %, 28 wide.
pub fn summary(table: &[Value], start: NaiveDate, end: NaiveDate, n: i64) -> String {
    let mut lines = vec![format!("{:<7}{:>8}{:>8}{:>5}", "Month", "G4", "Mkt", "%")];
    for r in table.iter().skip(1) {
        let cells = r.as_array().map(Vec::as_slice).unwrap_or_default();
        let cell = |i: usize| cells.get(i).unwrap_or(&Value::Null);
        let (month, g4) = (cell(0), number(cell(1)));
        let Some(g4) = g4.filter(|_| !month.is_null()) else {
            continue;
        };
        let mkt = number(cell(4)).map_or("-".to_string(), comma0);
        let p = match number(cell(5)) {
            Some(x) if x < 1.0 => format!("{:.1}", x * 100.0),
            Some(x) => format!("{x:.1}"),
            None => "-".into(),
        };
        let label = match month
            .as_str()
            .and_then(|t| (t.len() > 10).then(|| parse_date(t)).flatten())
        {
            Some(d) => d.format("%b-%y").to_string(),
            None => as_text(month).chars().take(6).collect(),
        };
        lines.push(format!("{label:<7}{:>7.2}L{mkt:>8}{p:>5}", g4 / 1e5));
    }
    [
        "📣 <b>AJIO ads / TOT gap</b>".to_string(),
        format!(
            "<i>SRM statement {} - {}, {n} lines</i>",
            start.format("%d %b %Y"),
            end.format("%d %b %Y")
        ),
        String::new(),
        format!("<pre>{}</pre>", esc(&lines.join("\n"))),
        String::new(),
        "📁 Drive: AGENT WORK / AJIO / Ajio Ads Gap Working / output".into(),
    ]
    .join("\n")
}

/// `month_rows`: the dashboard's month lines.
pub fn months(table: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for r in table {
        let cells = r.as_array().map(Vec::as_slice).unwrap_or_default();
        let Some(day) = cells
            .first()
            .and_then(Value::as_str)
            .filter(|t| t.len() > 10)
            .and_then(parse_date)
        else {
            continue;
        };
        let Some(g4) = cells.get(1).and_then(number) else {
            continue;
        };
        let cell = |i: usize| cells.get(i).and_then(number);
        let pct = cell(5).map(|p| if p < 1.0 { py_round(p * 100.0, 2) } else { p });
        let status = match cells.get(6) {
            Some(Value::Null) | None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(v) => as_text(v),
        };
        out.push(
            json!({"month": day.format("%Y-%m").to_string(), "g4": py_round(g4, 2), "charge": cell(2),
                        "total": cell(4), "pct": pct, "status": status}),
        );
    }
    out
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("ajio-ads");
    let ledger: Vec<Entry> = b
        .get("ledger")?
        .as_array()
        .context("ledger")?
        .iter()
        .map(entry)
        .collect::<Result<_>>()?;
    let mine = table(&ledger)?;
    r.same_value("report sheet", b.get("table")?, &Value::Array(mine.clone()));
    let period = b.get("period")?;
    let start = parse_date(period["start"].as_str().context("start")?).context("start date")?;
    let end = parse_date(period["end"].as_str().context("end")?).context("end date")?;
    let n = period["lines"].as_i64().context("lines")?;
    r.same_text("telegram text", &b.text("text")?, &summary(&mine, start, end, n));
    r.same_value("dashboard months", b.get("months")?, &Value::Array(months(&mine)));
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_as_python() {
        let d = Dec::parse("-125000.55").expect("dec");
        assert_eq!(d.negated().to_f64(), 125000.55);
        assert_eq!(Dec::parse("1e-05").expect("dec").to_f64(), 0.00001);
        assert_eq!(Dec::parse("6000.01").expect("dec").without_gst().to_f64(), 5084.75);
        assert_eq!(Dec::parse("118").expect("dec").without_gst().to_f64(), 100.0);
        assert_eq!(Dec::parse("-0.59").expect("dec").without_gst().to_f64(), -0.5);
        assert_eq!(Dec::of(&Value::Null).expect("dec"), Dec::default());
    }

    #[test]
    fn narration_months() {
        assert_eq!(service_month("TOT Mkt Contrn_ VII 26-NJ").expect("m"), "2026-07");
        assert_eq!(service_month("TOT Mkt Contrn_II26-NJ").expect("m"), "2026-02");
        assert_eq!(service_month("TOT Mkt Contrn_ III '26").expect("m"), "2026-03");
        assert_eq!(service_month("TOT Mkt XII 265 and IV 25").expect("m"), "2025-04");
        assert!(service_month("TOT Mkt Contrn").is_err());
    }

    #[test]
    fn thousands() {
        assert_eq!(comma0(1221000.5), "1,221,000");
        assert_eq!(comma0(-1234.6), "-1,235");
        assert_eq!(comma0(999.4), "999");
    }
}
