//! Listing health (`python run.py listings`, 11:30 AM; workings/listings/pipeline.py) as a shadow: OMSGuru's channel
//! listings against its stock on the channels with inventory sync on. From the exports as the CSVs have them: the
//! stock summed over the warehouses (`stock.pipeline.stock_of`), the listing table (`table_of`: pandas' missing words,
//! the channel's name as the seller calls it, the listing id, the SKU, listed and max listed qty, the failure text),
//! the four lists (`check`: in stock but 0 listed and not capped, listed over stock, capped at 0 in stock, a sync
//! failure in the last LISTING_FAIL_DAYS), and the report (`message`: per channel counts, one line per channel and
//! SKU, the failure reasons, the Failed tab, the Excel rows) with the Telegram text. Exporting, the Failed tab and the
//! UnManaged count stay Python's (recorded); nothing is sent.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text, commas, num_i64};
use crate::stock_out::{Block, fits, render};

/// The texts pandas read as missing (core/tables.py NA_WORDS): `read_text_csv(..., na_words=True)`.
pub const NA_WORDS: [&str; 19] = [
    "", "#N/A", "#N/A N/A", "#NA", "-1.#IND", "-1.#QNAN", "-NaN", "-nan", "1.#IND", "1.#QNAN", "<NA>", "N/A", "NA",
    "NULL", "NaN", "None", "n/a", "nan", "null",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Python's `str.strip()`: Unicode white space and the separators \x1c to \x1f.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// A recorded CSV cell with pandas' missing words read as missing.
fn na(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(x) => {
            let t = as_text(x);
            if NA_WORDS.contains(&t.as_str()) { None } else { Some(t) }
        }
    }
}

/// `pnum`: outer spaces, a rupee sign and thousands separators out, then a number (Polars' cast); anything else None.
pub fn pnum(text: Option<&str>) -> Option<f64> {
    let t: String = text?
        .chars()
        .filter(|c| *c != '₹' && *c != ',' && !c.is_whitespace())
        .collect();
    t.parse::<f64>().ok()
}

/// Polars' cast of a float to Int64 (toward zero); NaN and infinity stop the Python run, so they stop this one.
fn to_int(x: f64) -> Result<i64> {
    if !x.is_finite() {
        bail!("{x} cannot be a whole number (the Python run stops here too)");
    }
    Ok(x.trunc() as i64)
}

/// A recorded export: its columns by name.
pub struct Csv<'a> {
    columns: Vec<String>,
    rows: &'a [Value],
}

impl<'a> Csv<'a> {
    pub fn of(v: &'a Value) -> Result<Self> {
        Ok(Self {
            columns: v["columns"]
                .as_array()
                .context("columns")?
                .iter()
                .map(as_text)
                .collect(),
            rows: v["rows"].as_array().context("rows")?,
        })
    }

    fn col(&self, name: &str) -> Result<usize> {
        self.columns
            .iter()
            .position(|c| c == name)
            .with_context(|| format!("the export has no {name} column"))
    }
}

/// `channel_line`: [channels] strip_prefix taken off, outer spaces out, then [channels] names.
#[derive(Debug, Clone, Default)]
pub struct Names {
    pub strip_prefix: Vec<String>,
    pub names: HashMap<String, String>,
}

impl Names {
    pub fn of(v: &Value) -> Self {
        Self {
            strip_prefix: v["strip_prefix"]
                .as_array()
                .map(|a| a.iter().map(as_text).collect())
                .unwrap_or_default(),
            names: v["names"]
                .as_array()
                .map(|a| a.iter().map(|p| (as_text(&p[0]), as_text(&p[1]))).collect())
                .unwrap_or_default(),
        }
    }

    pub fn line(&self, name: &str) -> String {
        let mut name = name.to_string();
        for prefix in &self.strip_prefix {
            name = name.replace(prefix.as_str(), "");
        }
        let name = py_strip(&name);
        self.names.get(name).cloned().unwrap_or_else(|| name.to_string())
    }
}

