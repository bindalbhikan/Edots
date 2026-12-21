//! Business report (Python `src/edots/workings/business_report/pipeline.py`): per portal the payment reconciliation
//! (`payment_recon/recon.py`, `report.py`) and the simple P&L (`business_report/pnl.py`), both from the report's own
//! order lines. The bundle holds one `recon` and one `pnl` entry per portal run: the lines the rules read, the SPF
//! master's return results, the costs, and what Python answered. Workbooks and Drive are not part of the shadow.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context, Result};
use chrono::{Datelike, Duration, NaiveDate};
use ops_core::telegram::esc;
use ops_workings::ajio_tat::bundle::{Bundle, text};
use serde_json::{Map, Value, json};

use crate::compare::{Report, table_grid};
use crate::py::{commas, commas_f0, date, num, polars_round};

const TOLERANCE: f64 = 1.0;
const NOT_DISPATCHED_DAYS: i64 = 7;
const RETURN_BACK_DAYS: i64 = 45;
const AJIO_TDS: f64 = 0.001;
const GST_ON_FEES: f64 = 0.18;
const NOT_KNOWN: [&str; 3] = ["As per monthly file", "As per OMSGuru", "No Payment Report"];
const DELIVERED: &str = "Delivered";
const RETURN: &str = "Customer Return";
const RTO: &str = "RTO";
const CANCELLED: &str = "Cancelled";
const TRANSIT: &str = "In Transit";
const PARTLY: f64 = 0.90;
const NO_STYLE: &str = "(NOT IN THE SKU MASTER)";

type Row = BTreeMap<String, Value>;

