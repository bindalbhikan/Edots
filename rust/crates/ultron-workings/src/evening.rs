//! Evening summary (8 PM; workings/evening/pipeline.py) as a shadow: the order days read, today's units so far per
//! channel against the same weekday last week up to the same time, the cancels, the orders due today and not ready to
//! ship, every bot's runs today from GitHub's answers, the model's input and the Telegram text. The OMSGuru lines and
//! GitHub's run lists are what the Python run read; the model's lines are taken as Python wrote them. Sends nothing.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::reports_batch::num;
use crate::shadow_kit::{Bundle, Report, as_text, num_i64, parse_date, parse_time, py_round, py_str};
use crate::sla;
use crate::stock_out::CANCELLED;

/// Workflow file -> what the summary calls it, in the order they are listed (evening/pipeline.py BOTS).
pub const BOTS: [(&str, &str); 32] = [
    ("morning.yml", "Morning report"),
    ("stock.yml", "Stock-out alert"),
    ("sla.yml", "SLA warning"),
    ("sale.yml", "Sale report"),
    ("vms.yml", "Myntra VMS"),
    ("ajio-tat.yml", "AJIO TAT"),
    ("labels.yml", "Label check"),
    ("ajio-spf.yml", "AJIO SPF"),
    ("myntra-spf.yml", "Myntra SPF"),
    ("returns.yml", "Return analysis"),
    ("ajio-ads.yml", "AJIO ads"),
    ("inv-push.yml", "Inventory push"),
    ("stock-update.yml", "Stock update"),
    ("myntra-reports.yml", "Myntra reports"),
    ("reports.yml", "Morning reports"),
    ("flipkart-tat.yml", "Flipkart TAT"),
    ("myntra-tat.yml", "Myntra courier scorecard"),
    ("myntra-otp.yml", "Myntra OTP"),
    ("myntra-zero-td.yml", "Myntra zero TD"),
    ("myntra-grouping.yml", "Myntra grouping"),
    ("ticket-followup.yml", "Ticket follow-up"),
    ("erp-oms-return.yml", "ERP to OMSGuru returns"),
    ("portal-sale.yml", "Portal sale"),
    ("portal-reports.yml", "Portal reports"),
    ("business-report.yml", "Business reporting"),
    ("listings.yml", "Listing health"),
    ("deadstock.yml", "Dead stock"),
    ("rating-review.yml", "Rating review master"),
    ("weekly.yml", "Weekly review"),
    ("mis.yml", "Monthly MIS"),
    ("sms-catchup.yml", "Returns SMS catch-up"),
    ("agent-watch.yml", "Agent checks"),
];

/// Python's `round(x)` of a float: half to even, as a whole number.
#[allow(clippy::cast_possible_truncation)]
pub fn py_round0(x: f64) -> i64 {
    py_round(x, 0) as i64
}

/// `morning.change`: the change in % ("+12%"), "new" from nothing, "-" for nothing on both days.
pub fn change(now: i64, before: i64) -> String {
    if before == 0 {
        return if now != 0 { "new" } else { "-" }.into();
    }
    #[allow(clippy::cast_precision_loss)]
    let pct = py_round0((now - before) as f64 * 100.0 / before as f64);
    format!("{pct:+}%")
}

/// `morning.change_cell`: `change` in at most 4 characters, a rise of 100% or more as a multiple ("4.2x").
pub fn change_cell(now: i64, before: i64) -> String {
    let text = change(now, before);
    if text.chars().count() <= 4 {
        return text;
    }
    #[allow(clippy::cast_precision_loss)]
    let times = now as f64 / before as f64;
    if times < 9.95 {
        format!("{times:.1}x")
    } else {
        format!("{}x", py_round0(times).min(999))
    }
}

/// `s[:n]` of a text (characters, not bytes).
pub fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Where each name stands among a Python table's rows (the header and the Total row left out), read by its first 11
/// characters: Python sorts a set, so channels with equal counts come in the set's order, which changes from run to
/// run. The shadow takes that order from the table Python wrote; every other order is its own.
pub fn table_order(table: &str) -> Vec<String> {
    let rows: Vec<&str> = table.lines().collect();
    if rows.len() < 2 {
        return Vec::new();
    }
    rows[1..rows.len() - 1]
        .iter()
        .map(|r| head(r, 11).trim_end().to_string())
        .collect()
}

/// The place of `name` in `order` (by its first 11 characters), for ties; unknown names last.
pub fn tie_place(order: &[String], name: &str) -> usize {
    let short = head(name, 11);
    let short = short.trim_end();
    order.iter().position(|o| o == short).unwrap_or(usize::MAX)
}

