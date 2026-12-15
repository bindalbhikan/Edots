//! Portal reports, monthly (workings/portal_monthly/pipeline.py, `run.py portal-reports`, the 2nd and the fresh 15th)
//! as a shadow: the months a run covers (last month, `--month`, a back-fill), the parts asked per month (portal,
//! account, report, `--portals` / `--kinds`), the Flipkart reports asked (made-from day, the Orders file asked again in
//! parts when it stops short), the OMSGuru channels of a portal, each part's outcome (saved, no data, failed), the
//! file names in Drive PORTAL REPORTS (core/portal_reports.py `file_name`, PARTIAL when Flipkart's Orders stop short),
//! the Telegram text and the exit code.
//!
//! Logins, downloads, reading a report's rows and the uploads stay Python's: each part's file name, row count, order
//! dates and error are replayed from the recording. The Myntra job choice (portals/myntra.py) is not ported.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, as_text, num_i64};
use crate::sms_catchup::{head, py_strip};

/// core/portal_reports.py KINDS: a report kind as its file name says it.
pub fn kind_name(kind: &str) -> Result<&'static str> {
    Ok(match kind {
        "sale" => "ORDER REPORT",
        "return" => "RETURN REPORT",
        "payment" => "PAYMENT REPORT",
        "sales" => "SALES REPORT",
        "omsguru" => "OMSGURU REPORT",
        "monthly" => "MONTHLY REPORT",
        other => bail!("KeyError: '{other}'"),
    })
}

/// "Oct-26": the month's folder.
pub fn label(month: NaiveDate) -> String {
    month.format("%b-%y").to_string()
}

/// `<PORTAL> [<ACCOUNT>] <KIND> REPORT <MON-YY>[ PARTIAL]<ext>`.
pub fn file_name(
    portal: &str,
    month: NaiveDate,
    kind: &str,
    account: &str,
    ext: &str,
    partial: bool,
) -> Result<String> {
    let mut parts = vec![
        portal.to_uppercase(),
        account.to_uppercase(),
        kind_name(kind)?.to_string(),
        label(month).to_uppercase(),
    ];
    if partial {
        parts.push("PARTIAL".into());
    }
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    Ok(format!("{}{ext}", parts.join(" ")))
}

/// Python's `Path(name).suffix`: from the last dot, unless the name starts or ends with it.
pub fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

/// Python's `int()` of a month's text part (white space around, a sign, single underscores between digits).
fn py_int(s: &str) -> Option<i32> {
    let t = py_strip(s);
    let digits = t.trim_start_matches(['+', '-']);
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    t.replace('_', "").parse().ok()
}

/// `--month YYYY-MM`, else last month.
pub fn report_month(value: &str, today: NaiveDate) -> Result<NaiveDate> {
    if !value.is_empty() {
        let parts: Vec<&str> = value.split('-').collect();
        if parts.len() != 2 {
            bail!("ValueError: {value} is not YYYY-MM");
        }
        let (y, m) = (py_int(parts[0]), py_int(parts[1]));
        return y
            .zip(m)
            .and_then(|(y, m)| u32::try_from(m).ok().and_then(|m| NaiveDate::from_ymd_opt(y, m, 1)))
            .with_context(|| format!("ValueError: {value} is not YYYY-MM"));
    }
    let prev = today.with_day(1).context("today")? - Duration::days(1);
    prev.with_day(1).context("last month")
}

fn next_month(m: NaiveDate) -> Result<NaiveDate> {
    (m.with_day(28).context("month")? + Duration::days(4))
        .with_day(1)
        .context("next month")
}

/// The last day of the month.
pub fn month_end(m: NaiveDate) -> Result<NaiveDate> {
    Ok(next_month(m)? - Duration::days(1))
}

/// The months of the run: a back-fill from `--from` to `--to` (or `--from` alone), else `--month` or last month.
pub fn months_of(month: &str, from: &str, to: &str, today: NaiveDate) -> Result<Vec<NaiveDate>> {
    if from.is_empty() {
        return Ok(vec![report_month(month, today)?]);
    }
    let start = report_month(from, today)?;
    let end = report_month(if to.is_empty() { from } else { to }, today)?;
    let (mut out, mut m) = (Vec::new(), start);
    while m <= end {
        out.push(m);
        m = next_month(m)?;
    }
    Ok(out)
}

