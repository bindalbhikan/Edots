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

    /// `float(self / o)`: the quotient as Python's Decimal gives it (28 significant digits, half to even), then the
    /// nearest double. Zero when `o` is zero.
    pub fn div_to_f64(self, o: Dec) -> f64 {
        if o.is_zero() {
            return 0.0;
        }
        let s = self.s.max(o.s);
        let (n, d) = (self.scaled(s), o.scaled(s));
        let neg = (n < 0) != (d < 0);
        let (n, d) = (n.unsigned_abs(), d.unsigned_abs());
        if n == 0 {
            return 0.0;
        }
        let q = n / d;
        let mut r = n % d;
        let mut digits: Vec<u8> = if q > 0 {
            q.to_string().into_bytes().iter().map(|b| b - b'0').collect()
        } else {
            vec![]
        };
        // the exponent of the last digit: the integer part's digits end at 10^0
        let mut exp: i64 = 0;
        let significant = |ds: &[u8]| ds.iter().skip_while(|x| **x == 0).count();
        while significant(&digits) < 29 {
            r *= 10;
            digits.push(u8::try_from(r / d).unwrap_or(0));
            r %= d;
            exp -= 1;
        }
        // 29 significant digits: round the 29th away, half to even with what is left as sticky
        let last = digits.pop().unwrap_or(0);
        exp += 1;
        let up = last > 5 || (last == 5 && (r > 0 || digits.last().is_some_and(|x| x % 2 == 1)));
        if up {
            let mut i = digits.len();
            loop {
                if i == 0 {
                    digits.insert(0, 1);
                    break;
                }
                i -= 1;
                if digits[i] == 9 {
                    digits[i] = 0;
                } else {
                    digits[i] += 1;
                    break;
                }
            }
        }
        let text: String = digits.iter().map(|x| char::from(b'0' + x)).collect();
        let x: f64 = format!("{text}e{exp}").parse().unwrap_or(0.0);
        if neg { -x } else { x }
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
            json!(a.div_to_f64(b))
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

/// `month_rows`: the dashboard's month lines. A number keeps the kind it was read back as (Python's `round` of a
/// whole number read back as an int stays an int).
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
        let whole = |v: &Value| if v.is_i64() || v.is_u64() { v.as_i64() } else { None };
        let cell = |i: usize| match cells.get(i) {
            Some(v) if number(v).is_some() => v.clone(),
            _ => Value::Null,
        };
        let g4 = match cells.get(1).and_then(whole) {
            Some(i) => json!(i),
            None => json!(py_round(g4, 2)),
        };
        let pct = match cells.get(5) {
            Some(v) if v.is_i64() || v.is_u64() => {
                let i = v.as_i64().unwrap_or(0);
                if i < 1 { json!(i * 100) } else { json!(i) }
            }
            Some(v) => match number(v) {
                Some(p) if p < 1.0 => json!(py_round(p * 100.0, 2)),
                Some(p) => json!(p),
                None => Value::Null,
            },
            None => Value::Null,
        };
        let status = match cells.get(6) {
            Some(Value::Null) | None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(v) => as_text(v),
        };
        out.push(
            json!({"month": day.format("%Y-%m").to_string(), "g4": g4, "charge": cell(2),
                        "total": cell(4), "pct": pct, "status": status}),
        );
    }
    out
}

/// A number as openpyxl writes it (`"%.16g"`) and reads it back: an int when the text has no point or exponent.
pub fn openpyxl_number(x: f64) -> Value {
    if !x.is_finite() {
        return Value::Null;
    }
    let sci = format!("{x:.15e}");
    let (_, e) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = e.parse().unwrap_or(0);
    let text = if !(-4..16).contains(&exp) {
        let (m, _) = sci.split_once('e').unwrap_or((&sci, "0"));
        let m = if m.contains('.') {
            m.trim_end_matches('0').trim_end_matches('.')
        } else {
            m
        };
        format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        let places = usize::try_from(15 - exp).unwrap_or(0);
        let t = format!("{x:.places$}");
        if t.contains('.') {
            t.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            t
        }
    };
    if text.contains(['.', 'e']) {
        json!(text.parse::<f64>().unwrap_or(x))
    } else {
        text.parse::<i64>().map_or_else(|_| json!(x), |i| json!(i))
    }
}