/// An order list line as the summary reads it (LINE_FIELDS), with its recorded JSON.
#[derive(Debug, Clone)]
pub struct Line {
    pub day: NaiveDate,
    pub ordered: NaiveDateTime,
    pub channel: String,
    pub qty: i64,
    pub status: String,
    pub sla: Option<NaiveDateTime>,
    pub raw: Value,
}

impl Line {
    fn of(v: &Value) -> Result<Self> {
        Ok(Self {
            day: parse_date(&as_text(&v["day"])).context("day")?,
            ordered: parse_time(&as_text(&v["ordered"])).context("ordered")?,
            channel: as_text(&v["channel"]),
            qty: num_i64(&v["qty"]).context("qty")?,
            status: as_text(&v["status"]),
            sla: match &v["sla"] {
                Value::Null => None,
                t => Some(parse_time(&as_text(t)).context("sla")?),
            },
            raw: v.clone(),
        })
    }
}

pub fn lines_of(v: &Value) -> Result<Vec<Line>> {
    v.as_array().context("a list of lines")?.iter().map(Line::of).collect()
}

/// The order days read: the last SLA_ORDER_DAYS days and the same weekday last week, sorted.
pub fn order_days(today: NaiveDate, n: i64) -> Vec<NaiveDate> {
    let before = today - Duration::days(7);
    let mut days: Vec<NaiveDate> = (0..n.max(0)).map(|i| today - Duration::days(i)).collect();
    days.push(before);
    days.sort();
    days.dedup();
    days
}

/// `sale_table`: (the table, today's units, today's cancelled units). `order` is Python's table order for ties.
pub fn sale_table(
    lines: &[Line],
    chans: &HashMap<String, String>,
    today: NaiveDate,
    before: NaiveDate,
    until: NaiveDateTime,
    order: &[String],
) -> (String, i64, i64) {
    let cut = until.time();
    let mut names: Vec<String> = Vec::new();
    let mut units: HashMap<(String, NaiveDate), i64> = HashMap::new();
    let mut cancel = 0;
    for l in lines {
        if (l.day != today && l.day != before) || l.ordered.time() > cut {
            continue;
        }
        let name = chans.get(&l.channel).cloned().unwrap_or_else(|| l.channel.clone());
        if !names.contains(&name) {
            names.push(name.clone());
        }
        *units.entry((name, l.day)).or_default() += l.qty;
        if l.day == today && CANCELLED.is_match(&l.status) {
            cancel += l.qty;
        }
    }
    let get = |c: &str, d: NaiveDate| units.get(&(c.to_string(), d)).copied().unwrap_or(0);
    names.sort_by_key(|c| (-get(c, today), tie_place(order, c)));
    let mut rows = vec![format!(
        "{:<11}{:>6}{:>6}{:>5}",
        "Channel",
        today.format("%d%b").to_string(),
        before.format("%d%b").to_string(),
        "\u{b1}"
    )];
    let (mut t_now, mut t_before) = (0, 0);
    for c in &names {
        let (now, prev) = (get(c, today), get(c, before));
        t_now += now;
        t_before += prev;
        rows.push(format!(
            "{:<11}{now:>6}{prev:>6}{:>5}",
            head(c, 11),
            change_cell(now, prev)
        ));
    }
    rows.push(format!(
        "{:<11}{t_now:>6}{t_before:>6}{:>5}",
        "Total",
        change_cell(t_now, t_before)
    ));
    (rows.join("\n"), t_now, cancel)
}

/// `_local_day`: GitHub's time plus 5:30, its day (the time's own wall clock, as Python adds to it).
pub fn local_day(started: &Value) -> Result<Option<NaiveDate>> {
    let text = as_text(started);
    if text.is_empty() {
        return Ok(None);
    }
    let fixed = text.replace('Z', "+00:00");
    let wall = DateTime::parse_from_rfc3339(&fixed)
        .map(|t| t.naive_local())
        .ok()
        .or_else(|| parse_time(&fixed.replacen('T', " ", 1)).filter(|_| fixed.len() >= 10));
    match wall {
        Some(t) => Ok(Some((t + Duration::minutes(330)).date())),
        None => bail!("{text} is not a time"),
    }
}