/// `stock_of`: SKU -> units, summed over the warehouses' inventory exports (Qty cut to a whole number; a line with
/// no SKU or no number left out).
pub fn stock_of(inventories: &[Csv]) -> Result<HashMap<String, i64>> {
    let mut stock: HashMap<String, i64> = HashMap::new();
    for inv in inventories {
        let (s, q) = (inv.col("Item SkuCode")?, inv.col("Qty")?);
        for row in inv.rows {
            let sku = na(row.get(s)).map(|t| py_strip_polars(&t).to_uppercase());
            let qty = pnum(na(row.get(q)).as_deref());
            if let (Some(sku), Some(qty)) = (sku, qty)
                && !sku.is_empty()
            {
                *stock.entry(sku).or_insert(0) += to_int(qty)?;
            }
        }
    }
    Ok(stock)
}

/// Polars' `str.strip_chars()`: white space as Rust reads it.
fn py_strip_polars(s: &str) -> &str {
    s.trim()
}

/// One row of the listing table (`table_of`) with its stock.
#[derive(Debug, Clone)]
pub struct Listing {
    pub channel_id: String,
    pub channel: String,
    pub listing: String,
    pub sku: String,
    pub listed: i64,
    pub max: i64,
    pub failure: String,
    pub stock: i64,
}

/// `table_of`: the channel listing export as rows.
pub fn table_of(export: &Csv, names: &Names) -> Result<Vec<Listing>> {
    let col = |n: &str| export.col(n);
    let (id, name, code, lid, sku, listed, max, failure) = (
        col("Channel ID")?,
        col("Channel Name")?,
        col("Channel Listing SKU Code")?,
        col("Channel Listing Id")?,
        col("Product SkuCode")?,
        col("Channel Listed Qty")?,
        col("Channel Max Listed Qty")?,
        col("Failure Reason")?,
    );
    let mut lines: HashMap<String, String> = HashMap::new();
    export
        .rows
        .iter()
        .map(|row| {
            let cell = |i: usize| na(row.get(i));
            let channel_name = cell(name).unwrap_or_else(|| "nan".into());
            let channel = lines
                .entry(channel_name.clone())
                .or_insert_with(|| names.line(&channel_name))
                .clone();
            Ok(Listing {
                channel_id: py_strip_polars(&cell(id).unwrap_or_else(|| "nan".into())).to_string(),
                channel,
                listing: cell(code).or_else(|| cell(lid)).unwrap_or_else(|| "nan".into()),
                sku: py_strip_polars(&cell(sku).unwrap_or_else(|| "nan".into())).to_uppercase(),
                listed: to_int(pnum(cell(listed).as_deref()).unwrap_or(0.0))?,
                max: to_int(pnum(cell(max).as_deref()).unwrap_or(-1.0))?,
                failure: cell(failure).unwrap_or_default(),
                stock: 0,
            })
        })
        .collect()
}

/// `failed_since`: the failure text starts with its time ("May 2, 2026 1:00:00 PM") and that is at or after `since`.
pub fn failed_since(text: &str, since: NaiveDateTime, at: &Regex) -> bool {
    let Some(c) = at.captures(text) else {
        return false;
    };
    stamp(&c[1]).is_some_and(|t| t >= since)
}

/// `datetime.strptime(text, "%B %d, %Y %I:%M:%S %p")` on what FAIL_AT matched (a full month name only).
fn stamp(text: &str) -> Option<NaiveDateTime> {
    let (month, rest) = text.split_once(' ')?;
    let m = MONTHS.iter().position(|n| *n == month)? as u32 + 1;
    let (day, rest) = rest.split_once(", ")?;
    let (year, rest) = rest.split_once(' ')?;
    let (clock, half) = rest.split_once(' ')?;
    let mut parts = clock.split(':');
    let (h, mi, s) = (parts.next()?, parts.next()?, parts.next()?);
    let n = |t: &str| t.parse::<u32>().ok();
    let hour = n(h).filter(|h| (1..=12).contains(h))?;
    let hour = match half {
        "AM" => hour % 12,
        "PM" => hour % 12 + 12,
        _ => return None,
    };
    let date = NaiveDate::from_ymd_opt(year.parse().ok()?, m, n(day)?)?;
    Some(date.and_time(NaiveTime::from_hms_opt(hour, n(mi)?, n(s)?)?))
}

