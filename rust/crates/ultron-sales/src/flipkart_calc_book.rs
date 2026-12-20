//! The Flipkart calculator workbook (`calculator.py` `write_workbook`), laid out like the owner's Myntra calculator:
//! Summary, TP TO SP (P / F / C / L / S slot blocks, SP, then the forward check), SP TO TP, Parameter (CLF),
//! Parameter1 (Commission, Fixed_Fee), Parameter Rate Card, _Calc_Config (Price_Slots, Price_Thresholds,
//! Slot_Starts) and the hidden _Profile_Quotes. The same sheets, cells, formulas, cached results, names, tables,
//! list checks, formats and widths as xlsxwriter writes them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::NaiveDateTime;
use serde_json::{Map, Value};
use ultron_core::xlsx::rust_xlsxwriter::{
    Color, DataValidation, Format, FormatAlign, FormatBorder, Formula, Table, TableColumn, TableStyle, Workbook,
    Worksheet,
};
use ultron_workings::shadow_kit::py_str;

use crate::flipkart_calc::group_key;
use crate::py;

const LOW: i64 = 100;
const GST_ON_FEES: f64 = 0.18;
const TCS_TDS: f64 = 0.006;

/// One price slot shared by every Brand-Category (`slots_of`).
struct Slot {
    start: i64,
    label: Value,
    threshold: f64,
}

/// `slots_of`: every slab end of any group starts a new slot.
fn slots_of(params: &[Map<String, Value>]) -> Vec<Slot> {
    let ends: BTreeSet<i64> = params
        .iter()
        .filter_map(|p| p.get("SP to").and_then(py::int))
        .filter(|e| *e < 99999)
        .collect();
    let mut out = Vec::new();
    let mut start = 0;
    for e in ends {
        #[allow(clippy::cast_precision_loss)]
        out.push(Slot {
            start,
            label: Value::from(e),
            threshold: (e + 1) as f64,
        });
        start = e + 1;
    }
    out.push(Slot {
        start,
        label: Value::from(format!("{start}+")),
        threshold: 1e99,
    });
    out
}

/// `xl_col_to_name`: 0 -> A.
pub fn col(mut c: usize) -> String {
    let mut out = Vec::new();
    c += 1;
    while c > 0 {
        let r = (c - 1) % 26;
        out.push(char::from(b'A' + u8::try_from(r).unwrap_or(0)));
        c = (c - 1) / 26;
    }
    out.iter().rev().collect()
}

/// Python `format(x, "g")` (6 significant digits).
pub fn g6(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return py_str(&serde_json::json!(x));
    }
    let sci = format!("{x:.5e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or_default();
    let strip = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if (-4..6).contains(&exp) {
        let decimals = usize::try_from(5 - exp).unwrap_or_default();
        strip(&format!("{x:.decimals$}"))
    } else {
        format!(
            "{}e{}{:02}",
            strip(mantissa),
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        )
    }
}

/// Python `f"{x:.0%}"`.
fn pct0(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

/// Python `ws.write(row, col, value, fmt)`: None as a blank (styled when a format is given), a number, text, a bool.
fn put(ws: &mut Worksheet, r: u32, c: u16, v: &Value, f: Option<&Format>) -> Result<()> {
    match (v, f) {
        (Value::Null, Some(f)) => {
            ws.write_blank(r, c, f)?;
        }
        (Value::Null, None) => {}
        (Value::Bool(b), Some(f)) => {
            ws.write_boolean_with_format(r, c, *b, f)?;
        }
        (Value::Bool(b), None) => {
            ws.write_boolean(r, c, *b)?;
        }
        (Value::Number(n), Some(f)) => {
            ws.write_number_with_format(r, c, n.as_f64().unwrap_or(0.0), f)?;
        }
        (Value::Number(n), None) => {
            ws.write_number(r, c, n.as_f64().unwrap_or(0.0))?;
        }
        (Value::String(s), Some(f)) => {
            ws.write_string_with_format(r, c, s, f)?;
        }
        (Value::String(s), None) => {
            ws.write_string(r, c, s)?;
        }
        (other, Some(f)) => {
            ws.write_string_with_format(r, c, py_str(other), f)?;
        }
        (other, None) => {
            ws.write_string(r, c, py_str(other))?;
        }
    }
    Ok(())
}

fn put_row(ws: &mut Worksheet, r: u32, c: u16, values: &[Value], f: Option<&Format>) -> Result<()> {
    for (i, v) in values.iter().enumerate() {
        put(ws, r, c + u16::try_from(i)?, v, f)?;
    }
    Ok(())
}

fn text_row(ws: &mut Worksheet, r: u32, c: u16, values: &[&str], f: &Format) -> Result<()> {
    for (i, v) in values.iter().enumerate() {
        ws.write_string_with_format(r, c + u16::try_from(i)?, *v, f)?;
    }
    Ok(())
}

/// `ws.write_formula(r, c, formula, fmt, value)`: the cached result is `value` (xlsxwriter's 0 when not given; an
/// empty one is the sheet's default result, set to "" on every sheet).
fn formula(ws: &mut Worksheet, r: u32, c: usize, f: &str, fmt: Option<&Format>, result: Option<&str>) -> Result<()> {
    let fo = Formula::new(f).set_result(result.unwrap_or("0"));
    let c = u16::try_from(c)?;
    match fmt {
        Some(fmt) => ws.write_formula_with_format(r, c, fo, fmt)?,
        None => ws.write_formula(r, c, fo)?,
    };
    Ok(())
}

fn widths(ws: &mut Worksheet, first: usize, last: usize, w: f64) -> Result<()> {
    for c in first..=last {
        ws.set_column_width(u16::try_from(c)?, w)?;
    }
    Ok(())
}

fn s(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(t)) => t.clone(),
        Some(o) => py_str(o),
    }
}