/// The month as ranges of at most `days` days.
pub fn month_parts(first: NaiveDate, last: NaiveDate, days: i64) -> Vec<(NaiveDate, NaiveDate)> {
    let (mut parts, mut start) = (Vec::new(), first);
    while start <= last {
        let end = (start + Duration::days(days - 1)).min(last);
        parts.push((start, end));
        start = end + Duration::days(1);
    }
    parts
}

/// One part of a month: (portal, account, kind), the function that gets it, its arguments and its work folder.
#[derive(Debug, Clone)]
pub struct Task {
    pub portal: String,
    pub account: String,
    pub kind: String,
    pub func: &'static str,
    pub args: Vec<Value>,
}

impl Task {
    fn new(portal: &str, account: &str, kind: &str, func: &'static str, args: Vec<Value>) -> Self {
        Self {
            portal: portal.into(),
            account: account.into(),
            kind: kind.into(),
            func,
            args,
        }
    }

    /// The part's work folder (the key's parts that are not empty, joined by `_`).
    pub fn dest(&self) -> String {
        [&self.portal, &self.account, &self.kind]
            .iter()
            .filter(|p| !p.is_empty())
            .map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join("_")
    }

    /// How the Telegram text names the part.
    pub fn what(&self) -> Result<String> {
        Ok(format!("{} {} {}", self.portal, self.account, kind_name(&self.kind)?).replace("  ", " "))
    }

    fn row(&self) -> Value {
        json!([self.portal, self.account, self.kind, self.func, self.args, self.dest()])
    }
}

/// The parts of a month, in the run's order, cut to `--kinds` and `--portals`.
pub fn tasks_of(
    accounts: &[String],
    first: NaiveDate,
    last: NaiveDate,
    kinds: &BTreeSet<String>,
    only: &BTreeSet<String>,
    back_fill: bool,
) -> Vec<Task> {
    let (f, l) = (first.to_string(), last.to_string());
    let mut tasks = Vec::new();
    for a in accounts {
        tasks.push(Task::new(
            "MYNTRA",
            a,
            "sale",
            "myntra_orders",
            vec![json!(a), json!(f), json!(l)],
        ));
        tasks.push(Task::new(
            "MYNTRA",
            a,
            "payment",
            "myntra_payments",
            vec![json!(a), json!(f), json!(l)],
        ));
        if back_fill {
            tasks.push(Task::new(
                "MYNTRA",
                a,
                "return",
                "myntra_returns",
                vec![json!(a), json!(f), json!(l)],
            ));
        }
    }
    let both = || vec![json!(f), json!(l)];
    tasks.push(Task::new("AJIO", "", "sale", "ajio_orders", both()));
    tasks.push(Task::new("AJIO", "", "payment", "ajio_payments", both()));
    tasks.push(Task::new("AJIO", "", "return", "ajio_returns", both()));
    tasks.push(Task::new(
        "FLIPKART",
        "",
        "sale",
        "flipkart_report",
        vec![json!("Orders"), json!(f), json!(l)],
    ));
    tasks.push(Task::new(
        "FLIPKART",
        "",
        "payment",
        "flipkart_report",
        vec![json!("Settled Transactions"), json!(f), json!(l)],
    ));
    tasks.push(Task::new("FLIPKART", "", "sales", "flipkart_sales", both()));
    tasks.push(Task::new(
        "AJIO",
        "",
        "omsguru",
        "oms_lines",
        vec![json!("AJIO"), json!(f), json!(l)],
    ));
    tasks.push(Task::new(
        "FLIPKART",
        "",
        "omsguru",
        "oms_lines",
        vec![json!("FLIPKART"), json!(f), json!(l)],
    ));
    tasks
        .into_iter()
        .filter(|t| (kinds.is_empty() || kinds.contains(&t.kind)) && (only.is_empty() || only.contains(&t.portal)))
        .collect()
}

/// The day of Flipkart's order_date: stripped, its first 19 characters read as a time (with a space or a T) or a
/// day (Polars `str.to_datetime` / `to_date`, strict=False).
pub fn order_day(text: &str) -> Option<NaiveDate> {
    let s: String = text.trim().chars().take(19).collect();
    NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S"))
        .map(|t| t.date())
        .ok()
        .or_else(|| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok())
}

/// The last order day of an Orders file from its order_date texts (null: no Orders sheet or no order_date column).
pub fn orders_end(dates: &Value) -> Option<NaiveDate> {
    dates
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().and_then(order_day))
        .max()
}