/// One statement value as the engine reads it back from the StatementOfAccount workbook the pipeline writes
/// (core/xlsx.py with xlsxwriter, read by openpyxl): text as is (control characters as `_xHHHH_`), a number through
/// `%.16g`, nothing as None.
pub fn ledger_value(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(
            s.chars()
                .map(|c| match c {
                    '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' => format!("_x{:04X}_", c as u32),
                    c => c.to_string(),
                })
                .collect(),
        ),
        Value::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => json!(i),
            _ => openpyxl_number(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::Bool(b) => json!(b),
        _ => Value::Null,
    }
}

/// The statement as `read_sheet` hands it to `build_report`, recorded as the pipeline records it (LEDGER_FIELDS).
pub fn ledger_of(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .map(|r| {
            Value::Object(
                LEDGER_FIELDS
                    .iter()
                    .map(|k| ((*k).to_string(), ledger_value(r.get(*k).unwrap_or(&Value::Null))))
                    .collect(),
            )
        })
        .collect()
}

/// The fields of a statement line the report's rules read (pipeline.py LEDGER_FIELDS).
pub const LEDGER_FIELDS: [&str; 5] = ["DT", "DOCDATE", "AMOUNT", "TEXT", "VENDORCODE"];

/// The recorded ledger as engine lines.
pub fn entries(ledger: &[Value]) -> Result<Vec<Entry>> {
    ledger.iter().map(entry).collect()
}

/// The service months with a TOT marketing charge and no G4 line (the engine's warning).
pub fn unshown(ledger: &[Entry]) -> Result<Vec<String>> {
    let mut g4 = BTreeSet::new();
    let mut ads = BTreeSet::new();
    for r in ledger {
        if r.dt == "G4"
            && let Some(d) = r.day.as_deref()
        {
            g4.insert(doc_date(d)?.format("%Y-%m").to_string());
        }
        if r.text.contains("TOT Mkt") {
            ads.insert(service_month(&r.text)?);
        }
    }
    Ok(ads.difference(&g4).cloned().collect())
}

/// engine.py `build_report`'s workbook, laid out as openpyxl leaves it: the sheet `Monthly Simple Report` with the
/// title and header in the dark fill, the month rows banded, the total row, the notes merged across, the number
/// formats, widths, heights, the pane at B3, the filter over the header and months and the A4 landscape page.
pub fn write_report(path: &std::path::Path, table: &[Value]) -> Result<()> {
    use rust_xlsxwriter::{Color, ExcelDateTime, Format, FormatAlign, FormatPattern, Workbook};
    let head = Format::new()
        .set_background_color(Color::RGB(0x24476A))
        .set_pattern(FormatPattern::Solid)
        .set_font_color(Color::White)
        .set_bold()
        .set_text_wrap()
        .set_align(FormatAlign::VerticalCenter);
    let note = Format::new().set_text_wrap().set_align(FormatAlign::VerticalCenter);
    let formats = ["mmm-yyyy", "#,##0.00", "#,##0.00", "#,##0.00", "#,##0.00", "0.00%", ""];
    let month_rows = table
        .iter()
        .skip(2)
        .take_while(|r| r[0].as_str().is_some_and(|t| t != "TOTAL"))
        .count();
    let last = 2 + month_rows; // openpyxl's 1-based row of the last month
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Monthly Simple Report")?;
    let title = table.first().and_then(|r| r[0].as_str()).unwrap_or_default();
    ws.merge_range(0, 0, 0, 6, title, &head)?;
    for (i, r) in table.iter().enumerate().skip(1) {
        let row = u32::try_from(i)?; // 0-based
        let n = i + 1; // openpyxl's row
        if n > last + 1 {
            break;
        }
        let cells = r.as_array().map(Vec::as_slice).unwrap_or_default();
        for c in 0..7u16 {
            let mut f = if n == 2 || n == last + 1 {
                head.clone()
            } else {
                Format::new()
            };
            if n >= 3 && !formats[c as usize].is_empty() {
                f = f.set_num_format(formats[c as usize]);
            }
            if n >= 3 && n <= last && n % 2 == 1 {
                f = f
                    .set_background_color(Color::RGB(0xEEF3F8))
                    .set_pattern(FormatPattern::Solid);
            }
            match cells.get(c as usize).unwrap_or(&Value::Null) {
                Value::Null => {
                    ws.write_blank(row, c, &f)?;
                }
                Value::String(t) if c == 0 && n >= 3 && n <= last => {
                    let d = parse_date(t).with_context(|| format!("month {t}"))?;
                    let when = ExcelDateTime::from_ymd(
                        u16::try_from(chrono::Datelike::year(&d))?,
                        u8::try_from(chrono::Datelike::month(&d))?,
                        1,
                    )?;
                    ws.write_datetime_with_format(row, c, when, &f)?;
                }
                Value::String(t) => {
                    ws.write_string_with_format(row, c, t, &f)?;
                }
                v => {
                    ws.write_number_with_format(row, c, number(v).unwrap_or(0.0), &f)?;
                }
            }
        }
    }
    let first_note = last + 2; // 0-based row of the first note (a blank row after the total)
    for (k, r) in table.iter().skip(last + 1).enumerate() {
        let row = u32::try_from(first_note + k)?;
        let text = r[0].as_str().unwrap_or_default();
        ws.merge_range(row, 0, row, 6, text, &note)?;
        ws.set_row_height(row, 31)?;
    }
    ws.set_row_height(0, 29)?;
    ws.set_row_height(1, 42)?;
    for (c, w) in [16.0, 25.0, 25.0, 19.0, 27.0, 18.0, 30.0].into_iter().enumerate() {
        ws.set_column_width(u16::try_from(c)?, w)?;
    }
    ws.set_freeze_panes(2, 1)?;
    ws.autofilter(1, 0, u32::try_from(last - 1)?, 6)?;
    let end = u32::try_from(first_note + table.len().saturating_sub(last + 1))?.saturating_sub(1);
    ws.set_landscape();
    ws.set_paper_size(9);
    ws.set_print_fit_to_pages(1, 1);
    ws.set_print_center_horizontally(true);
    ws.set_print_area(0, 0, end, 6)?;
    wb.save(path)?;
    Ok(())
}