/// The workflows the summary watches: the run's own list (evening/pipeline.py BOTS, recorded since 15 Dec 2026, kept
/// in step with the workflows by hand, so a setting, not a rule), else this build's copy.
pub fn watched_of(b: &Bundle) -> Vec<(String, String)> {
    b.get("bots")
        .ok()
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_else(|| BOTS.iter().map(|(w, n)| (w.to_string(), n.to_string())).collect())
}

/// One bot's runs today: (name, runs done, failed, failed run links).
pub type BotRuns = (String, usize, usize, Vec<String>);

/// `runs_today` on GitHub's recorded answers (`[[workflow, runs or None], ...]`).
pub fn runs_today(
    bots: &[(String, String)],
    github: &[(String, Option<Vec<Value>>)],
    today: NaiveDate,
) -> Vec<BotRuns> {
    let mut out = Vec::new();
    for (wf, name) in bots {
        let Some((_, Some(got))) = github.iter().find(|(w, _)| w == wf) else {
            continue;
        };
        let mut runs = Vec::new();
        let mut broken = false;
        for r in got {
            match local_day(&r["started"]) {
                Ok(d) => {
                    if d == Some(today) {
                        runs.push(r);
                    }
                }
                Err(_) => broken = true,
            }
        }
        if broken {
            continue;
        }
        let done: Vec<&&Value> = runs
            .iter()
            .filter(|r| r["status"].as_str() == Some("completed"))
            .collect();
        let failed: Vec<&&Value> = done
            .iter()
            .copied()
            .filter(|r| !matches!(r["conclusion"].as_str(), Some("success" | "skipped" | "cancelled")))
            .collect();
        if !done.is_empty() {
            out.push((
                name.to_string(),
                done.len(),
                failed.len(),
                failed.iter().map(|r| py_str(&r["url"])).collect(),
            ));
        }
    }
    out
}