/// The OMSGuru channels of a portal: those whose name ends (after its last " - ") in one of the portal's channels.
pub fn oms_wanted(portal: &str, names: &[(String, String)]) -> Vec<String> {
    let channels: &[&str] = match portal {
        "AJIO" => &["ajio", "ajio api"],
        "FLIPKART" => &["flipkart"],
        _ => &[],
    };
    names
        .iter()
        .filter(|(_, v)| {
            let tail = v.rsplit_once(" - ").map_or(v.as_str(), |(_, b)| b);
            channels.contains(&tail.to_lowercase().as_str())
        })
        .map(|(k, _)| k.clone())
        .collect()
}

/// Python's `str.splitlines()[0]` when there is a line.
fn first_line(s: &str) -> Option<&str> {
    if s.is_empty() {
        return None;
    }
    let breaks = [
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    Some(s.split(breaks).next().unwrap_or(""))
}

/// The parts of a month as Telegram names them.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    pub saved: Vec<String>,
    pub empty: Vec<String>,
    pub failed: Vec<(String, String)>,
}

/// One part's recorded answer read into the month's lists; the name Rust gives a saved file.
fn read_outcome(
    t: &Task,
    seen: &Value,
    month: NaiveDate,
    last: NaiveDate,
    no_upload: bool,
    out: &mut Outcome,
) -> Result<Option<String>> {
    let what = t.what()?;
    if let Some(err) = seen.get("error") {
        let err = as_text(err);
        let why = match first_line(&err) {
            Some(l) => l.to_string(),
            None => as_text(&seen["type"]),
        };
        out.failed.push((what, head(&why, 150)));
        return Ok(None);
    }
    let rows = seen.get("rows").and_then(num_i64).context("rows")?;
    if rows == 0 {
        out.empty.push(what);
        return Ok(None);
    }
    let file = as_text(&seen["file"]);
    let end = if (t.portal.as_str(), t.kind.as_str()) == ("FLIPKART", "sale") {
        orders_end(&seen["dates"])
    } else {
        None
    };
    let partial = end.is_some_and(|e| e < last);
    let name = if no_upload {
        file.clone()
    } else {
        let ext = suffix(&file).to_lowercase();
        file_name(
            &t.portal,
            month,
            &t.kind,
            &t.account,
            if ext.is_empty() { ".xlsx" } else { &ext },
            partial,
        )?
    };
    let shown = if name.is_empty() { what } else { name.clone() };
    out.saved.push(match end {
        Some(e) if partial => format!(
            "{shown}: stops at {}, marked PARTIAL, run it again later",
            e.format("%d %b")
        ),
        _ => shown,
    });
    Ok(Some(name))
}

/// The lines of one month in the Telegram text.
pub fn month_lines(month: NaiveDate, last: NaiveDate, o: &Outcome, back_fill: bool, fresh: bool) -> Vec<String> {
    if back_fill {
        let mut line = format!("<b>{}</b>: {} saved", label(month), o.saved.len());
        if !o.empty.is_empty() {
            line += &format!(", no data: {}", o.empty.join(", "));
        }
        for (n, why) in &o.failed {
            line += &format!("\n❌ {}: {}", esc(n), esc(why));
        }
        return vec![line];
    }
    let mut lines = vec![
        format!(
            "🗂 <b>Portal reports {}</b>{}",
            label(month),
            if fresh { " · fresh" } else { "" }
        ),
        format!(
            "<i>{} to {}, Drive AGENT WORK/PORTAL REPORTS</i>",
            month.format("%d %b"),
            last.format("%d %b %Y")
        ),
        String::new(),
    ];
    lines.extend(o.saved.iter().map(|n| format!("✅ {}", esc(n))));
    lines.extend(o.empty.iter().map(|n| format!("⚪ {}: no data in the report", esc(n))));
    lines.extend(o.failed.iter().map(|(n, why)| format!("❌ {}: {}", esc(n), esc(why))));
    lines
}

/// The head line of a back-fill.
pub fn back_fill_head(first: NaiveDate, last: NaiveDate, only: &BTreeSet<String>, kinds: &BTreeSet<String>) -> String {
    let join = |s: &BTreeSet<String>, none: &str| {
        if s.is_empty() {
            none.to_string()
        } else {
            s.iter().cloned().collect::<Vec<_>>().join(", ")
        }
    };
    format!(
        "🗂 <b>Portal reports back-fill {} to {}</b>\n<i>{}; {}</i>\n",
        label(first),
        label(last),
        esc(&join(only, "all portals")),
        esc(&join(kinds, "all reports"))
    )
}