/// `check`'s four lists (each in the export's order) and the count of listings on the active channels.
pub struct Checked {
    pub listings: usize,
    pub not_listed: Vec<Listing>,
    pub over: Vec<Listing>,
    pub capped: Vec<Listing>,
    pub failed: Vec<Listing>,
}

pub fn check(
    table: &[Listing],
    stock: &HashMap<String, i64>,
    active: &HashSet<String>,
    since: NaiveDateTime,
) -> Result<Checked> {
    let at = Regex::new(r"^([A-Z][a-z]+ \d{1,2}, \d{4} \d{1,2}:\d{2}:\d{2} [AP]M)")?;
    let df: Vec<Listing> = table
        .iter()
        .filter(|l| active.contains(&l.channel_id))
        .map(|l| Listing {
            stock: stock.get(&l.sku).copied().unwrap_or(0).max(0),
            ..l.clone()
        })
        .collect();
    let pick = |f: &dyn Fn(&Listing) -> bool| df.iter().filter(|l| f(l)).cloned().collect::<Vec<_>>();
    Ok(Checked {
        listings: df.len(),
        not_listed: pick(&|l| l.stock > 0 && l.max != 0 && l.listed == 0),
        over: pick(&|l| l.listed > l.stock),
        capped: pick(&|l| l.stock > 0 && l.max == 0),
        failed: pick(&|l| failed_since(&l.failure, since, &at)),
    })
}

/// `Counter(items).most_common()`: the most first, ties in the order they first come.
pub fn most_common<T: Eq + std::hash::Hash + Clone>(items: impl IntoIterator<Item = T>) -> Vec<(T, usize)> {
    let mut order: Vec<(T, usize)> = Vec::new();
    let mut at: HashMap<T, usize> = HashMap::new();
    for x in items {
        match at.get(&x) {
            Some(&i) => order[i].1 += 1,
            None => {
                at.insert(x.clone(), order.len());
                order.push((x, 1));
            }
        }
    }
    order.sort_by_key(|x| std::cmp::Reverse(x.1));
    order
}