/// A recorded table as rows of column -> cell; a column the table lacks reads as null (Python's `pl.lit(None)`).
fn rows(v: &Value) -> Vec<Row> {
    let cols: Vec<String> = v
        .get("columns")
        .and_then(Value::as_array)
        .map(|c| c.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
        .unwrap_or_default();
    v.get("rows")
        .and_then(Value::as_array)
        .map(|rs| {
            rs.iter()
                .map(|r| {
                    let r = r.as_array().cloned().unwrap_or_default();
                    cols.iter()
                        .cloned()
                        .zip(r.into_iter().chain(std::iter::repeat(Value::Null)))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn cell<'a>(r: &'a Row, name: &str) -> &'a Value {
    r.get(name).unwrap_or(&Value::Null)
}

fn f(r: &Row, name: &str) -> Option<f64> {
    num(cell(r, name))
}

fn s(r: &Row, name: &str) -> Option<String> {
    text(cell(r, name))
}

fn day(r: &Row, name: &str) -> Option<NaiveDate> {
    date(cell(r, name))
}

/// The sum of the fees' sizes, a missing one 0 (`_abs0`); a NaN stays NaN.
fn abs0(r: &Row, names: &[&str]) -> f64 {
    names.iter().map(|n| f(r, n).map_or(0.0, f64::abs)).sum()
}

/// Polars' `<` on floats: NaN is above every number.
fn lt(a: f64, b: f64) -> bool {
    if a.is_nan() {
        false
    } else if b.is_nan() {
        true
    } else {
        a < b
    }
}

/// Polars' order of floats (NaN last), for sorts.
fn order(a: f64, b: f64) -> Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

fn opt(x: Option<f64>) -> Value {
    x.map_or(Value::Null, num_value)
}

fn num_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or_else(|| Value::String(py_float(x)), Value::Number)
}

/// A NaN / inf as the shadow encoder writes it.
fn py_float(x: f64) -> String {
    if x.is_nan() {
        "nan".into()
    } else if x > 0.0 {
        "inf".into()
    } else {
        "-inf".into()
    }
}

fn ymd(d: NaiveDate) -> Value {
    Value::String(d.format("%Y-%m-%d").to_string())
}

/// Months as "Jul-26, Aug-26".
fn month_text(ms: &[NaiveDate]) -> String {
    ms.iter()
        .map(|m| m.format("%b-%y").to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------------------------------------------
// payment reconciliation

/// One order line in the same terms for every portal (`recon.money`).
#[derive(Debug, Clone)]
struct Line {
    order_date: Option<NaiveDate>,
    month: Option<NaiveDate>,
    status: Option<String>,
    qty: f64,
    account: Option<String>,
    order_id: Option<String>,
    sku: Option<String>,
    sale: Option<f64>,
    should_delivered: Option<f64>,
    return_fees: f64,
    received: Option<f64>,
    taken_back: f64,
    event: Option<NaiveDate>,
    pay: Option<NaiveDate>,
    not_dispatched: bool,
    back: Option<bool>,
    covered: bool,
    coupon: Option<f64>,
    known: bool,
}

fn is(status: Option<&String>, want: &str) -> bool {
    status.is_some_and(|x| x == want)
}

fn money(portal: &str, raw: &[Row], back: Option<&HashMap<String, String>>) -> Result<Vec<Line>> {
    let look = |key: Option<String>| -> Option<String> { key.and_then(|k| back.and_then(|b| b.get(&k).cloned())) };
    let mut out = Vec::with_capacity(raw.len());
    for r in raw {
        let status = s(r, "FINAL STATUS");
        let transit = is(status.as_ref(), TRANSIT);
        let known = !s(r, "PAYMENT STATUS").is_some_and(|p| NOT_KNOWN.contains(&p.as_str()));
        let mut line = Line {
            order_date: day(r, "ORDER DATE"),
            month: day(r, "ORDER MONTH"),
            status: status.clone(),
            qty: f(r, "QTY").unwrap_or(1.0),
            account: None,
            order_id: None,
            sku: None,
            sale: None,
            should_delivered: None,
            return_fees: 0.0,
            received: None,
            taken_back: 0.0,
            event: None,
            pay: None,
            not_dispatched: false,
            back: None,
            covered: false,
            coupon: None,
            known,
        };
        match portal {
            "MYNTRA" => {
                let fees = abs0(r, &["COMMISSION", "FWD LOGISTICS", "TCS + TDS", "OTHER FWD CHARGES"]);
                let back_of = look(s(r, "ORDER LINE ID"));
                let nod = f(r, "SPF / NOD AMT").unwrap_or(0.0);
                let portal_status = s(r, "PORTAL ORDER STATUS");
                line.account = s(r, "ACCOUNT");
                line.order_id = s(r, "STORE ORDER ID");
                line.sku = s(r, "SELLER SKU CODE");
                line.sale = f(r, "SALE PRICE (FINAL AMOUNT)");
                // Myntra settles on what the customer paid; the gap to the final amount is a coupon, not short
                let paid_by_customer = f(r, "CUSTOMER PAID");
                let base = paid_by_customer.or(line.sale);
                line.should_delivered = f(r, "FWD SETTLED AMT").and_then(|_| base.map(|v| v - fees));
                line.coupon = line.sale.zip(paid_by_customer).map(|(a, b)| a - b);
                line.return_fees = fees + abs0(r, &["RETURN LOGISTICS FEE"]);
                line.received = f(r, "NET SETTLEMENT");
                line.taken_back = f(r, "REVERSE SETTLED AMT").unwrap_or(0.0).min(0.0);
                line.event = day(r, "RETURN CREATED DATE").or_else(|| day(r, "RTO DATE"));
                line.pay = day(r, "FWD PAYMENT DATE").max(day(r, "REVERSE PAYMENT DATE"));
                line.not_dispatched = transit && portal_status.is_some_and(|p| p == "Packed" || p == "WP");
                line.back = match back_of.as_deref() {
                    Some("Return Received") => Some(true),
                    Some("" | "Payment Received") => Some(false),
                    _ => None,
                };
                line.covered = lt(0.0, nod) || matches!(back_of.as_deref(), Some("SPF Paid" | "SPF Accepted"));
            }
            "FLIPKART" => {
                let received = f(r, "NET SETTLEMENT");
                let refund = f(r, "REFUND").unwrap_or(0.0).min(0.0);
                let reverse = abs0(r, &["REVERSE SHIPPING FEE"]);
                let oms = s(r, "OMS STATUS").unwrap_or_default().to_uppercase();
                line.order_id = s(r, "ORDER ID");
                line.sku = s(r, "SKU");
                line.sale = f(r, "SALE VALUE");
                line.should_delivered = received.map(|x| x - refund + reverse);
                // the marketplace fee holds the reverse shipping fee; 18 % GST on it comes on top
                line.return_fees = abs0(r, &["MARKETPLACE FEE"]) * (1.0 + GST_ON_FEES) + abs0(r, &["TCS", "TDS"]);
                line.received = received;
                line.taken_back = refund;
                line.event = day(r, "RETURN DATE");
                line.pay = day(r, "PAYMENT DATE");
                line.not_dispatched = transit && s(r, "DISPATCHED DATE").is_none();
                line.back = oms.contains("RECEIVED").then_some(true);
            }
            "AJIO" => {
                let (paid, credit) = (f(r, "INVOICE PAID"), f(r, "CREDIT NOTE DEBIT"));
                let value = f(r, "INVOICE VALUE").filter(|v| lt(0.0, *v));
                let oms = s(r, "OMS STATUS").unwrap_or_default().to_uppercase();
                let key = match (s(r, "CUST ORDER NO"), s(r, "SELLER SKU")) {
                    (Some(o), Some(k)) => Some(format!("{}|{}", o.trim(), k.trim())),
                    _ => None,
                };
                let back_of = look(key);
                line.order_id = s(r, "CUST ORDER NO");
                line.sku = s(r, "SELLER SKU");
                line.sale = f(r, "SALE VALUE");
                line.should_delivered = value.map(|v| v * (1.0 - AJIO_TDS));
                line.return_fees = value.map_or(0.0, |v| v * AJIO_TDS);
                line.received =
                    (paid.is_some() || credit.is_some()).then(|| paid.unwrap_or(0.0) + credit.unwrap_or(0.0));
                line.taken_back = credit.unwrap_or(0.0).min(0.0);
                line.event = day(r, "RETURN CREATED DATE");
                line.pay = day(r, "PAYMENT DATE");
                line.not_dispatched = transit && s(r, "SHIPMENT DATE").is_none();
                line.back = if oms.contains("RECEIVED") || back_of.as_deref() == Some("Return Received") {
                    Some(true)
                } else if matches!(back_of.as_deref(), Some("" | "Claim Raised")) {
                    Some(false)
                } else {
                    None
                };
                line.covered = back_of.as_deref() == Some("Claim Raised");
                // Delivered by the RTV report, the money taken back by credit note, and a return shows elsewhere
                let sign = oms.contains("RETURN") || line.event.is_some();
                if is(status.as_ref(), DELIVERED) && lt(line.taken_back, -TOLERANCE) && sign {
                    line.status = Some(if oms.contains("CANCEL") { RTO } else { RETURN }.into());
                }
            }
            other => anyhow::bail!("no payment reconciliation for {other}"),
        }
        // Myntra / Flipkart: Delivered by the month-end status, the money taken back later: a late return
        if portal != "AJIO" && is(line.status.as_ref(), DELIVERED) && lt(line.taken_back, -TOLERANCE) {
            line.status = Some(RETURN.into());
        }
        out.push(line);
    }
    Ok(out)
}

/// A known line with what the rules made of it.
struct Checked {
    line: Line,
    should: Option<f64>,
    due: bool,
    problem: Option<String>,
    difference: Option<f64>,
    days: Option<i64>,
}

struct Recon {
    lines: Vec<Checked>,
    left_out: usize,
    left_out_months: Vec<NaiveDate>,
    no_value: usize,
    coupon: f64,
}

fn todo(problem: Option<&str>) -> &'static str {
    match problem {
        Some("Not paid") => "Ask portal for payment",
        Some(
            "Payment taken back"
            | "Short paid"
            | "Charged more than return fee"
            | "Charged more than RTO fee"
            | "Charged on cancelled order",
        ) => "Raise payment ticket",
        Some("Debited, item not received") => "Raise SPF claim",
        _ => "Dispatch or cancel",
    }
}

fn reconcile(all: Vec<Line>, today: NaiveDate, due_days: i64) -> Recon {
    let (known, unknown): (Vec<Line>, Vec<Line>) = all.into_iter().partition(|l| l.known);
    let paid_to = known.iter().filter_map(|l| l.pay).max();
    let as_of = paid_to.map(|p| p.min(today));
    let cutoff = as_of.map(|a| a - Duration::days(due_days));
    let dispatch_by = today - Duration::days(NOT_DISPATCHED_DAYS);
    let back_by = today - Duration::days(RETURN_BACK_DAYS);
    let mut lines = Vec::with_capacity(known.len());
    let mut no_value = 0;
    let mut coupon = 0.0;
    for l in known {
        let st = l.status.as_ref();
        let ret = is(st, RETURN) || is(st, RTO);
        let should = if is(st, DELIVERED) {
            l.should_delivered
        } else if ret {
            Some(-l.return_fees)
        } else if is(st, CANCELLED) {
            Some(0.0)
        } else {
            None
        }
        .map(|v| polars_round(v, 2));
        // None: the order date is not known (Polars null): the "not due" step is passed over, as in Python
        let due: Option<bool> = match cutoff {
            None => Some(false),
            Some(c) => l.order_date.map(|d| d <= c),
        };
        let got = l.received.unwrap_or(0.0);
        let short = |sg: Option<f64>| sg.is_some_and(|sg| lt(got, sg - TOLERANCE));
        let problem = if l.not_dispatched && l.order_date.is_some_and(|d| d <= dispatch_by) {
            Some(format!("Not dispatched in {NOT_DISPATCHED_DAYS} days"))
        } else if due == Some(false) {
            None
        } else if is(st, DELIVERED) && l.received.is_none() {
            Some("Not paid".into())
        } else if is(st, DELIVERED) && lt(l.taken_back, -TOLERANCE) {
            Some("Payment taken back".into())
        } else if is(st, DELIVERED) && short(should) {
            Some("Short paid".into())
        } else if is(st, RETURN) && short(should) {
            Some("Charged more than return fee".into())
        } else if is(st, RTO) && short(should) {
            Some("Charged more than RTO fee".into())
        } else if ret
            && lt(l.taken_back, -TOLERANCE)
            && l.back == Some(false)
            && !l.covered
            && l.event.is_some_and(|e| e <= back_by)
        {
            Some("Debited, item not received".into())
        } else if is(st, CANCELLED) && lt(got, -TOLERANCE) {
            Some("Charged on cancelled order".into())
        } else {
            None
        };
        let due = due.unwrap_or(false);
        if due && is(st, DELIVERED) && l.received.is_some() && should.is_none() {
            no_value += 1;
        }
        if due && is(st, DELIVERED) {
            coupon += l.coupon.unwrap_or(0.0);
        }
        lines.push(Checked {
            difference: should.map(|sg| polars_round(got - sg, 2)),
            days: l.order_date.map(|d| (today - d).num_days()),
            line: l,
            should,
            due,
            problem,
        });
    }
    let months: BTreeSet<NaiveDate> = unknown.iter().filter_map(|l| l.month).collect();
    Recon {
        lines,
        left_out: unknown.len(),
        left_out_months: months.into_iter().collect(),
        no_value,
        coupon: polars_round(coupon, 2),
    }
}

const SUMMARY_COLS: [&str; 11] = [
    "ORDER MONTH",
    "ORDERS",
    "DELIVERED",
    "RETURN + RTO",
    "CANCELLED",
    "NOT DISPATCHED",
    "SHOULD GET",
    "RECEIVED",
    "DIFFERENCE",
    "PROBLEM ORDERS",
    "NOT DUE YET",
];

/// One row per order month and TOTAL (`recon.summary`), as a recorded table.
fn summary(rec: &Recon) -> Value {
    let mut by: BTreeMap<NaiveDate, [f64; 10]> = BTreeMap::new();
    for c in &rec.lines {
        let Some(m) = c.line.month else { continue };
        let a = by.entry(m).or_insert([0.0; 10]);
        let (q, st) = (c.line.qty, c.line.status.as_ref());
        let known = c.due && c.should.is_some();
        a[0] += q;
        if is(st, DELIVERED) {
            a[1] += q;
        }
        if is(st, RETURN) || is(st, RTO) {
            a[2] += q;
        }
        if is(st, CANCELLED) {
            a[3] += q;
        }
        if c.line.not_dispatched {
            a[4] += q;
        }
        if known {
            a[5] += c.should.unwrap_or(0.0);
            a[6] += c.line.received.unwrap_or(0.0);
            a[7] += c.difference.unwrap_or(0.0);
        }
        if c.problem.is_some() {
            a[8] += 1.0;
        }
        if !c.due {
            a[9] += q;
        }
    }
    let mut out: Vec<Value> = Vec::new();
    let mut total = [0.0; 10];
    for (m, mut a) in by {
        for x in &mut a[5..8] {
            *x = polars_round(*x, 2);
        }
        for (t, x) in total.iter_mut().zip(a) {
            *t += x;
        }
        out.push(summary_row(ymd(m), &a));
    }
    if !out.is_empty() {
        out.push(summary_row(Value::String("TOTAL".into()), &total));
    }
    json!({"columns": SUMMARY_COLS, "rows": out})
}

fn summary_row(month: Value, a: &[f64; 10]) -> Value {
    let mut row = vec![month];
    row.extend(a.iter().map(|x| num_value(*x)));
    Value::Array(row)
}

/// The problem lines (`recon.problem_list`) with their columns, rows in a fixed order for the compare (Python's
/// sort by order date and order id leaves ties in any order).
fn problems(portal: &str, rec: &Recon) -> Value {
    let mut cols = vec!["ORDER DATE"];
    if portal == "MYNTRA" {
        cols.push("ACCOUNT");
    }
    cols.extend([
        "ORDER ID",
        "SKU",
        "STATUS",
        "SALE VALUE",
        "SHOULD GET",
        "RECEIVED",
        "DIFFERENCE",
        "PROBLEM",
        "WHAT TO DO",
        "DAYS",
    ]);
    let rows: Vec<Value> = rec
        .lines
        .iter()
        .filter(|c| c.problem.is_some())
        .map(|c| {
            let l = &c.line;
            let txt = |x: &Option<String>| x.clone().map_or(Value::Null, Value::String);
            let mut row = vec![l.order_date.map_or(Value::Null, ymd)];
            if portal == "MYNTRA" {
                row.push(txt(&l.account));
            }
            row.extend([
                txt(&l.order_id),
                txt(&l.sku),
                txt(&l.status),
                opt(l.sale),
                opt(c.should),
                opt(l.received),
                opt(c.difference),
                txt(&c.problem),
                Value::String(todo(c.problem.as_deref()).into()),
                c.days.map_or(Value::Null, Value::from),
            ]);
            Value::Array(row)
        })
        .collect();
    canonical(&json!({"columns": cols, "rows": rows}))
}

/// A recorded table with its rows sorted on every cell's text (numbers to the cent), so two runs line up.
fn canonical(t: &Value) -> Value {
    let mut t = t.clone();
    if let Some(Value::Array(rows)) = t.get_mut("rows") {
        let key = |r: &Value| -> Vec<String> {
            r.as_array()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|v| match v {
                            Value::Null => "\u{10FFFF}".to_string(),
                            Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |x| format!("{x:020.2}")),
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        rows.sort_by_key(key);
    }
    t
}

/// The Telegram line of the portal (`report.make`).
fn recon_text(portal: &str, rec: &Recon, back_read: bool) -> String {
    let probs: Vec<&Checked> = rec.lines.iter().filter(|c| c.problem.is_some()).collect();
    let short: f64 = probs.iter().filter_map(|c| c.difference).filter(|d| lt(*d, 0.0)).sum();
    let mut text = format!(
        "💰 <b>{portal}</b> payment recon: {} problem orders",
        commas(i64::try_from(probs.len()).unwrap_or(i64::MAX))
    );
    if short != 0.0 {
        text += &format!(", ₹{} short", commas_f0(-short));
    }
    let mut notes = Vec::new();
    if rec.left_out > 0 {
        notes.push(format!(
            "{} lines left out, payment not known ({})",
            commas(i64::try_from(rec.left_out).unwrap_or(i64::MAX)),
            month_text(&rec.left_out_months)
        ));
    }
    if lt(TOLERANCE, rec.coupon) {
        notes.push(format!(
            "₹{} of coupons / offers (final amount less what customers paid): not short",
            commas_f0(rec.coupon)
        ));
    }
    if rec.no_value > 0 {
        notes.push(format!(
            "{} delivered lines have no value to check the payment against (AJIO: no invoice value)",
            commas(i64::try_from(rec.no_value).unwrap_or(i64::MAX))
        ));
    }
    if (portal == "MYNTRA" || portal == "AJIO") && !back_read {
        notes.push("SPF master not read: item-not-received check skipped".into());
    }
    if !notes.is_empty() {
        text += &format!(" ⚠️ {}", esc(&notes.join("; ")));
    }
    text
}

fn compare_recon(r: &mut Report, i: usize, e: &Value) -> Result<()> {
    let portal = e
        .get("portal")
        .and_then(Value::as_str)
        .context("recon without portal")?;
    let today = e.get("today").and_then(date).context("recon without today")?;
    let due_days = e
        .get("due_days")
        .and_then(Value::as_i64)
        .context("recon without due_days")?;
    let back: Option<HashMap<String, String>> = e.get("back").and_then(Value::as_object).map(|m| {
        m.iter()
            .map(|(k, v)| (k.clone(), text(v).unwrap_or_default()))
            .collect()
    });
    let raw = rows(e.get("raw").context("recon without raw")?);
    let rec = reconcile(money(portal, &raw, back.as_ref())?, today, due_days);
    let name = |what: &str| format!("{portal} #{} recon {what}", i + 1);
    r.grid(
        &name("summary"),
        &table_grid(e.get("summary").unwrap_or(&Value::Null), &["ORDER MONTH"]),
        &table_grid(&summary(&rec), &["ORDER MONTH"]),
    );
    let keys = ["ORDER DATE", "ORDER ID", "SKU"];
    r.grid(
        &name("problem list"),
        &table_grid(&canonical(e.get("problems").unwrap_or(&Value::Null)), &keys),
        &table_grid(&problems(portal, &rec), &keys),
    );
    let months: Vec<Value> = rec.left_out_months.iter().map(|m| ymd(*m)).collect();
    r.value(
        &name("left out"),
        &json!({"left_out": e.get("left_out"), "months": e.get("left_out_months"), "no_value": e.get("no_value")}),
        &json!({"left_out": rec.left_out, "months": months, "no_value": rec.no_value}),
    );
    r.text(
        &name("Telegram line"),
        e.get("text").and_then(Value::as_str).unwrap_or_default(),
        &recon_text(portal, &rec, back.is_some()),
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// P&L

struct PnlLine {
    m: NaiveDate,
    style: String,
    qty: f64,
    value: Option<f64>,
    net: bool,
    recv: Option<f64>,
    paid: Option<bool>,
    sold: Option<bool>,
    cost: Option<f64>,
}

/// A cell as the P&L's style text: upper case, no edge spaces, empty when none (`pnl._style`).
fn style_text(v: &Value) -> String {
    text(v).unwrap_or_default().trim().to_uppercase()
}

/// A number for a sum: no number, NaN or empty is 0 (`workbook.num`).
fn num0(v: &Value) -> f64 {
    num(v).filter(|x| !x.is_nan()).unwrap_or(0.0)
}

fn pnl_lines(e: &Value, costs: &HashMap<String, f64>) -> Result<Vec<PnlLine>> {
    let raw = rows(e.get("raw").context("pnl without raw")?);
    let value = e.get("value").and_then(Value::as_str);
    let settle = e.get("settle").and_then(Value::as_str);
    let recv_all = e.get("recv_all").and_then(Value::as_bool).unwrap_or(false);
    let mut out = Vec::new();
    for r in &raw {
        let Some(m) = day(r, "ORDER MONTH") else { continue };
        let status = s(r, "FINAL STATUS");
        let received: Option<bool> = if recv_all {
            Some(true)
        } else {
            status.as_ref().map(|x| x == DELIVERED || x == RETURN)
        };
        let sku = style_text(cell(r, "FINAL MY SKU"));
        let my = style_text(cell(r, "MY SKU"));
        let style = if sku.is_empty() {
            my.rfind('-').map_or_else(|| my.clone(), |i| my[..i].to_string())
        } else {
            sku
        };
        let settle_cell = settle.map(|c| cell(r, c));
        let settled = settle_cell.and_then(num).filter(|x| !x.is_nan());
        let present = settled.is_some();
        // is the month's money in? Only lines that must settle: a delivered line once settled, a customer return once
        // nothing of its sale is left with us (no settlement, or at most 1 rupee); the rest never decide it
        let sold = status.as_ref().map(|x| x == DELIVERED || x == RETURN);
        out.push(PnlLine {
            m,
            qty: num0(cell(r, "QTY")),
            value: value.map(|c| num0(cell(r, c))),
            net: is(status.as_ref(), DELIVERED),
            recv: settle_cell.map(|v| if received == Some(true) { num0(v) } else { 0.0 }),
            paid: if is(status.as_ref(), DELIVERED) {
                Some(present)
            } else {
                Some(settle.is_some() && settled.is_none_or(|x| !lt(1.0, x)))
            },
            sold,
            cost: costs.get(&style).or_else(|| costs.get(&my)).copied(),
            style,
        });
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Figures {
    gross: Option<f64>,
    net: Option<f64>,
    recv: Option<f64>,
    cost: Option<f64>,
}

impl Figures {
    fn json(&self, m: Option<NaiveDate>) -> Value {
        let sub = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| a - b);
        let profit = sub(self.recv, self.cost);
        let pct = match (profit, self.net) {
            (Some(p), Some(n)) if n != 0.0 => Some(p / n),
            _ => None,
        };
        // rupees to the paisa, as the Python sheet writes them
        let r2 = |x: Option<f64>| opt(x.map(|v| polars_round(v, 2)));
        json!({"M": m.map_or(Value::Null, ymd), "GROSS SALE": r2(self.gross),
               "LESS RETURNS": r2(sub(self.net, self.gross)), "NET SALE": r2(self.net),
               "LESS PORTAL CHARGES": r2(sub(self.recv, self.net)), "NET RECEIVED": r2(self.recv),
               "LESS PRODUCT COST": r2(self.cost.map(|c| -c)), "GROSS PROFIT": r2(profit),
               "GROSS PROFIT %": opt(pct)})
    }
}

fn fy(m: NaiveDate) -> i32 {
    if m.month() >= 4 { m.year() } else { m.year() - 1 }
}

fn fy_label(year: i32, months: &[NaiveDate]) -> String {
    let (first, last) = (months.iter().min().copied(), months.iter().max().copied());
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let full =
        Some(first) == NaiveDate::from_ymd_opt(year, 4, 1) && Some(last) == NaiveDate::from_ymd_opt(year + 1, 3, 1);
    let span = if full {
        String::new()
    } else {
        format!(" ({} TO {})", first.format("%b-%y"), last.format("%b-%y")).to_uppercase()
    };
    format!("TOTAL FY {year}-{:02}{span}", (year + 1).rem_euclid(100))
}

#[derive(Default)]
struct Agg {
    gross: f64,
    net: f64,
    recv: f64,
    units: f64,
    cost: f64,
    nocost: f64,
    paid: (f64, f64),
}

fn add(a: &mut Agg, l: &PnlLine) {
    a.gross += l.value.unwrap_or(0.0);
    a.recv += l.recv.unwrap_or(0.0);
    if l.net {
        a.net += l.value.unwrap_or(0.0);
        a.units += l.qty;
        match l.cost {
            Some(c) => a.cost += c * l.qty,
            None => a.nocost += l.qty,
        }
    }
    if l.sold == Some(true)
        && let Some(p) = l.paid
    {
        a.paid.0 += if p { 1.0 } else { 0.0 };
        a.paid.1 += 1.0;
    }
}

fn months_of(e: &Value, key: &str) -> BTreeSet<NaiveDate> {
    e.get("unknown")
        .and_then(|u| u.get(key))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(date).collect())
        .unwrap_or_default()
}

fn compare_pnl(r: &mut Report, i: usize, e: &Value) -> Result<()> {
    let portal = e.get("portal").and_then(Value::as_str).context("pnl without portal")?;
    let costs: HashMap<String, f64> = e
        .get("costs")
        .and_then(Value::as_object)
        .map(|m| m.iter().filter_map(|(k, v)| num(v).map(|x| (k.clone(), x))).collect())
        .unwrap_or_default();
    let df = pnl_lines(e, &costs)?;
    let no_value = e.get("value").is_none_or(Value::is_null);
    let has_settle = !e.get("settle").is_none_or(Value::is_null);
    let gross_x: BTreeSet<NaiveDate> = months_of(e, "gv").union(&months_of(e, "gq")).copied().collect();
    let net_x: BTreeSet<NaiveDate> = months_of(e, "nv").union(&months_of(e, "nq")).copied().collect();
    let recv_x = months_of(e, "recv");

    let mut by: BTreeMap<NaiveDate, Agg> = BTreeMap::new();
    for l in &df {
        add(by.entry(l.m).or_default(), l);
    }
    let mut why: BTreeMap<&str, Vec<NaiveDate>> = ["sale", "payment", "part", "cost"].map(|k| (k, Vec::new())).into();
    let mut months: Vec<(NaiveDate, Figures)> = Vec::new();
    for (m, a) in &by {
        let m = *m;
        let gross = (!no_value && !gross_x.contains(&m)).then_some(a.gross);
        let net = (!no_value && !net_x.contains(&m)).then_some(a.net);
        if net.is_none() || gross.is_none() {
            why.entry("sale").or_default().push(m);
        }
        let paid = if a.paid.1 > 0.0 { a.paid.0 / a.paid.1 } else { 0.0 };
        let recv = if !has_settle || recv_x.contains(&m) {
            why.entry("payment").or_default().push(m);
            None
        } else if lt(paid, PARTLY) {
            why.entry("part").or_default().push(m);
            None
        } else {
            Some(a.recv)
        };
        let cost = if a.nocost != 0.0 || net_x.contains(&m) {
            if a.nocost != 0.0 {
                why.entry("cost").or_default().push(m);
            }
            None
        } else {
            Some(a.cost)
        };
        months.push((m, Figures { gross, net, recv, cost }));
    }

    // a year's total: "-" where any of its months is "-"
    let mut years = Vec::new();
    let fys: BTreeSet<i32> = months.iter().map(|(m, _)| fy(*m)).collect();
    for y in fys {
        let group: Vec<&(NaiveDate, Figures)> = months.iter().filter(|(m, _)| fy(*m) == y).collect();
        let total = |pick: fn(&Figures) -> Option<f64>| -> Option<f64> {
            group.iter().map(|(_, x)| pick(x)).sum::<Option<f64>>()
        };
        let t = Figures {
            gross: total(|x| x.gross),
            net: total(|x| x.net),
            recv: total(|x| x.recv),
            cost: total(|x| x.cost),
        };
        let ms: Vec<NaiveDate> = group.iter().map(|(m, _)| *m).collect();
        years.push(json!([fy_label(y, &ms), t.json(None)]));
    }

    // the latest financial year by style, over its months whose sale and payment are known
    let (skus, sku_note) = match months.last() {
        None => (Vec::new(), String::new()),
        Some((last, _)) => {
            let year = fy(*last);
            let ok: Vec<NaiveDate> = months
                .iter()
                .filter(|(m, x)| fy(*m) == year && x.net.is_some() && x.recv.is_some())
                .map(|(m, _)| *m)
                .collect();
            let label = format!("FY {year}-{:02}", (year + 1).rem_euclid(100));
            if ok.is_empty() {
                (Vec::new(), format!("{label}: no month with its sale and payment known"))
            } else {
                let mut by: BTreeMap<String, Agg> = BTreeMap::new();
                for l in df.iter().filter(|l| ok.contains(&l.m)) {
                    let st = if l.style.is_empty() {
                        NO_STYLE.to_string()
                    } else {
                        l.style.clone()
                    };
                    add(by.entry(st).or_default(), l);
                }
                let mut list: Vec<(String, Agg)> = by.into_iter().collect();
                list.sort_by(|(s1, a), (s2, b)| order(b.net, a.net).then_with(|| s1.cmp(s2)));
                let out = list
                    .iter()
                    .map(|(st, a)| {
                        let fig = Figures {
                            gross: None,
                            net: Some(a.net),
                            recv: Some(a.recv),
                            cost: (a.nocost == 0.0).then_some(a.cost),
                        }
                        .json(None);
                        json!({"SKU": st, "NET QTY": num_value(a.units), "NET SALE": num_value(a.net),
                               "NET RECEIVED": num_value(a.recv), "LESS PRODUCT COST": fig["LESS PRODUCT COST"],
                               "GROSS PROFIT": fig["GROSS PROFIT"], "GROSS PROFIT %": fig["GROSS PROFIT %"]})
                    })
                    .collect();
                let mut names = ok.clone();
                names.sort();
                (
                    out,
                    format!("{label}, months with sale and payment known: {}", month_text(&names)),
                )
            }
        }
    };

    // styles sold without a cost, most units first
    let mut miss: BTreeMap<String, f64> = BTreeMap::new();
    for l in df.iter().filter(|l| l.net && l.cost.is_none()) {
        *miss.entry(l.style.clone()).or_default() += l.qty;
    }
    let mut miss: Vec<(String, f64)> = miss.into_iter().collect();
    miss.sort_by(|(s1, a), (s2, b)| order(*b, *a).then_with(|| s1.cmp(s2)));
    let missing: Vec<Value> = miss
        .into_iter()
        .take(50)
        .map(|(st, q)| json!([if st.is_empty() { NO_STYLE.to_string() } else { st }, num_value(q)]))
        .collect();

    let name = |what: &str| format!("{portal} #{} P&L {what}", i + 1);
    let month_rows: Vec<Value> = months.iter().map(|(m, x)| x.json(Some(*m))).collect();
    let why_json: Map<String, Value> = why
        .into_iter()
        .map(|(k, v)| (k.to_string(), Value::Array(v.into_iter().map(ymd).collect())))
        .collect();
    r.value(
        &name("months"),
        e.get("months").unwrap_or(&Value::Null),
        &Value::Array(month_rows),
    );
    r.value(
        &name("months left -"),
        e.get("why").unwrap_or(&Value::Null),
        &Value::Object(why_json),
    );
    r.value(
        &name("year totals"),
        e.get("years").unwrap_or(&Value::Null),
        &Value::Array(years),
    );
    r.value(
        &name("SKU wise"),
        &json!({"rows": e.get("skus"), "note": e.get("sku_note")}),
        &json!({"rows": skus, "note": sku_note}),
    );
    r.value(
        &name("styles without a cost"),
        e.get("missing").unwrap_or(&Value::Null),
        &Value::Array(missing),
    );
    Ok(())
}

/// Every portal's payment reconciliation and P&L the Python run recorded, rerun and compared.
pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("business-report");
    let list = |key: &str| b.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let (recons, pnls) = (list("recon"), list("pnl"));
    anyhow::ensure!(!recons.is_empty() || !pnls.is_empty(), "nothing recorded");
    for (i, e) in recons.iter().enumerate() {
        compare_recon(&mut r, i, e)?;
    }
    for (i, e) in pnls.iter().enumerate() {
        compare_pnl(&mut r, i, e)?;
    }
    Ok(r)
}