/// The model's input (the facts it is given).
pub fn facts(table: &str, cancel: i64, risk: usize, over: usize, bots: &[BotRuns]) -> String {
    let runs: usize = bots.iter().map(|b| b.1).sum();
    let failed: usize = bots.iter().map(|b| b.2).sum();
    let mut out = format!(
        "Sale so far today vs last week same time:\n{table}\nCancelled today {cancel}\nDue today not ready to ship \
         {risk}, SLA passed {over}\nBots: {} bots, {runs} runs in all, {failed} failed\n",
        bots.len()
    );
    out.push_str(
        &bots
            .iter()
            .map(|(n, k, f, _)| format!("{n}: {k} runs, {f} failed"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    out
}

/// The Telegram text.
#[allow(clippy::too_many_arguments)]
pub fn text(
    now: NaiveDateTime,
    table: &str,
    total: i64,
    cancel: i64,
    risk: usize,
    over: usize,
    bots: &[BotRuns],
    note_html: &str,
) -> String {
    let today = now.date();
    let before = today - Duration::days(7);
    let mut out = vec![
        format!("\u{1f319} <b>Evening summary \u{b7} {}</b>", today.format("%a %d %b")),
        String::new(),
        format!(
            "<b>Sale so far</b> (units by {}, against last {} at the same time)",
            now.format("%I:%M %p"),
            before.format("%a")
        ),
        format!("<pre>{}</pre>", esc(table)),
        format!(
            "Cancelled today: {cancel}{}",
            if total != 0 {
                format!(" ({}%)", (cancel * 100).div_euclid(total))
            } else {
                String::new()
            }
        ),
        String::new(),
        format!("<b>Due today, not ready to ship:</b> {risk} (SLA passed {over})"),
        String::new(),
        "<b>Bots today</b>".into(),
    ];
    if bots.is_empty() {
        out.push("no runs found".into());
    }
    for (n, k, f, _) in bots {
        out.push(format!(
            "{} {}: {k} run{}{}",
            if *f > 0 { "\u{274c}" } else { "\u{2705}" },
            esc(n),
            if *k != 1 { "s" } else { "" },
            if *f > 0 { format!(", {f} failed") } else { String::new() }
        ));
    }
    for u in bots.iter().flat_map(|b| b.3.iter()).take(5) {
        out.push(format!("<a href=\"{u}\">failed run</a>"));
    }
    if !note_html.is_empty() {
        out.push(String::new());
        out.push(format!("\u{1f9e0} <b>Ultron's take</b>\n{note_html}"));
    }
    out.join("\n")
}

fn github_of(b: &Bundle) -> Result<Vec<(String, Option<Vec<Value>>)>> {
    let Some(list) = b.value("github").as_array() else {
        return Ok(Vec::new());
    };
    list.iter()
        .map(|p| {
            let p = p.as_array().context("github entry")?;
            let wf = as_text(p.first().context("workflow")?);
            let runs = p.get(1).and_then(Value::as_array).cloned();
            Ok((wf, runs))
        })
        .collect()
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("evening");
    let now = b.time("now")?;
    let today = now.date();
    let before = today - Duration::days(7);
    let env = b.value("env").clone();
    r.same_value(
        "order days",
        b.get("days")?,
        &json!(
            order_days(today, num(&env, "SLA_ORDER_DAYS", 8))
                .iter()
                .map(|d| d.format("%Y-%m-%d").to_string())
                .collect::<Vec<_>>()
        ),
    );
    let lines = lines_of(b.get("lines")?)?;
    let chans: HashMap<String, String> = b
        .get("chans")?
        .as_object()
        .context("chans")?
        .iter()
        .map(|(k, v)| (k.clone(), as_text(v)))
        .collect();
    let py_table = b.text("table")?;
    let (table, total, cancel) = sale_table(&lines, &chans, today, before, now, &table_order(&py_table));
    r.same_text("sale table", &py_table, &table);
    r.same_value(
        "units and cancels today",
        &json!([b.get("total")?, b.get("cancel")?]),
        &json!([total, cancel]),
    );
    let carriers: Vec<sla::Line> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| sla::Line {
            channel: l.channel.clone(),
            order: l.raw["order"].clone(),
            awb: Value::Null,
            status: l.status.clone(),
            sla: l.sla,
            qty: json!(l.qty),
            skus: json!(i),
        })
        .collect();
    let risk: Vec<&Line> = sla::at_risk(&carriers, now)
        .iter()
        .filter_map(|c| c.skus.as_u64().and_then(|i| lines.get(usize::try_from(i).ok()?)))
        .collect();
    r.same_value(
        "due today, not ready to ship",
        b.get("risk")?,
        &Value::Array(risk.iter().map(|l| l.raw.clone()).collect()),
    );
    let over = risk.iter().filter(|l| l.sla.is_some_and(|s| s < now)).count();
    let github = github_of(b)?;
    let watched = watched_of(b);
    r.same_value(
        "workflows read",
        &json!(github.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>()),
        &json!(watched.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>()),
    );
    let bots = runs_today(&watched, &github, today);
    if b.has("facts") {
        r.same_text(
            "model input",
            &b.text("facts")?,
            &facts(&table, cancel, risk.len(), over, &bots),
        );
    }
    let note = b.value("note_html").as_str().unwrap_or_default();
    r.same_text(
        "Telegram report",
        &b.text("text")?,
        &text(now, &table, total, cancel, risk.len(), over, &bots, note),
    );
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_cells_as_python() {
        assert_eq!(change(10, 0), "new");
        assert_eq!(change(0, 0), "-");
        assert_eq!(change(15, 10), "+50%");
        assert_eq!(change(0, 10), "-100%");
        assert_eq!(change(10, 10), "+0%");
        assert_eq!(change(5, 200), "-98%");
        assert_eq!(change(1, 8), "-88%");
        assert_eq!(change_cell(42, 10), "4.2x");
        assert_eq!(change_cell(0, 10), "0.0x");
        assert_eq!(change_cell(200, 10), "20x");
        assert_eq!(change_cell(99_999, 1), "999x");
        assert_eq!(change_cell(19, 10), "+90%");
    }

    #[test]
    fn github_days_in_ist() {
        let d = |s: &str| local_day(&json!(s)).ok().flatten();
        assert_eq!(d("2026-12-14T18:29:59Z"), NaiveDate::from_ymd_opt(2026, 12, 14));
        assert_eq!(d("2026-12-14T18:30:00Z"), NaiveDate::from_ymd_opt(2026, 12, 15));
        assert_eq!(d("2026-12-14T20:00:00+05:30"), NaiveDate::from_ymd_opt(2026, 12, 15));
        assert_eq!(local_day(&Value::Null).ok().flatten(), None);
        assert!(local_day(&json!("yesterday")).is_err());
    }

    #[test]
    fn ties_take_python_table_order() {
        let order = table_order(
            "Channel     15Dec 08Dec    \u{b1}\nAjio            1     0  new\nFlipkart Bi     1     0  new\nTotal           2     0  new",
        );
        assert_eq!(order, ["Ajio", "Flipkart Bi"]);
        assert_eq!(tie_place(&order, "Flipkart Bindal Two"), 1);
        assert_eq!(tie_place(&order, "Amazon"), usize::MAX);
    }
}
