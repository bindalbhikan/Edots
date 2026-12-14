//! Myntra monthly expense (Python `src/ultron/workings/myntra_expense/pipeline.py`): each account's invoices, debit
//! notes and credit notes of a month, their amounts from the PDF's Total line, the year's summary sheet and the
//! Telegram message. The portal reads, PDF merging and the workbook file stay in Python; the shadow gets the portal's
//! list and each PDF's text.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use chrono::{Datelike, Months, NaiveDate};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle, or_empty};
use crate::compare::Report;
use crate::pyfmt::{self, round, rupees, thousands_fixed};

/// documentType -> (DOCUMENT, sign in the expense), in the order the PDF lists them.
pub const DOCUMENTS: &[(&str, &str, f64)] = &[
    ("marketPlaceSellerInvoice", "INVOICE", 1.0),
    ("rvpSellerInvoice", "INVOICE", 1.0),
    ("marketPlaceSellerCommercialDN", "DEBIT NOTE", 1.0),
    ("marketPlaceSellerCreditNote", "CREDIT NOTE", -1.0),
];

type Doc = Map<String, Value>;

fn month_start(month: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").with_context(|| format!("month {month}"))
}

/// Python `months_of`: '' -> the month before today; '2026-11', a range '2026-04:2026-11' or a list.
pub fn months_of(spec: &str, today: NaiveDate) -> Result<Vec<String>> {
    if spec.is_empty() {
        let end = today.with_day(1).and_then(|d| d.pred_opt()).context("date")?;
        return Ok(vec![end.format("%Y-%m").to_string()]);
    }
    let mut out = vec![];
    for part in spec.split(',') {
        let part = part.trim();
        let (first, last) = part.split_once(':').unwrap_or((part, ""));
        let mut m = month_start(first)?;
        let stop = month_start(if last.is_empty() { first } else { last })?;
        while m <= stop {
            out.push(m.format("%Y-%m").to_string());
            m = m.checked_add_months(Months::new(1)).context("date")?;
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Python `pdf_amounts`: (taxable, GST, total) from the PDF's Total line, or None.
pub fn pdf_amounts(text: &str) -> Option<(f64, f64, f64)> {
    let at = text.rfind("\nTotal ")?;
    let part = text[at..].split("Amount in Words").next().unwrap_or_default();
    let re = Regex::new(r"Rs\s*(-?[\d,]+\.\d+)").ok()?;
    let nums: Vec<f64> = re
        .captures_iter(part)
        .filter_map(|c| c.get(1)?.as_str().replace(',', "").parse().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let (taxable, total) = (nums[1], nums[nums.len() - 1]);
    let gst = pyfmt::sum(nums[2..nums.len() - 1].iter().copied());
    if (taxable + gst - total).abs() > 0.05 {
        return None;
    }
    Some((round(taxable, 2), round(gst, 2), round(total, 2)))
}

fn document(kind: &str) -> Option<(&'static str, f64)> {
    DOCUMENTS.iter().find(|d| d.0 == kind).map(|d| (d.1, d.2))
}

fn s(v: Option<&Value>) -> String {
    v.and_then(bundle::text).unwrap_or_default()
}

fn opt(v: Option<f64>) -> Value {
    v.map_or(Value::Null, |x| json!(x))
}

/// Python `doc_row`.
fn doc_row(
    account: &str,
    month: &str,
    inv: &Value,
    pdf_name: &str,
    amounts: Option<(f64, f64, f64)>,
    checks: &mut Vec<String>,
) -> Result<Doc> {
    let kind = s(inv.get("documentType"));
    let (name, sign) = document(&kind).context("document type")?;
    let portal = round(inv.get("totalAmount").and_then(bundle::num).context("totalAmount")?, 2);
    let (taxable, gst, total) = match amounts {
        Some((t, g, total)) => (Some(t), Some(g), total),
        None => (None, None, portal),
    };
    let no = s(inv.get("invoiceNumber"));
    if amounts.is_some() && (total - portal).abs() > 0.05 {
        checks.push(format!(
            "{account} {no}: portal amount {}, PDF total {} (PDF used)",
            thousands_fixed(portal, 2),
            thousands_fixed(total, 2)
        ));
    }
    let signed = |v: Option<f64>| v.filter(|_| sign != 0.0).map(|x| round(x * sign, 2));
    let date = bundle::date(inv.get("invoiceDate").unwrap_or(&Value::Null)).context("invoiceDate")?;
    let mut d = Doc::new();
    for (k, v) in [
        ("ACCOUNT", json!(account)),
        ("MONTH", json!(month)),
        ("INVOICE DATE", json!(date.format("%Y-%m-%d").to_string())),
        ("INVOICE NO", inv.get("invoiceNumber").cloned().unwrap_or(Value::Null)),
        ("DOCUMENT", json!(name)),
        (
            "SERVICE",
            json!(or_empty(inv.get("serviceType").unwrap_or(&Value::Null))),
        ),
        (
            "SUB TYPE",
            json!(or_empty(inv.get("invoiceSubType").unwrap_or(&Value::Null))),
        ),
        (
            "ORIGINAL INVOICE",
            json!(or_empty(inv.get("originalInvoiceNumber").unwrap_or(&Value::Null))),
        ),
        ("TAXABLE", opt(taxable)),
        ("GST", opt(gst)),
        ("TOTAL", json!(total)),
        ("PORTAL AMOUNT", json!(portal)),
        ("EXPENSE", opt(signed(Some(total)))),
        ("EXPENSE TAXABLE", opt(signed(taxable))),
        ("EXPENSE GST", opt(signed(gst))),
        ("PDF", json!(pdf_name)),
    ] {
        d.insert(k.into(), v);
    }
    Ok(d)
}

/// The month's document rows of one account (Python `read_account` without the portal and the PDF merge).
pub fn account_rows(
    account: &str,
    month: &str,
    listed: &[Value],
    pdf_text: &HashMap<String, String>,
    checks: &mut Vec<String>,
) -> Result<Vec<Doc>> {
    let start = month_start(month)?;
    let mut seen = HashSet::new();
    let mut docs = vec![];
    for d in listed
        .iter()
        .filter(|d| s(d.get("invoiceDate")).chars().take(7).collect::<String>() == month)
    {
        let no = s(d.get("invoiceNumber"));
        if !seen.insert(d.get("invoiceNumber").map(Value::to_string).unwrap_or_default()) {
            checks.push(format!("{account} {no}: the portal listed it twice - taken once"));
            continue;
        }
        docs.push(d);
    }
    let order = |d: &Value| {
        let kind = s(d.get("documentType"));
        DOCUMENTS.iter().position(|x| x.0 == kind).unwrap_or(DOCUMENTS.len())
    };
    docs.sort_by_cached_key(|d| (order(d), s(d.get("invoiceDate")), s(d.get("invoiceNumber"))));
    let pdf_name = format!("MYNTRA EXPENSE {account} {}", start.format("%b-%y")).to_uppercase() + ".pdf";
    let mut rows = vec![];
    for inv in docs {
        let no = s(inv.get("invoiceNumber"));
        let kind = s(inv.get("documentType"));
        if document(&kind).is_none() {
            checks.push(format!("{account} {no}: new document type {kind} - left out"));
            continue;
        }
        let no_pdf = inv.get("isInvoicePdfAvailable") == Some(&Value::Bool(false));
        let mut amounts = None;
        if no_pdf {
            checks.push(format!("{account} {no}: the portal has no PDF of it"));
        } else {
            let text = pdf_text
                .get(&no)
                .with_context(|| format!("{account} {no}: no PDF text recorded"))?;
            amounts = pdf_amounts(text);
            if amounts.is_none() {
                checks.push(format!(
                    "{account} {no}: amounts not read from its PDF - portal amount, taxable / GST empty"
                ));
            }
        }
        rows.push(doc_row(
            account,
            month,
            inv,
            if no_pdf { "" } else { &pdf_name },
            amounts,
            checks,
        )?);
    }
    Ok(rows)
}

fn num(d: &Doc, k: &str) -> Option<f64> {
    d.get(k).and_then(bundle::num)
}

fn st(d: &Doc, k: &str) -> String {
    s(d.get(k))
}

fn service(d: &Doc) -> String {
    let v = st(d, "SERVICE");
    if v.is_empty() { "OTHER".into() } else { v }
}

/// Python `summary_rows`: headers and rows of the SUMMARY sheet.
pub fn summary_rows(docs: &[Doc], sellers: &[String]) -> (Vec<String>, Vec<Value>) {
    let mut services: Vec<String> = docs
        .iter()
        .filter(|d| num(d, "EXPENSE").is_some())
        .map(service)
        .collect();
    services.sort();
    services.dedup();
    let mut headers = vec!["MONTH".to_string(), "ACCOUNT".into()];
    headers.extend(services.iter().cloned());
    headers.extend(["TOTAL EXPENSE", "TAXABLE", "GST", "DOCUMENTS"].map(String::from));
    let line = |month: &str, account: &str, ds: &[&Doc]| {
        let mut by: Vec<(String, f64)> = vec![];
        for d in ds {
            if let Some(e) = num(d, "EXPENSE") {
                let k = service(d);
                match by.iter_mut().find(|b| b.0 == k) {
                    Some(b) => b.1 += e,
                    None => by.push((k, 0.0 + e)),
                }
            }
        }
        let live: Vec<&&Doc> = ds.iter().filter(|d| num(d, "EXPENSE").is_some()).collect();
        let tax: Vec<Option<f64>> = live.iter().map(|d| num(d, "EXPENSE TAXABLE")).collect();
        let gst: Vec<Option<f64>> = live.iter().map(|d| num(d, "EXPENSE GST")).collect();
        let full = tax.iter().all(Option::is_some);
        let mut row = vec![json!(month), json!(account)];
        for sv in &services {
            row.push(
                by.iter()
                    .find(|b| &b.0 == sv)
                    .map_or(Value::Null, |b| json!(round(b.1, 2))),
            );
        }
        row.push(json!(round(pyfmt::sum(by.iter().map(|b| b.1)), 2)));
        let total = |v: &[Option<f64>]| {
            if full {
                json!(round(pyfmt::sum(v.iter().map(|x| x.unwrap_or(0.0))), 2))
            } else {
                Value::Null
            }
        };
        row.push(total(&tax));
        row.push(total(&gst));
        row.push(json!(ds.len()));
        Value::Array(row)
    };
    let accounts: Vec<&String> = sellers
        .iter()
        .filter(|a| docs.iter().any(|d| &st(d, "ACCOUNT") == *a))
        .collect();
    let mut months: Vec<String> = docs.iter().map(|d| st(d, "MONTH")).collect();
    months.sort();
    months.dedup();
    let mut rows = vec![];
    for month in &months {
        for acc in &accounts {
            let ds: Vec<&Doc> = docs
                .iter()
                .filter(|d| &st(d, "MONTH") == month && &st(d, "ACCOUNT") == *acc)
                .collect();
            if !ds.is_empty() {
                rows.push(line(month, acc, &ds));
            }
        }
        let ds: Vec<&Doc> = docs.iter().filter(|d| &st(d, "MONTH") == month).collect();
        rows.push(line(month, "ALL", &ds));
    }
    if !docs.is_empty() {
        let ds: Vec<&Doc> = docs.iter().collect();
        rows.push(line("YEAR", "ALL", &ds));
    }
    (headers, rows)
}

/// Python `write_year`'s order of the DOCUMENTS sheet.
pub fn year_order(docs: &mut [Doc], sellers: &[String]) {
    docs.sort_by_cached_key(|d| {
        let acc = st(d, "ACCOUNT");
        (
            st(d, "MONTH"),
            sellers.iter().position(|a| *a == acc).unwrap_or(99),
            st(d, "INVOICE DATE"),
            st(d, "INVOICE NO"),
        )
    });
}

fn expense_sum(ds: &[&Doc]) -> f64 {
    pyfmt::sum(ds.iter().map(|d| num(d, "EXPENSE").unwrap_or(0.0)))
}

fn month_name(month: &str) -> Result<String> {
    Ok(month_start(month)?.format("%b %Y").to_string())
}

/// Python `message`.
pub fn message(
    months: &[String],
    new: &[Doc],
    failed: &[(String, String)],
    checks: &[String],
    book: &str,
    sellers: &[String],
) -> Result<String> {
    let names: Vec<String> = months.iter().map(|m| month_name(m)).collect::<Result<_>>()?;
    let mut lines = vec![
        format!("🧾 <b>Myntra expense · {}</b>", names.join(", ")),
        "<i>Myntra's invoices, debit notes and return pickup invoices less credit notes, with GST</i>".to_string(),
        String::new(),
    ];
    let mut keys: Vec<(String, String)> = vec![];
    for d in new {
        let k = (st(d, "MONTH"), st(d, "ACCOUNT"));
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    for month in months {
        let mut got: Vec<&(String, String)> = keys.iter().filter(|k| &k.0 == month).collect();
        if months.len() > 1 {
            lines.push(format!("<b>{}</b>", month_name(month)?));
        }
        let idx = |a: &str| sellers.iter().position(|x| x == a).unwrap_or(usize::MAX);
        got.sort_by_key(|k| idx(&k.1));
        for (_, acc) in &got {
            let ds: Vec<&Doc> = new
                .iter()
                .filter(|d| &st(d, "MONTH") == month && &st(d, "ACCOUNT") == acc)
                .collect();
            lines.push(format!(
                "<b>{}</b>: <b>{}</b> · {} documents",
                esc(acc),
                rupees(expense_sum(&ds)),
                ds.len()
            ));
        }
        if !got.is_empty() {
            let ds: Vec<&Doc> = new.iter().filter(|d| &st(d, "MONTH") == month).collect();
            lines.push(format!("<b>All accounts: {}</b>", rupees(expense_sum(&ds))));
        }
        lines.push(String::new());
    }
    lines.push(format!(
        "PDFs and <b>{}</b> in AGENT WORK/MYNTRA/MYNTRA EXPENSE",
        esc(book)
    ));
    if !failed.is_empty() {
        lines.push(String::new());
        lines.push("⚠️ <b>Not read (rows left as they were)</b>".into());
        for (a, e) in failed {
            lines.push(format!(
                "• {}: {}",
                esc(a),
                esc(e).chars().take(160).collect::<String>()
            ));
        }
    }
    if !checks.is_empty() {
        lines.push(String::new());
        let c: Vec<String> = checks.iter().take(15).map(|c| esc(c)).collect();
        lines.push(format!("ℹ️ {}", c.join("\n• ")));
    }
    Ok(lines.join("\n"))
}

fn list(b: &Bundle, key: &str) -> Vec<Value> {
    b.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(bundle::text).collect())
        .unwrap_or_default()
}

fn docs_of(v: Option<&Value>) -> Vec<Doc> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|d| d.as_object().cloned()).collect())
        .unwrap_or_default()
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-expense");
    let today = b.date("today")?;
    let months = months_of(&b.str("spec").unwrap_or_default(), today)?;
    rep.value("months", &json!(months), b.need("months")?);
    let accounts = strings(b.get("accounts"));
    let sellers = strings(b.get("sellers"));
    let py_checks = strings(b.get("checks"));
    let mut listed: HashMap<(String, String), Vec<Value>> = HashMap::new();
    for e in list(b, "listed") {
        let key = (s(e.get(0)), s(e.get(1)));
        listed.insert(key, e.get(2).and_then(Value::as_array).cloned().unwrap_or_default());
    }
    let mut texts: HashMap<(String, String), HashMap<String, String>> = HashMap::new();
    for e in list(b, "pdf_text") {
        texts
            .entry((s(e.get(0)), s(e.get(1))))
            .or_default()
            .insert(s(e.get(2)), s(e.get(3)));
    }
    let reads = list(b, "read");
    if reads.len() != months.len() * accounts.len() {
        bail!(
            "{} account reads recorded, {} expected",
            reads.len(),
            months.len() * accounts.len()
        );
    }
    let (mut checks, mut new, mut done) = (vec![], vec![], HashSet::new());
    for r in &reads {
        let (acc, month) = (s(r.get(0)), s(r.get(1)));
        let ok = r.get(4) == Some(&Value::Bool(true));
        if !ok {
            // a failed read: its notes came from the portal side; Python's are taken as they were
            let (from, to) = (
                r.get(2).and_then(Value::as_u64).unwrap_or(0) as usize,
                r.get(3).and_then(Value::as_u64).unwrap_or(0) as usize,
            );
            checks.extend(py_checks.get(from..to).unwrap_or_default().iter().cloned());
            continue;
        }
        let key = (acc.clone(), month.clone());
        let empty = HashMap::new();
        let rows = account_rows(
            &acc,
            &month,
            listed.get(&key).map(Vec::as_slice).unwrap_or_default(),
            texts.get(&key).unwrap_or(&empty),
            &mut checks,
        )?;
        new.extend(rows);
        done.insert(key);
    }
    rep.value("documents", &json!(new), b.get("new").unwrap_or(&Value::Null));
    rep.value("checks", &json!(checks), &json!(py_checks));
    let written = list(b, "written");
    for (i, y) in list(b, "years").iter().enumerate() {
        let year = s(y.get(0));
        let keep = docs_of(y.get(1));
        if keep.iter().any(|d| done.contains(&(st(d, "ACCOUNT"), st(d, "MONTH")))) {
            rep.error(format!("{year}: a kept row is of an account read again"));
        }
        let mut docs = keep;
        docs.extend(new.iter().filter(|d| st(d, "MONTH").starts_with(&year)).cloned());
        year_order(&mut docs, &sellers);
        let (head, rows) = summary_rows(&docs, &sellers);
        let py = written.get(i).cloned().unwrap_or(Value::Null);
        rep.value(
            &format!("{year} DOCUMENTS sheet"),
            &json!(docs),
            py.get(1).unwrap_or(&Value::Null),
        );
        rep.value(
            &format!("{year} SUMMARY sheet"),
            &json!([head, rows]),
            &json!([py.get(2), py.get(3)]),
        );
    }
    let failed: Vec<(String, String)> = list(b, "failed").iter().map(|p| (s(p.get(0)), s(p.get(1)))).collect();
    let book = strings(b.get("books")).join(", ");
    let text = message(&months, &new, &failed, &checks, &book, &sellers)?;
    rep.text(
        "telegram",
        &text,
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
    );
    Ok(rep)
}