/// The Flipkart reports a month's parts ask for, by "YYYY-MM <report>": (first, last, made from) each.
fn flipkart_asks(
    b: &Bundle,
    tasks: &[Task],
    month: NaiveDate,
    last: NaiveDate,
    made_from: NaiveDate,
) -> BTreeMap<String, Vec<Value>> {
    let ym = month.format("%Y-%m").to_string();
    let ask = |a: NaiveDate, z: NaiveDate| json!([a.to_string(), z.to_string(), made_from.to_string()]);
    let mut out = BTreeMap::new();
    for t in tasks.iter().filter(|t| t.portal == "FLIPKART") {
        match t.kind.as_str() {
            "sale" => {
                let mut asks = vec![ask(month, last)];
                let file = &b.value("flipkart_month_file")[&ym];
                if orders_end(file).is_some_and(|e| e < last) {
                    asks.extend(month_parts(month, last, 11).into_iter().map(|(a, z)| ask(a, z)));
                }
                out.insert(format!("{ym} Orders"), asks);
            }
            "payment" => {
                out.insert(format!("{ym} Settled Transactions"), vec![ask(month, last)]);
            }
            "sales" => {
                out.insert(format!("{ym} Sales Report"), vec![ask(month, last)]);
                let sales = &b.value("flipkart_sales")[&ym];
                if sales.get("error").is_some() || sales.get("rows").and_then(num_i64) == Some(0) {
                    out.insert(format!("{ym} Sales Report Archived"), vec![ask(month, last)]);
                }
            }
            _ => {}
        }
    }
    out
}