fn per_channel(part: &[Listing]) -> String {
    most_common(part.iter().map(|l| l.channel.clone()))
        .iter()
        .map(|(c, n)| format!("{} {n}", esc(c)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `listing()` of `message`: one line per channel + SKU (taken from its first listing; the lines in the order of
/// each pair's last listing, as Python's reversed dict makes it), every listing on the Excel sheet.
fn listing_block(title: String, part: &[Listing], show: &dyn Fn(&Listing) -> String, sheet: &str) -> Block {
    let mut first: HashMap<(&str, &str), usize> = HashMap::new();
    let mut last: HashMap<(&str, &str), usize> = HashMap::new();
    let mut n: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, r) in part.iter().enumerate() {
        let key = (r.channel.as_str(), r.sku.as_str());
        first.entry(key).or_insert(i);
        last.insert(key, i);
        *n.entry(key).or_insert(0) += 1;
    }
    let mut keys: Vec<(&str, &str)> = last.keys().copied().collect();
    keys.sort_by_key(|k| last[k]);
    let lines = keys
        .iter()
        .map(|k| {
            let r = &part[first[k]];
            let many = n[k];
            format!("• {} · {} · {}", esc(&r.channel), esc(&r.sku), show(r))
                + &if many > 1 {
                    format!(" · {many} listings")
                } else {
                    String::new()
                }
        })
        .collect();
    let rows = part
        .iter()
        .map(|r| {
            let mut row = Map::new();
            row.insert("Channel".into(), json!(r.channel));
            row.insert("SKU".into(), json!(r.sku));
            row.insert("Listing".into(), json!(r.listing));
            row.insert("Stock".into(), json!(r.stock));
            row.insert("Listed".into(), json!(r.listed));
            row.insert("Max listed".into(), if r.max >= 0 { json!(r.max) } else { Value::Null });
            row
        })
        .collect();
    Block::Listing {
        title,
        lines,
        rows,
        sheet: sheet.into(),
    }
}

/// A Failed tab row as `client.failed_listings()` read it.
#[derive(Debug, Clone)]
pub struct FailedRow {
    pub channel: String,
    pub sku: String,
    pub failure: String,
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `message`: the Telegram report.
pub fn message(
    res: &Checked,
    failed_tab: &[FailedRow],
    unmanaged: i64,
    now: NaiveDateTime,
    days: i64,
    names: &Names,
) -> Result<Vec<Block>> {
    let time_cut = Regex::new(r"^.*?[AP]M:")?;
    let cut = |t: &str| time_cut.replace(t, "").into_owned();
    let mut out = vec![
        Block::Text(format!("🏪 <b>Listing health · {}</b>", now.format("%d %b"))),
        Block::Text(format!(
            "<i>{} listings on channels with inventory sync on, against OMSGuru stock</i>",
            commas(res.listings as i64)
        )),
    ];
    let mut nl = res.not_listed.clone();
    nl.sort_by_key(|l| std::cmp::Reverse(l.stock));
    let mut ov = res.over.clone();
    ov.sort_by_key(|l| std::cmp::Reverse(l.listed));
    let with = |n: usize, part: &[Listing]| {
        if n > 0 {
            format!(" ({})", per_channel(part))
        } else {
            String::new()
        }
    };
    out.push(Block::Text(String::new()));
    out.push(listing_block(
        format!(
            "📭 <b>In stock, 0 on the channel: {}</b>{}",
            nl.len(),
            with(nl.len(), &nl)
        ),
        &nl,
        &|r| format!("stock {}", r.stock),
        "In stock not listed",
    ));
    out.push(Block::Text(String::new()));
    out.push(listing_block(
        format!(
            "⚠️ <b>Listed more than in stock: {}</b>{}",
            ov.len(),
            with(ov.len(), &ov)
        ),
        &ov,
        &|r| format!("listed {}, stock {}", r.listed, r.stock),
        "Listed over stock",
    ));
    let fl = &res.failed;
    out.push(Block::Text(String::new()));
    out.push(Block::Text(format!(
        "❌ <b>Sync failures in the last {days} days: {}</b>{}",
        fl.len(),
        with(fl.len(), fl)
    )));
    let reasons = most_common(fl.iter().map(|l| first_chars(py_strip(&cut(&l.failure)), 70)));
    for (reason, n) in reasons.iter().take(5) {
        out.push(Block::Text(format!("• {}: {n}", esc(reason))));
    }
    if !failed_tab.is_empty() {
        out.push(Block::Text(String::new()));
        out.push(Block::Listing {
            title: format!("🚫 <b>Failed listings tab: {}</b>", failed_tab.len()),
            lines: failed_tab
                .iter()
                .map(|f| {
                    format!(
                        "• {} · {} · {}",
                        esc(&names.line(&f.channel)),
                        esc(&f.sku),
                        esc(&first_chars(&cut(&f.failure), 80))
                    )
                })
                .collect(),
            rows: failed_tab
                .iter()
                .map(|f| {
                    let mut row = Map::new();
                    row.insert("Channel".into(), json!(names.line(&f.channel)));
                    row.insert("SKU".into(), json!(f.sku));
                    row.insert("Failure".into(), json!(py_strip(&cut(&f.failure))));
                    row
                })
                .collect(),
            sheet: "Failed tab".into(),
        });
    }
    let cp = &res.capped;
    out.push(Block::Text(String::new()));
    out.push(Block::Text(format!(
        "🔒 Capped at 0 while in stock: {}{}",
        cp.len(),
        with(cp.len(), cp)
    )));
    out.push(Block::Text(format!(
        "🔗 Not mapped to an OMSGuru SKU (UnManaged): {}",
        commas(unmanaged)
    )));
    out.push(Block::Text(String::new()));
    out.push(Block::Text(
        "<i>Fix: push inventory / check the mapping for 📭, re-sync or lower the listed qty for ⚠️.</i>".into(),
    ));
    Ok(out)
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("listings");
    let now = b.time("now")?;
    let days = b.int("days")?;
    let active: HashSet<String> = b
        .get("channels")?
        .as_array()
        .context("channels")?
        .iter()
        .filter(|c| c["inventory_sync"].as_bool().unwrap_or(false))
        .map(|c| as_text(&c["id"]))
        .collect();
    let inventories: Vec<Csv> = b
        .value("inventories")
        .as_array()
        .map(|a| a.iter().map(Csv::of).collect::<Result<_>>())
        .transpose()?
        .unwrap_or_default();
    let stock = stock_of(&inventories)?;
    let stock_json: BTreeMap<&str, i64> = stock.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    r.same_value("stock", b.get("stock")?, &json!(stock_json));
    let names = Names::of(b.value("names"));
    let table = table_of(&Csv::of(b.get("listing_export")?)?, &names)?;
    if table.is_empty() {
        // the Python run stops: "The channel listing export came back empty"
        r.add(
            "listing export",
            !b.has("report"),
            "empty: no report".into(),
            Value::Null,
        );
        return Ok(r);
    }
    let since = now - TimeDelta::days(days);
    let res = check(&table, &stock, &active, since)?;
    r.same_value(
        "counts",
        b.get("counts")?,
        &json!({"listings": res.listings, "not_listed": res.not_listed.len(), "over": res.over.len(),
                "capped": res.capped.len(), "failed": res.failed.len()}),
    );
    let failed_tab: Vec<FailedRow> = b
        .get("failed_tab")?
        .as_array()
        .context("failed_tab")?
        .iter()
        .map(|f| FailedRow {
            channel: as_text(&f["channel"]),
            sku: as_text(&f["sku"]),
            failure: as_text(&f["failure"]),
        })
        .collect();
    let unmanaged = num_i64(b.get("unmanaged")?).context("unmanaged")?;
    let report = message(&res, &failed_tab, unmanaged, now, days, &names)?;
    r.same_value(
        "report blocks",
        b.get("report")?,
        &Value::Array(report.iter().map(Block::to_json).collect()),
    );
    r.same_text("telegram text", &b.text("text")?, &render(&report, fits(&report)));
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_times_read_like_strptime() {
        let at =
            Regex::new(r"^([A-Z][a-z]+ \d{1,2}, \d{4} \d{1,2}:\d{2}:\d{2} [AP]M)").unwrap_or_else(|e| panic!("{e}"));
        let since = NaiveDate::from_ymd_opt(2026, 12, 8)
            .and_then(|d| d.and_hms_opt(11, 30, 0))
            .unwrap_or_default();
        assert!(failed_since("December 8, 2026 12:30:00 PM: qty", since, &at));
        assert!(!failed_since("December 8, 2026 11:29:59 AM: qty", since, &at));
        assert!(failed_since("December 9, 2026 12:00:00 AM", since, &at));
        assert!(!failed_since("Dec 9, 2026 1:00:00 PM", since, &at));
        assert!(!failed_since("December 9, 2026 13:00:00 PM", since, &at));
        assert!(!failed_since("February 30, 2026 1:00:00 PM", since, &at));
    }

    #[test]
    fn numbers_and_names() {
        assert_eq!(pnum(Some(" ₹ 1,23,456.50 ")), Some(123456.5));
        assert_eq!(pnum(Some("abc")), None);
        assert_eq!(pnum(Some("")), None);
        assert_eq!(to_int(-2.9).ok(), Some(-2));
        let names = Names {
            strip_prefix: vec!["Bindal ".into()],
            names: [("Myntra DressBerry CC".to_string(), "Myntra DBCC".to_string())].into(),
        };
        assert_eq!(names.line(" Bindal Myntra DressBerry CC "), "Myntra DBCC");
        let mc = most_common(["a", "b", "b", "c", "a"]);
        assert_eq!(mc, vec![("a", 2), ("b", 2), ("c", 1)]);
    }
}