/// What the workbook is made from: the run's tables (as `flipkart_calc::rebuild` makes them), the payouts read for
/// each profile and the rate cards.
pub struct Book<'a> {
    pub started: NaiveDateTime,
    /// the highest SP quoted (calculator.py HIGH: 3,000)
    pub high: i64,
    pub tier: &'a str,
    pub params: &'a [Map<String, Value>],
    pub rate_cards: &'a [Map<String, Value>],
    pub checks: &'a [(String, (i64, i64))],
    pub tp_rows: &'a [Map<String, Value>],
    pub sp_rows: &'a [Map<String, Value>],
    /// key -> {brand, category, listings, package}
    pub info: &'a [(String, Value)],
    /// key -> SP -> payout
    pub payouts: &'a HashMap<String, BTreeMap<i64, i64>>,
}

/// `write_workbook`.
#[allow(clippy::too_many_lines)]
pub fn write(out: &Path, b: &Book<'_>) -> Result<()> {
    let high = b.high;
    let slots = slots_of(b.params);
    let n = slots.len();
    let keys: Vec<String> = b
        .params
        .iter()
        .filter_map(|p| p.get("Key").and_then(Value::as_str).map(String::from))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut by_key: HashMap<&str, Vec<&Map<String, Value>>> = HashMap::new();
    for p in b.params {
        if let Some(k) = p.get("Key").and_then(Value::as_str) {
            by_key.entry(k).or_default().push(p);
        }
    }
    let at = |key: &str, sp: i64| -> Result<&Map<String, Value>> {
        by_key
            .get(key)
            .into_iter()
            .flatten()
            .find(|p| {
                p.get("SP from").and_then(py::int).is_some_and(|f| f <= sp)
                    && p.get("SP to").and_then(py::int).is_some_and(|t| sp <= t)
            })
            .copied()
            .with_context(|| format!("no price slab of {key} at {sp}"))
    };
    if keys.is_empty() {
        bail!("No verified fulfilment rates available for the calculator");
    }
    let info: HashMap<&str, &Value> = b.info.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let field = |k: &str, f: &str| info.get(k).map(|v| v[f].clone()).unwrap_or(Value::Null);
    let num = |m: &Map<String, Value>, k: &str| m.get(k).and_then(py::num).unwrap_or(0.0);

    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    let title = Format::new().set_bold().set_font_size(14);
    let head = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0x00DD_EBF7))
        .set_border(FormatBorder::Thin)
        .set_text_wrap()
        .set_align(FormatAlign::Top);
    let inp = Format::new().set_background_color(Color::RGB(0x00FF_F2CC));
    let pct = Format::new().set_num_format("0.0%");
    let num2 = Format::new().set_num_format("#,##0.00");
    let names = [
        "Summary",
        "TP TO SP",
        "SP TO TP",
        "Parameter",
        "Parameter1",
        "Parameter Rate Card",
        "_Calc_Config",
    ];
    let mut sheets: Vec<Worksheet> = Vec::new();
    for nm in names {
        let mut ws = Worksheet::new();
        ws.set_name(nm)?;
        ws.set_formula_result_default("");
        sheets.push(ws);
    }
    let idx = |nm: &str| names.iter().position(|x| *x == nm).unwrap_or(0);

    // Keep quotes from each national split. An absent quote stays blank in both directions.
    let mut quotes_ws = Worksheet::new();
    quotes_ws.set_name("_Profile_Quotes")?;
    quotes_ws.set_hidden(true);
    let empty = BTreeMap::new();
    let payouts_of = |k: &str| b.payouts.get(k).unwrap_or(&empty);
    let reverse_by_key: HashMap<&str, Vec<i64>> = keys
        .iter()
        .map(|k| (k.as_str(), crate::flipkart_calc::reverse_prices(payouts_of(k))))
        .collect();
    let nk = keys.len();
    for (i, key) in keys.iter().enumerate() {
        let r = u32::try_from(i)?;
        quotes_ws.write_string(r, 0, key)?;
        for (j, sp) in (LOW..=high).enumerate() {
            if let Some(p) = payouts_of(key).get(&sp) {
                #[allow(clippy::cast_precision_loss)]
                quotes_ws.write_number(r, u16::try_from(j + 1)?, *p as f64)?;
            }
        }
        for (j, sp) in reverse_by_key[key.as_str()].iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            quotes_ws.write_number(u32::try_from(nk + i)?, u16::try_from(j + 1)?, *sp as f64)?;
        }
    }
    let span = usize::try_from(high - LOW + 1)?;
    wb.define_name("Profile_Keys", &format!("=_Profile_Quotes!$A$1:$A${nk}"))?;
    wb.define_name("Profile_Payouts", &format!("=_Profile_Quotes!$B$1:${}${nk}", col(span)))?;
    wb.define_name(
        "Profile_Prices",
        &format!(
            "=_Profile_Quotes!$B${}:${}${}",
            nk + 1,
            col(usize::try_from(high + 1)?),
            2 * nk
        ),
    )?;

    let quote_formula = |key: &str, valid: &str, value: &str, reverse: bool| -> String {
        let (rates, low) = if reverse {
            ("Profile_Prices", 0)
        } else {
            ("Profile_Payouts", LOW)
        };
        let lookup = format!("INDEX({rates},MATCH({key},Profile_Keys,0),{value}-{low}+1)");
        format!(
            "=IFERROR(IF(AND({valid},ISNUMBER({value}),{value}=INT({value}),{value}>={},{value}<={high}),\
             IF(ISNUMBER({lookup}),{lookup},\"\"),\"\"),\"\")",
            low.max(1)
        )
    };

    // _Calc_Config: slot numbers, price points, thresholds (price < threshold), slot starts
    {
        let ws = &mut sheets[idx("_Calc_Config")];
        ws.write_string_with_format(0, 0, "Slot", &bold)?;
        for i in 1..=n {
            #[allow(clippy::cast_precision_loss)]
            ws.write_number_with_format(0, u16::try_from(i)?, i as f64, &bold)?;
        }
        ws.write_string_with_format(1, 0, "Price Point", &bold)?;
        ws.write_string_with_format(2, 0, "Threshold", &bold)?;
        ws.write_string_with_format(3, 0, "Slot start", &bold)?;
        for (i, sl) in slots.iter().enumerate() {
            let c = u16::try_from(i + 1)?;
            put(ws, 1, c, &sl.label, None)?;
            ws.write_number(2, c, sl.threshold)?;
            #[allow(clippy::cast_precision_loss)]
            ws.write_number(3, c, sl.start as f64)?;
        }
    }
    let last = col(n);
    wb.define_name("Price_Slots", &format!("=_Calc_Config!$B$2:${last}$2"))?;
    wb.define_name("Price_Thresholds", &format!("=_Calc_Config!$B$3:${last}$3"))?;
    wb.define_name("Slot_Starts", &format!("=_Calc_Config!$B$4:${last}$4"))?;

    // Parameter: constants + CLF (customer logistics fee) by Brand-Category and slot
    let labels: Vec<Value> = slots.iter().map(|s| s.label.clone()).collect();
    {
        let ws = &mut sheets[idx("Parameter")];
        ws.write_string_with_format(0, 0, "TDS_TCS", &bold)?;
        ws.write_number(0, 1, TCS_TDS / 1.05)?;
        ws.write_string(
            0,
            2,
            "TCS 0.5% + TDS 0.1% of the taxable value (seller price / 1.05, product GST 5%)",
        )?;
        ws.write_string_with_format(1, 0, "GST_On_Charges", &bold)?;
        ws.write_number(1, 1, GST_ON_FEES)?;
        ws.write_string(1, 2, "GST on commission and fees")?;
        ws.write_string_with_format(
            3,
            0,
            "Customer logistics fee (CLF, Rs) by price slot: seller price = SP - CLF",
            &bold,
        )?;
        let mut hdr: Vec<Value> = ["Brand", "Category", "Vlookup", "Package (kg, cm)"]
            .iter()
            .map(|h| Value::from(*h))
            .collect();
        hdr.extend(labels.iter().cloned());
        put_row(ws, 4, 0, &hdr, Some(&head))?;
        for (i, k) in keys.iter().enumerate() {
            let r = u32::try_from(i + 5)?;
            put_row(
                ws,
                r,
                0,
                &[
                    field(k, "brand"),
                    field(k, "category"),
                    Value::from(k.as_str()),
                    field(k, "package"),
                ],
                None,
            )?;
            for (j, sl) in slots.iter().enumerate() {
                let clf = at(k, sl.start)?.get("CLF").cloned().unwrap_or(Value::Null);
                put(ws, r, u16::try_from(4 + j)?, &clf, None)?;
            }
        }
        widths(ws, 0, 1, 16.0)?;
        widths(ws, 2, 2, 28.0)?;
        widths(ws, 3, 3, 20.0)?;
    }
    wb.define_name("TDS_TCS", "=Parameter!$B$1")?;
    wb.define_name("GST_On_Charges", "=Parameter!$B$2")?;
    let (r1, r2) = (6, nk + 5);
    wb.define_name("CLF_Keys", &format!("=Parameter!$C${r1}:$C${r2}"))?;
    wb.define_name("CLF_Rates", &format!("=Parameter!$E${r1}:${}${r2}", col(3 + n)))?;

    // Fixed_Fee holds all non-commission fees, including FBF pick and pack.
    let f0 = nk + 3; // Fixed_Fee header row (0-based)
    {
        let ws = &mut sheets[idx("Parameter1")];
        let mut hdr: Vec<Value> = ["Brand", "Category", "Vlookup"]
            .iter()
            .map(|h| Value::from(*h))
            .collect();
        hdr.extend(labels.iter().cloned());
        put_row(ws, 0, 0, &hdr, Some(&head))?;
        for (i, k) in keys.iter().enumerate() {
            let r = u32::try_from(i + 1)?;
            put_row(
                ws,
                r,
                0,
                &[field(k, "brand"), field(k, "category"), Value::from(k.as_str())],
                None,
            )?;
            for (j, sl) in slots.iter().enumerate() {
                let rate = at(k, sl.start)?.get("Commission %").cloned().unwrap_or(Value::Null);
                put(ws, r, u16::try_from(3 + j)?, &rate, Some(&pct))?;
            }
        }
        ws.write_string_with_format(
            u32::try_from(f0 - 1)?,
            0,
            "Non-commission fees (Rs, including collection, shipping and FBF pick and pack)",
            &bold,
        )?;
        put_row(ws, u32::try_from(f0)?, 0, &hdr, Some(&head))?;
        for (i, k) in keys.iter().enumerate() {
            let r = u32::try_from(f0 + 1 + i)?;
            put_row(
                ws,
                r,
                0,
                &[field(k, "brand"), field(k, "category"), Value::from(k.as_str())],
                None,
            )?;
            for (j, sl) in slots.iter().enumerate() {
                let p = at(k, sl.start)?;
                let fee = num(p, "Fixed fee") + num(p, "Collection fee") + num(p, "Shipping fee");
                ws.write_number(r, u16::try_from(3 + j)?, fee)?;
            }
        }
        widths(ws, 0, 1, 16.0)?;
        widths(ws, 2, 2, 28.0)?;
    }
    wb.define_name("Commission_Keys", &format!("=Parameter1!$C$2:$C${}", nk + 1))?;
    wb.define_name(
        "Commission_Rates",
        &format!("=Parameter1!$D$2:${}${}", col(2 + n), nk + 1),
    )?;
    wb.define_name(
        "Fixed_Fee_Keys",
        &format!("=Parameter1!$C${}:$C${}", f0 + 2, f0 + 1 + nk),
    )?;
    wb.define_name(
        "Fixed_Fee_Rates",
        &format!("=Parameter1!$D${}:${}${}", f0 + 2, col(2 + n), f0 + 1 + nk),
    )?;

    // the fulfilment cell of a pricing row: (validity test, the key it starts on, the key's formula)
    let fulfilment_cell = |ws: &mut Worksheet,
                           row: u32,
                           column: usize,
                           listing: &Map<String, Value>|
     -> Result<(String, Option<String>, String)> {
        let pack: Vec<Value> = listing
            .get("Package")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let base = group_key(
            listing.get("Brand").unwrap_or(&Value::Null),
            listing.get("Category").unwrap_or(&Value::Null),
            &pack,
        );
        let available: Vec<&str> = ["NON_FBF", "FBF"]
            .into_iter()
            .filter(|m| info.contains_key(format!("{base}|{m}").as_str()))
            .collect();
        let profile = listing.get("Profile").unwrap_or(&Value::Null);
        let mut selected: Option<String> = match profile {
            Value::Null => None,
            v => Some(s(Some(v))),
        };
        if selected.as_deref() == Some("FBF_AND_NON_FBF") {
            selected = available.first().map(|m| (*m).to_string());
        }
        let chosen = selected.filter(|m| available.contains(&m.as_str()));
        let c = u16::try_from(column)?;
        ws.write_string_with_format(row, c, chosen.as_deref().unwrap_or("Unavailable"), &inp)?;
        if !available.is_empty() {
            ws.add_data_validation(row, c, row, c, &DataValidation::new().allow_list_strings(&available)?)?;
        }
        // Guard even pasted values, which can bypass Excel list validation.
        let cell = format!("{}{}", col(column), row + 1);
        let valid: Vec<String> = available.iter().map(|m| format!("{cell}=\"{m}\"")).collect();
        let key = chosen.map(|m| format!("{base}|{m}"));
        let expression = format!("\"{}|\"&{cell}", base.replace('"', "\"\""));
        let valid = if valid.is_empty() {
            "FALSE".to_string()
        } else {
            format!("OR({})", valid.join(","))
        };
        Ok((valid, key, expression))
    };
    let fee_formula = |ws: &mut Worksheet, r: u32, c: usize, f: &str, payout: &str, fmt: Option<&Format>| {
        formula(
            ws,
            r,
            c,
            &format!("=IF(ISNUMBER({payout}),{},\"\")", &f[1..]),
            fmt,
            Some(""),
        )
    };

    // TP TO SP
    {
        let ws = &mut sheets[idx("TP TO SP")];
        let mut cols: Vec<String> = ["FSN", "Brand", "Category", "SKU", "TP", "Brand-Category", "Fulfilment"]
            .iter()
            .map(|c| (*c).to_string())
            .collect();
        for blk in ["P", "F", "C", "L", "S"] {
            cols.extend((1..=n).map(|i| format!("{blk}{i:02}")));
        }
        cols.extend(
            [
                "SP",
                "Sell Price",
                "Slab Slot",
                "Slab Price Point",
                "CLF",
                "Seller Price",
                "Comm %",
                "Comm",
                "Fixed Fee",
                "GST on Charges",
                "TDS_TCS",
                "Payout",
                "OG TP",
                "DELTA",
                "SP by Flipkart",
                "Flipkart Status",
                "Current SP",
                "Current Settlement",
                "MRP",
                "Discount %",
                "REMARK",
            ]
            .iter()
            .map(|c| (*c).to_string()),
        );
        let ci: HashMap<&str, usize> = cols.iter().enumerate().map(|(i, c)| (c.as_str(), i)).collect();
        let l = |name: &str| col(ci[name]);
        let hdr: Vec<&str> = cols.iter().map(String::as_str).collect();
        text_row(ws, 0, 0, &hdr, &head)?;
        for (i, t) in b.tp_rows.iter().enumerate() {
            let r = u32::try_from(i + 1)?;
            let x = r + 1;
            let key = format!("$F{x}");
            let payout = format!("{}{x}", l("Payout"));
            let get = |k: &str| t.get(k).cloned().unwrap_or(Value::Null);
            put_row(
                ws,
                r,
                0,
                &[get("FSN"), get("Brand"), get("Category"), get("SKU"), get("Final TP")],
                None,
            )?;
            let (valid, default_key, expression) = fulfilment_cell(ws, r, 6, t)?;
            let prices = default_key
                .as_deref()
                .and_then(|k| reverse_by_key.get(k))
                .cloned()
                .unwrap_or_default();
            let tp = t
                .get("Final TP")
                .filter(|v| v.is_i64() || v.is_u64())
                .and_then(Value::as_i64);
            let initial_sp = tp
                .filter(|tp| *tp > 0 && usize::try_from(*tp).is_ok_and(|i| i < prices.len()))
                .and_then(|tp| prices.get(usize::try_from(tp).ok()?).copied());
            let initial_payout =
                initial_sp.and_then(|sp| payouts_of(default_key.as_deref().unwrap_or("")).get(&sp).copied());
            formula(ws, r, 5, &format!("=IF({valid},{expression},\"\")"), None, None)?;
            let sp = format!("{}{x}", l("SP"));
            for k in 1..=n {
                let p = l(&format!("P{k:02}"));
                formula(
                    ws,
                    r,
                    ci[format!("P{k:02}").as_str()],
                    &format!("=IFERROR(INDEX(Price_Slots,1,{k}),\"\")"),
                    None,
                    None,
                )?;
                fee_formula(
                    ws,
                    r,
                    ci[format!("F{k:02}").as_str()],
                    &format!(
                        "=IF({p}{x}=\"\",\"\",IFERROR(INDEX(Fixed_Fee_Rates,MATCH({key},Fixed_Fee_Keys,0),{k})*(1+GST_On_Charges),0))"
                    ),
                    &payout,
                    None,
                )?;
                fee_formula(
                    ws,
                    r,
                    ci[format!("C{k:02}").as_str()],
                    &format!(
                        "=IF({p}{x}=\"\",\"\",IFERROR(INDEX(Commission_Rates,MATCH({key},Commission_Keys,0),{k})*(1+GST_On_Charges),0))"
                    ),
                    &payout,
                    None,
                )?;
                fee_formula(
                    ws,
                    r,
                    ci[format!("L{k:02}").as_str()],
                    &format!("=IF({p}{x}=\"\",\"\",IFERROR(INDEX(CLF_Rates,MATCH({key},CLF_Keys,0),{k}),0))"),
                    &payout,
                    None,
                )?;
                formula(
                    ws,
                    r,
                    ci[format!("S{k:02}").as_str()],
                    &format!(
                        "=IF(AND(ISNUMBER({sp}),{sp}>=INDEX(Slot_Starts,1,{k}),{sp}<INDEX(Price_Thresholds,1,{k})),{sp},\"\")"
                    ),
                    None,
                    None,
                )?;
            }
            let initial = initial_sp.map(|v| v.to_string()).unwrap_or_default();
            formula(
                ws,
                r,
                ci["SP"],
                &quote_formula(&key, &valid, &format!("E{x}"), true),
                None,
                Some(&initial),
            )?;
            let [sell, slot, clf, seller] =
                ["Sell Price", "Slab Slot", "CLF", "Seller Price"].map(|c| format!("{}{x}", l(c)));
            let [comm, fix] = ["Comm", "Fixed Fee"].map(|c| format!("{}{x}", l(c)));
            formula(
                ws,
                r,
                ci["Sell Price"],
                &format!("=IF({sp}=\"\",\"\",{sp})"),
                None,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Slab Slot"],
                &format!("=IFERROR(MATCH(1,INDEX(({sell}<Price_Thresholds)*(Price_Slots<>\"\"),0),0),\"\")"),
                &payout,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Slab Price Point"],
                &format!("=IFERROR(INDEX(Price_Slots,1,{slot}),\"\")"),
                &payout,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["CLF"],
                &format!("=IFERROR(INDEX(CLF_Rates,MATCH({key},CLF_Keys,0),{slot}),0)"),
                &payout,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Seller Price"],
                &format!("=IFERROR({sell}-{clf},\"\")"),
                &payout,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Comm %"],
                &format!("=IFERROR(INDEX(Commission_Rates,MATCH({key},Commission_Keys,0),{slot}),0)"),
                &payout,
                Some(&pct),
            )?;
            fee_formula(
                ws,
                r,
                ci["Comm"],
                &format!("=IFERROR({seller}*{}{x},\"\")", l("Comm %")),
                &payout,
                Some(&num2),
            )?;
            fee_formula(
                ws,
                r,
                ci["Fixed Fee"],
                &format!("=IFERROR(INDEX(Fixed_Fee_Rates,MATCH({key},Fixed_Fee_Keys,0),{slot}),0)"),
                &payout,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["GST on Charges"],
                &format!("=IFERROR(({comm}+{fix})*GST_On_Charges,\"\")"),
                &payout,
                Some(&num2),
            )?;
            fee_formula(
                ws,
                r,
                ci["TDS_TCS"],
                &format!("=IFERROR({seller}*TDS_TCS,\"\")"),
                &payout,
                Some(&num2),
            )?;
            let initial = initial_payout.map(|v| v.to_string()).unwrap_or_default();
            formula(
                ws,
                r,
                ci["Payout"],
                &quote_formula(&key, &valid, &sell, false),
                None,
                Some(&initial),
            )?;
            formula(ws, r, ci["OG TP"], &format!("=E{x}"), None, None)?;
            formula(
                ws,
                r,
                ci["DELTA"],
                &format!("=IF({sell}=\"\",\"\",{}{x}-{}{x})", l("Payout"), l("OG TP")),
                None,
                None,
            )?;
            put_row(
                ws,
                r,
                u16::try_from(ci["SP by Flipkart"])?,
                &[
                    get("SP by Flipkart"),
                    get("Flipkart status"),
                    get("Current SP"),
                    get("Current settlement"),
                    get("MRP"),
                ],
                None,
            )?;
            let (fk, mrp) = (format!("{}{x}", l("SP by Flipkart")), format!("{}{x}", l("MRP")));
            formula(
                ws,
                r,
                ci["Discount %"],
                &format!("=IF(OR({sell}=\"\",N({mrp})=0),\"\",1-{sell}/{mrp})"),
                Some(&pct),
                None,
            )?;
            let (profile, final_tp) = (py_str(&get("Profile")), py_str(&get("Final TP")));
            formula(
                ws,
                r,
                ci["REMARK"],
                &format!(
                    "=IF({sell}=\"\",\"Profile or price unavailable\",IF({payout}>E{x},\"Lowest quoted SP pays above TP\",\
                     IF(OR(G{x}<>\"{profile}\",E{x}<>{final_tp}),\"Listing reference uses the original TP and profile\",\
                     IF(AND({fk}<>\"\",ABS(N({fk})-{sell})=1),\"Flipkart reverse SP Rs 1 off (its rounding)\",\
                     IF(AND({fk}<>\"\",{fk}<>{sell}),\"Flipkart SP differs (package / slab)\",\
                     IF({fk}=\"\",\"No listing reverse quote\",IF({sell}<109,\"below Rs 109\",\
                     IF(N({mrp})>0,IF(1-{sell}/{mrp}>0.9,\"over 90% discount\",\"\"),\"\"))))))))"
                ),
                None,
                None,
            )?;
        }
        let columns: Vec<TableColumn> = cols.iter().map(|c| TableColumn::new().set_header(c)).collect();
        let table = Table::new()
            .set_name("Table5")
            .set_header_row(true)
            .set_autofilter(true)
            .set_style(TableStyle::Light9)
            .set_columns(&columns);
        ws.add_table(
            0,
            0,
            u32::try_from(b.tp_rows.len().max(1))?,
            u16::try_from(cols.len() - 1)?,
            &table,
        )?;
        widths(ws, 6, 6, 14.0)?;
        ws.set_freeze_panes(1, 7)?;
        widths(ws, 0, 3, 16.0)?;
        widths(ws, ci["P01"], ci[format!("S{n:02}").as_str()], 7.0)?;
        widths(ws, ci["SP"], cols.len() - 1, 11.0)?;
        widths(ws, ci["REMARK"], ci["REMARK"], 30.0)?;
    }

    // SP TO TP: every live listing; Sell Price is yours to change (yellow), Payout is the settlement
    {
        let ws = &mut sheets[idx("SP TO TP")];
        let cols = [
            "FSN",
            "Brand",
            "Category",
            "SKU",
            "Fulfilment",
            "MRP",
            "Sell Price",
            "Slab Slot",
            "Slab Price Point",
            "CLF",
            "Seller Price",
            "Comm %",
            "Comm",
            "Fixed Fee",
            "GST on Charges",
            "TDS_TCS",
            "Payout",
            "Settlement by Flipkart",
            "Delta",
            "TP",
            "Remark",
        ];
        let ci: HashMap<&str, usize> = cols.iter().enumerate().map(|(i, c)| (*c, i)).collect();
        text_row(ws, 0, 0, &cols, &head)?;
        let mut tp_of: HashMap<String, Value> = HashMap::new();
        for t in b.tp_rows {
            tp_of.insert(s(t.get("FSN")), t.get("Final TP").cloned().unwrap_or(Value::Null));
        }
        for (i, sr) in b.sp_rows.iter().enumerate() {
            let r = u32::try_from(i + 1)?;
            let x = r + 1;
            let get = |k: &str| sr.get(k).cloned().unwrap_or(Value::Null);
            put_row(ws, r, 0, &[get("FSN"), get("Brand"), get("Category"), get("SKU")], None)?;
            let (valid, default_key, key) = fulfilment_cell(ws, r, 4, sr)?;
            let current = get("Current SP");
            let initial_payout = default_key.as_deref().and_then(|k| b.payouts.get(k)).and_then(|p| {
                let sp = py::num(&current).filter(|_| current.is_number())?;
                #[allow(clippy::cast_possible_truncation)]
                (sp.fract() == 0.0).then(|| p.get(&(sp as i64)).copied()).flatten()
            });
            put(ws, r, 5, &get("MRP"), None)?;
            put(ws, r, 6, &current, Some(&inp))?;
            let q = format!("Q{x}");
            fee_formula(
                ws,
                r,
                ci["Slab Slot"],
                &format!("=IFERROR(MATCH(1,INDEX((G{x}<Price_Thresholds)*(Price_Slots<>\"\"),0),0),\"\")"),
                &q,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Slab Price Point"],
                &format!("=IFERROR(INDEX(Price_Slots,1,H{x}),\"\")"),
                &q,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["CLF"],
                &format!("=IFERROR(INDEX(CLF_Rates,MATCH({key},CLF_Keys,0),H{x}),0)"),
                &q,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Seller Price"],
                &format!("=IFERROR(G{x}-J{x},\"\")"),
                &q,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["Comm %"],
                &format!("=IFERROR(INDEX(Commission_Rates,MATCH({key},Commission_Keys,0),H{x}),0)"),
                &q,
                Some(&pct),
            )?;
            fee_formula(ws, r, ci["Comm"], &format!("=IFERROR(K{x}*L{x},\"\")"), &q, Some(&num2))?;
            fee_formula(
                ws,
                r,
                ci["Fixed Fee"],
                &format!("=IFERROR(INDEX(Fixed_Fee_Rates,MATCH({key},Fixed_Fee_Keys,0),H{x}),0)"),
                &q,
                None,
            )?;
            fee_formula(
                ws,
                r,
                ci["GST on Charges"],
                &format!("=IFERROR((M{x}+N{x})*GST_On_Charges,\"\")"),
                &q,
                Some(&num2),
            )?;
            fee_formula(
                ws,
                r,
                ci["TDS_TCS"],
                &format!("=IFERROR(K{x}*TDS_TCS,\"\")"),
                &q,
                Some(&num2),
            )?;
            let initial = initial_payout.map(|v| v.to_string()).unwrap_or_default();
            formula(
                ws,
                r,
                ci["Payout"],
                &quote_formula(&key, &valid, &format!("G{x}"), false),
                None,
                Some(&initial),
            )?;
            put(
                ws,
                r,
                u16::try_from(ci["Settlement by Flipkart"])?,
                &get("Settlement by Flipkart"),
                None,
            )?;
            if current.is_number() {
                formula(
                    ws,
                    r,
                    ci["Delta"],
                    &format!(
                        "=IF(OR(Q{x}=\"\",R{x}=\"\",G{x}<>{},E{x}<>\"{}\"),\"\",Q{x}-R{x})",
                        py_str(&current),
                        py_str(&get("Profile"))
                    ),
                    None,
                    None,
                )?;
            }
            if let Some(tpv) = tp_of.get(&s(sr.get("FSN"))) {
                put(ws, r, u16::try_from(ci["TP"])?, tpv, None)?;
            }
            formula(
                ws,
                r,
                ci["Remark"],
                &format!(
                    "=IF(Q{x}=\"\",\"Profile or price unavailable\",IF(T{x}=\"\",\"\",IF(Q{x}=T{x},\"at TP\",IF(Q{x}<T{x},\"below TP\",\"above TP\"))))"
                ),
                None,
                None,
            )?;
        }
        let columns: Vec<TableColumn> = cols.iter().map(|c| TableColumn::new().set_header(*c)).collect();
        let table = Table::new()
            .set_name("Table4")
            .set_style(TableStyle::Light9)
            .set_columns(&columns);
        ws.add_table(
            0,
            0,
            u32::try_from(b.sp_rows.len().max(1))?,
            u16::try_from(cols.len() - 1)?,
            &table,
        )?;
        ws.set_freeze_panes(1, 0)?;
        widths(ws, 0, 4, 16.0)?;
        widths(ws, 5, cols.len() - 1, 11.0)?;
    }

    // Parameter Rate Card: what Flipkart's rate card call shows (base rates, for reference)
    {
        let ws = &mut sheets[idx("Parameter Rate Card")];
        let rc_cols = ["Key", "Fee", "Price from", "Price to", "Rate / fee"];
        text_row(ws, 0, 0, &rc_cols, &head)?;
        for (i, row) in b.rate_cards.iter().enumerate() {
            let values: Vec<Value> = rc_cols
                .iter()
                .map(|c| row.get(*c).cloned().unwrap_or(Value::Null))
                .collect();
            put_row(ws, u32::try_from(i + 1)?, 0, &values, None)?;
        }
        ws.write_string(
            u32::try_from(b.rate_cards.len() + 2)?,
            0,
            "Flipkart's rate card shows the base commission; the commission charged (Parameter1) comes from \
             Flipkart's own settlement calculator.",
        )?;
        widths(ws, 0, 1, 28.0)?;
        widths(ws, 2, 4, 14.0)?;
    }

    // Summary
    {
        let ws = &mut sheets[idx("Summary")];
        ws.write_string_with_format(0, 0, "Flipkart calculator", &title)?;
        let check = |k: &str| b.checks.iter().find(|(c, _)| c == k).map_or((0, 0), |(_, v)| *v);
        let (tp_known, tp_same) = check("_tp_to_sp");
        let (_, tp_near) = check("_tp_to_sp_1");
        let count = |x: usize| py::commas(i64::try_from(x).unwrap_or_default());
        let lines: Vec<(&str, Value)> = vec![
            (
                "Fulfilment",
                Value::from(
                    "Choose FBF or NON_FBF on each pricing sheet. Payout uses the national zone. Listing references \
                     can be blended.",
                ),
            ),
            ("Built", Value::from(b.started.format("%d %b %Y %H:%M").to_string())),
            ("Seller tier", Value::from(b.tier)),
            ("Brand-category profiles", Value::from(nk)),
            ("Price slots", Value::from(n)),
            (
                "Listings in TP TO SP / SP TO TP",
                Value::from(format!("{} / {}", count(b.tp_rows.len()), count(b.sp_rows.len()))),
            ),
            (
                "TP TO SP: formula SP = Flipkart's reverse SP",
                Value::from(format!("{} of {} listings", py::commas(tp_same), py::commas(tp_known))),
            ),
            (
                "TP TO SP: within Rs 1 of it",
                Value::from(format!("{} of {} listings", py::commas(tp_near), py::commas(tp_known))),
            ),
            (
                "Why Rs 1",
                Value::from(
                    "Flipkart's reverse calculator rounds its SP; its own forward calculator then pays Rs 1 less at \
                     times (TP 417: reverse SP 548 pays 416; 549 pays 417). The workbook's SP pays the TP.",
                ),
            ),
            ("", Value::from("")),
            (
                "How a settlement is made",
                Value::from(
                    "Seller price = SP - CLF. Payout = seller price - Comm - Fixed Fee - GST on Charges (18%) - \
                     TDS_TCS (0.6% of seller price / 1.05).",
                ),
            ),
            (
                "Where the rates come from",
                Value::from(
                    "Flipkart's national settlement quotes at each whole-rupee SP from 100 to 3,000 for each \
                     available brand, category, package and fulfilment profile.",
                ),
            ),
            (
                "TP TO SP",
                Value::from(
                    "Type the TP. SP is the lowest quoted price reaching it. S01..Snn marks its slot. The \
                     listing-level reverse quote can include both profiles.",
                ),
            ),
            (
                "SP TO TP",
                Value::from("Type a Sell Price (yellow): Payout is the settlement."),
            ),
        ];
        for (i, (a, v)) in lines.iter().enumerate() {
            let r = u32::try_from(i + 2)?;
            // xlsxwriter writes "" as a blank (with its format)
            if a.is_empty() {
                ws.write_blank(r, 0, &bold)?;
            } else {
                ws.write_string_with_format(r, 0, *a, &bold)?;
            }
            if v.as_str() != Some("") {
                put(ws, r, 1, v, None)?;
            }
        }
        let r0 = lines.len() + 4;
        ws.write_string_with_format(u32::try_from(r0 - 1)?, 0, "Brand-Categories", &bold)?;
        let shdr = [
            "Brand",
            "Category",
            "Listings",
            "Package (kg, cm)",
            "Commission % (low - high)",
            "CLF Rs (low - high)",
            "Fixed Fee Rs",
            "Prices checked",
            "Formula = Flipkart",
            "%",
        ];
        text_row(ws, u32::try_from(r0)?, 0, &shdr, &head)?;
        for (i, k) in keys.iter().enumerate() {
            let r = u32::try_from(r0 + 1 + i)?;
            let rows_k = by_key.get(k.as_str()).cloned().unwrap_or_default();
            let cm: Vec<f64> = rows_k.iter().map(|p| num(p, "Commission %")).collect();
            let cl: Vec<i64> = rows_k.iter().filter_map(|p| p.get("CLF").and_then(py::int)).collect();
            let mut fx: Vec<f64> = rows_k
                .iter()
                .map(|p| num(p, "Fixed fee") + num(p, "Collection fee") + num(p, "Shipping fee"))
                .collect();
            fx.sort_by(f64::total_cmp);
            fx.dedup();
            let (cnt, ok) = check(k);
            let profile = k.rsplit_once('|').map_or("", |x| x.1);
            let lo = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            put_row(
                ws,
                r,
                0,
                &[
                    field(k, "brand"),
                    Value::from(format!("{} / {profile}", s(Some(&field(k, "category"))))),
                    field(k, "listings"),
                    field(k, "package"),
                    Value::from(format!("{} - {}", pct0(lo(&cm)), pct0(hi(&cm)))),
                    Value::from(format!(
                        "{} - {}",
                        cl.iter().min().copied().unwrap_or_default(),
                        cl.iter().max().copied().unwrap_or_default()
                    )),
                    Value::from(fx.iter().map(|v| g6(*v)).collect::<Vec<_>>().join(" / ")),
                    Value::from(cnt),
                    Value::from(ok),
                ],
                None,
            )?;
            formula(
                ws,
                r,
                9,
                &format!("=IF(H{}=0,\"\",I{}/H{})", r + 1, r + 1, r + 1),
                Some(&pct),
                None,
            )?;
        }
        widths(ws, 0, 0, 30.0)?;
        widths(ws, 1, 1, 22.0)?;
        widths(ws, 2, 9, 16.0)?;
        ws.set_active(true);
    }
    for ws in sheets {
        wb.push_worksheet(ws);
    }
    wb.push_worksheet(quotes_ws);
    wb.save(out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_g() {
        assert_eq!(col(0), "A");
        assert_eq!(col(25), "Z");
        assert_eq!(col(26), "AA");
        assert_eq!(col(2901), "DGP");
        assert_eq!(col(3001), "DKL");
        assert_eq!(g6(10.0), "10");
        assert_eq!(g6(23.6), "23.6");
        assert_eq!(g6(0.1 + 0.2), "0.3");
        assert_eq!(g6(1234567.0), "1.23457e+06");
        assert_eq!(g6(0.00001), "1e-05");
        assert_eq!(pct0(0.035), "4%");
        assert_eq!(pct0(0.14), "14%");
    }

    /// The workbook from the golden run's bundle (prices 100 to 600, its rate cards as its stub gives them), against
    /// the workbook the Python run wrote: every sheet the same cell by cell (values, formulas, styles, widths, pane,
    /// filter).
    #[test]
    fn workbook_as_python_writes_it() {
        use ultron_workings::xlsx_look::{Depth, Look, compare_sheet};
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden");
        let b: Value = serde_json::from_str(&std::fs::read_to_string(root.join("flipkart_calc.json")).expect("golden"))
            .expect("json");
        let calc = &b["calc"];
        let out = crate::flipkart_calc::rebuild(calc).expect("rebuild");
        let product = |lid: &Value| {
            calc["listings"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|x| x["listing_id"] == *lid)
                .map(|x| s(Some(&x["product_id"])))
                .unwrap_or_default()
        };
        // the golden stub's rate card: one commission slab, none for an FSN ending in 1
        let mut rate_cards = Vec::new();
        let mut payouts: HashMap<String, BTreeMap<i64, i64>> = HashMap::new();
        for pair in calc["samples"].as_array().expect("samples") {
            let key = pair[0].as_str().expect("key").to_string();
            if !out.info.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let quotes = calc["quotes"]
                .as_array()
                .expect("quotes")
                .iter()
                .find(|q| q[0] == pair[0])
                .expect("quotes");
            payouts.insert(
                key.clone(),
                quotes[1]
                    .as_array()
                    .expect("rows")
                    .iter()
                    .map(|r| (r[0].as_i64().expect("sp"), r[7].as_i64().expect("payout")))
                    .collect(),
            );
            if product(&pair[1]).ends_with('1') {
                continue;
            }
            rate_cards.push(
                [
                    ("Key", Value::from(key)),
                    ("Fee", Value::from("Commission")),
                    ("Price from", Value::from(0)),
                    ("Price to", Value::from(99999)),
                    ("Rate / fee", Value::from(14)),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
            );
        }
        let started = chrono::NaiveDate::from_ymd_opt(2026, 12, 14)
            .and_then(|d| d.and_hms_opt(7, 0, 12))
            .expect("time");
        let dir = tempfile::tempdir().expect("tmp");
        let mine = dir.path().join("rust.xlsx");
        write(
            &mine,
            &Book {
                started,
                high: 600,
                tier: calc["tier"].as_str().expect("tier"),
                params: &out.params,
                rate_cards: &rate_cards,
                checks: &out.checks,
                tp_rows: &out.tp_rows,
                sp_rows: &out.sp_rows,
                info: &out.info,
                payouts: &payouts,
            },
        )
        .expect("write");
        let spec: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("flipkart_calc_book.json")).expect("python book"))
                .expect("json");
        let theirs = dir.path().join("python");
        ultron_workings::ajio_engine::write_fixture(&spec, &theirs).expect("unpack");
        let py = Look::read(&theirs.join("Flipkart Calculator.xlsx")).expect("python book");
        let rs = Look::read(&mine).expect("rust book");
        assert_eq!(
            py.sheets.iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
            rs.sheets.iter().map(|x| x.name.clone()).collect::<Vec<_>>()
        );
        let mut report = ultron_workings::shadow_kit::Report::new("flipkart-calc book");
        for ps in &py.sheets {
            let mine = rs.sheet(&ps.name).expect("sheet");
            let same = compare_sheet(&mut report, &ps.name, (&py, ps), (&rs, mine), Depth::Full);
            assert!(
                same,
                "{}: {}",
                ps.name,
                serde_json::to_string(&report).unwrap_or_default()
            );
        }
    }
}