fn set_of(text: &str, upper: bool) -> BTreeSet<String> {
    text.split(',')
        .map(py_strip)
        .filter(|p| !p.is_empty())
        .map(|p| if upper { p.to_uppercase() } else { p.to_lowercase() })
        .collect()
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("portal-reports");
    let args = b.get("args")?;
    let arg = |k: &str| as_text(&args[k]);
    let flag = |k: &str| args[k].as_bool().unwrap_or(false);
    let today = b.date("today")?;
    let accounts: Vec<String> = b
        .get("myntra_accounts")?
        .as_array()
        .context("myntra_accounts")?
        .iter()
        .map(as_text)
        .collect();
    let only = set_of(&arg("portals"), true);
    let kinds = set_of(&arg("kinds"), false);
    let back_fill = !arg("from_month").is_empty();
    let (fresh, no_upload) = (flag("fresh"), flag("no_upload"));
    let py_months: Vec<Value> = b.value("months").as_array().cloned().unwrap_or_default();
    let py_outcomes: Vec<Value> = b.value("outcomes").as_array().cloned().unwrap_or_default();

    let months = match months_of(&arg("month"), &arg("from_month"), &arg("to_month"), today) {
        Ok(m) => m,
        Err(e) => {
            let crash = as_text(b.value("crash"));
            r.add(
                "run stopped",
                crash.starts_with("ValueError"),
                "months not read".into(),
                json!({"python": crash, "rust": format!("{e:#}")}),
            );
            return Ok(r);
        }
    };
    let (mut lines, mut any_saved, mut any_failed) = (Vec::new(), false, false);
    let (mut rs_months, mut rs_tasks, mut py_tasks) = (Vec::new(), Vec::new(), Vec::new());
    let (mut rs_asks, mut py_asks) = (BTreeMap::new(), BTreeMap::new());
    let (mut rs_oms, mut py_oms) = (Map::new(), Map::new());
    let (mut rs_names, mut py_names) = (Vec::new(), Vec::new());
    let mut seen_at = 0;
    let mut stopped = None;
    for (i, &month) in months.iter().enumerate() {
        let last = month_end(month)?;
        if last >= today {
            stopped = Some(format!(
                "ValueError: {} is not over yet: its reports come on the 2nd of the next month",
                label(month)
            ));
            break;
        }
        rs_months.push(json!(month.to_string()));
        let tasks = tasks_of(&accounts, month, last, &kinds, &only, back_fill);
        rs_tasks.push(json!(tasks.iter().map(Task::row).collect::<Vec<_>>()));
        py_tasks.push(py_months.get(i).map_or(Value::Null, |m| m["tasks"].clone()));
        let made_from = if fresh { today } else { last + Duration::days(2) };
        let ym = month.format("%Y-%m").to_string();

        let mut o = Outcome::default();
        for t in &tasks {
            let Some(seen) = py_outcomes.get(seen_at) else {
                bail!("the bundle has fewer part outcomes than parts");
            };
            seen_at += 1;
            if let Some(name) = read_outcome(t, seen, month, last, no_upload, &mut o)? {
                rs_names.push(json!([t.dest(), name]));
                py_names.push(json!([t.dest(), seen.get("saved").cloned().unwrap_or(Value::Null)]));
            }
            if t.kind == "omsguru"
                && let Some(note) = b.value("oms").get(format!("{ym} {}", t.portal))
            {
                let names: Vec<(String, String)> = note["names"]
                    .as_array()
                    .map(|a| a.iter().map(|p| (as_text(&p[0]), as_text(&p[1]))).collect())
                    .unwrap_or_default();
                let wanted = oms_wanted(&t.portal, &names);
                let key = format!("{ym} {}", t.portal);
                let py_err = seen.get("error").map(as_text);
                rs_oms.insert(
                    key.clone(),
                    json!({"wanted": wanted, "error": wanted.is_empty().then(|| format!("no OMSGuru channel for {}", t.portal))}),
                );
                py_oms.insert(
                    key,
                    json!({"wanted": note["wanted"], "error": if wanted.is_empty() { py_err } else { None }}),
                );
            }
        }
        // a Flipkart part that failed asked for its reports up to the failure: Python's asks are then a prefix
        let failed_kinds: BTreeSet<String> = tasks
            .iter()
            .zip(&py_outcomes[seen_at - tasks.len()..seen_at])
            .filter(|(t, s)| t.portal == "FLIPKART" && s.get("error").is_some())
            .map(|(t, _)| t.kind.clone())
            .collect();
        for (key, mut asks) in flipkart_asks(b, &tasks, month, last, made_from) {
            let py = b.value("flipkart_asks").get(&key).cloned().unwrap_or(json!([]));
            let report = key.split_once(' ').map_or("", |(_, rep)| rep);
            let kind = match report {
                "Orders" => "sale",
                "Settled Transactions" => "payment",
                _ => "sales",
            };
            if failed_kinds.contains(kind) {
                asks.truncate(py.as_array().map_or(0, Vec::len));
                if key.ends_with("Sales Report Archived") && py.as_array().is_none_or(Vec::is_empty) {
                    continue;
                }
            }
            rs_asks.insert(key.clone(), json!(asks));
            py_asks.insert(key, py);
        }
        any_saved |= !o.saved.is_empty();
        any_failed |= !o.failed.is_empty();
        lines.extend(month_lines(month, last, &o, back_fill, fresh));
    }
    // the asks Python made that Rust did not expect
    if let Some(all) = b.value("flipkart_asks").as_object() {
        for (k, v) in all {
            if !rs_asks.contains_key(k) {
                rs_asks.insert(k.clone(), Value::Null);
                py_asks.insert(k.clone(), v.clone());
            }
        }
    }
    r.same_value(
        "months",
        &json!(py_months.iter().map(|m| m["month"].clone()).collect::<Vec<_>>()),
        &json!(rs_months),
    );
    r.same_value("parts asked", &json!(py_tasks), &json!(rs_tasks));
    r.same_value("Flipkart reports asked", &json!(py_asks), &json!(rs_asks));
    r.same_value("OMSGuru channels", &Value::Object(py_oms), &Value::Object(rs_oms));
    r.same_value("names saved", &json!(py_names), &json!(rs_names));
    if let Some(crash) = stopped {
        r.same_value("run stopped", b.value("crash"), &json!(crash));
        return Ok(r);
    }
    if b.has("crash") {
        r.add(
            "run stopped",
            false,
            "python stopped where rust did not".into(),
            json!({"python": b.value("crash")}),
        );
        return Ok(r);
    }
    if back_fill {
        let first = *months.first().context("no month")?;
        let lastm = *months.last().context("no month")?;
        lines.insert(0, back_fill_head(first, lastm, &only, &kinds));
    }
    if no_upload {
        lines.push("<i>test run: Drive not changed</i>".into());
    }
    let text = lines.join("\n");
    r.same_text("telegram text", &b.text("text")?, &text);
    r.same_value("exit code", b.get("exit")?, &json!(i64::from(any_failed && !any_saved)));
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap_or_default()
    }

    #[test]
    fn months_and_parts() {
        let today = d(2026, 12, 2);
        assert_eq!(report_month("", today).ok(), Some(d(2026, 11, 1)));
        assert_eq!(report_month("", d(2027, 1, 2)).ok(), Some(d(2026, 12, 1)));
        assert_eq!(report_month("2026-09", today).ok(), Some(d(2026, 9, 1)));
        assert!(report_month("2026-13", today).is_err());
        let m = months_of("", "2026-11", "2027-02", today).unwrap_or_default();
        assert_eq!(m.len(), 4);
        assert_eq!(month_end(d(2028, 2, 1)).ok(), Some(d(2028, 2, 29)));
        let parts = month_parts(d(2026, 11, 1), d(2026, 11, 30), 11);
        assert_eq!(
            parts,
            [
                (d(2026, 11, 1), d(2026, 11, 11)),
                (d(2026, 11, 12), d(2026, 11, 22)),
                (d(2026, 11, 23), d(2026, 11, 30))
            ]
        );
    }

    #[test]
    fn names() {
        let m = d(2026, 10, 1);
        assert_eq!(
            file_name("ajio", m, "sale", "", ".xlsx", false).ok().as_deref(),
            Some("AJIO ORDER REPORT OCT-26.xlsx")
        );
        assert_eq!(
            file_name("MYNTRA", m, "return", "main", ".csv", true).ok().as_deref(),
            Some("MYNTRA MAIN RETURN REPORT OCT-26 PARTIAL.csv")
        );
        assert_eq!(suffix("a.tar.gz"), ".gz");
        assert_eq!(suffix(".csv"), "");
        assert_eq!(suffix("a."), "");
    }

    #[test]
    fn order_days_as_polars_reads_them() {
        for (text, want) in [
            ("2026-10-31 23:10:05", Some(d(2026, 10, 31))),
            (" 2026-10-30 10:00:00 ", Some(d(2026, 10, 30))),
            ("2026-10-29T09:00:00", Some(d(2026, 10, 29))),
            ("2026-10-28", Some(d(2026, 10, 28))),
            ("2026-10-27 9:05:03", Some(d(2026, 10, 27))),
            ("2026-10-26 09:05", None),
            ("2026-10-25 23:10:05.123", Some(d(2026, 10, 25))),
            ("26-10-2026", None),
            ("", None),
            ("2026-10-24T09:00:00Z", Some(d(2026, 10, 24))),
            ("2026-10-23 25:00:00", None),
            ("2026-02-30", None),
            ("2026-10-22  ", Some(d(2026, 10, 22))),
            ("2026-10-21x", None),
            ("2026-1-5", Some(d(2026, 1, 5))),
            ("2026-10-20 23:10:05+05:30", Some(d(2026, 10, 20))),
            ("2026-10-18 8:5:3", Some(d(2026, 10, 18))),
            ("2026-10-16 08:00", None),
            ("2026-10-15 24:00:00", None),
            ("2026/10/14", None),
            ("2026-10-13 08:00:00 PM", Some(d(2026, 10, 13))),
            ("20261012", None),
            ("2026-10-10T08:00", None),
            ("  2026-10-09", Some(d(2026, 10, 9))),
            ("2026-10-08 08:00:00\n", Some(d(2026, 10, 8))),
            ("2026-10-5 1:2:3", Some(d(2026, 10, 5))),
            ("\u{2003}2026-10-19 08:00:00", Some(d(2026, 10, 19))),
        ] {
            assert_eq!(order_day(text), want, "{text:?}");
        }
    }

    #[test]
    fn oms_channels() {
        let names = vec![
            ("1".to_string(), "Bindal - Ajio Api".to_string()),
            ("2".to_string(), "AJIO".to_string()),
            ("3".to_string(), "Bindal - Flipkart - Old".to_string()),
            ("4".to_string(), "Bindal - Flipkart".to_string()),
        ];
        assert_eq!(oms_wanted("AJIO", &names), ["1", "2"]);
        assert_eq!(oms_wanted("FLIPKART", &names), ["4"]);
    }
}