/// `report_table`: the saved sheet read back as openpyxl reads it (rows with a value, 7 cells each, a month as its
/// time, a number through `%.16g`).
pub fn read_back(path: &std::path::Path) -> Result<Vec<Value>> {
    use ultron_core::xlsx::Cell;
    let rows = ultron_core::xlsx::read_rows(path, None)?;
    Ok(rows
        .into_iter()
        .filter(|r| r.iter().any(|c| !matches!(c, Cell::Empty)))
        .map(|r| {
            let mut cells: Vec<Value> = r
                .iter()
                .map(|c| match c {
                    Cell::Empty => Value::Null,
                    Cell::Bool(b) => json!(b),
                    Cell::Int(i) => json!(i),
                    Cell::Float(f) => openpyxl_number(*f),
                    Cell::Text(t) => json!(t),
                    Cell::Date(d) => json!(format!("{} 00:00:00.000000", d.format("%Y-%m-%d"))),
                    Cell::DateTime(t) => json!(crate::shadow_kit::time_text(t)),
                })
                .collect();
            cells.resize(7, Value::Null);
            Value::Array(cells)
        })
        .collect())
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

    /// The whole run's own steps on the two recorded Python runs: the workbook written, read back as openpyxl reads
    /// it, the text and the dashboard lines from what was read back, all exactly as the Python run recorded them.
    #[test]
    fn workbook_reads_back_as_python_recorded() {
        for name in ["ajio_ads", "ajio_ads_year"] {
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../fixtures/golden/shadow/{name}.json"));
            let b: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json");
            let ledger = entries(b["ledger"].as_array().expect("ledger")).expect("entries");
            let made = table(&ledger).expect("table");
            let dir = tempfile::tempdir().expect("tmp");
            let out = dir.path().join("AJIO_Simple_Monthly_G4_Charges.xlsx");
            write_report(&out, &made).expect("write");
            let back = read_back(&out).expect("read back");
            assert_eq!(Value::Array(back.clone()), b["table"], "{name} table");
            let p = &b["period"];
            let day = |k: &str| parse_date(p[k].as_str().expect("day")).expect("date");
            let n = p["lines"].as_i64().expect("lines");
            assert_eq!(
                summary(&back, day("start"), day("end"), n),
                b["text"].as_str().expect("text"),
                "{name}"
            );
            assert_eq!(Value::Array(months(&back)), b["months"], "{name} months");
        }
    }

    #[test]
    fn numbers_as_openpyxl_reads_them() {
        assert_eq!(openpyxl_number(125000.0), json!(125000));
        assert_eq!(openpyxl_number(0.1 + 0.2), json!(0.3));
        assert_eq!(openpyxl_number(-0.5), json!(-0.5));
        assert_eq!(openpyxl_number(1e20), json!(1e20));
        assert_eq!(openpyxl_number(0.00001234), json!(0.00001234));
        assert_eq!(ledger_value(&json!("a\rb")), json!("a_x000D_b"));
        assert_eq!(ledger_value(&json!(1.0)), json!(1));
        assert_eq!(ledger_value(&json!("")), json!(""));
    }
}
