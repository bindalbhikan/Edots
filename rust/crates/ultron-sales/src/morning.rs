//! Morning report (Python `src/ultron/workings/morning/pipeline.py`): yesterday's units per channel against the same
//! weekday a week before, the cancels and the sudden-drop alerts, as the Telegram text. The counts are what the Python
//! run read (OMSGuru, Flipkart FBF, Myntra SJIT); the model's lines are taken as Python wrote them.

use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde_json::Value;
use ultron_core::telegram::esc;
use ultron_workings::ajio_tat::bundle::Bundle;

use crate::compare::Report;
use crate::py::{self, head, round_half_even};

pub const ORDER: [&str; 13] = [
    "Myntra MAIN",
    "Myntra PPMP",
    "Myntra DBCC",
    "Myntra FMCC",
    "SJIT",
    "Ajio",
    "Flipkart",
    "FBF",
    "Amazon",
    "Amazon SC",
    "COCOBLU",
    "Meesho",
    "Nykaa",
];

/// {line: {day: units}}, in the order Python built it.
pub type Counts = Vec<(String, HashMap<NaiveDate, i64>)>;

fn get(counts: &HashMap<NaiveDate, i64>, d: NaiveDate) -> i64 {
    counts.get(&d).copied().unwrap_or(0)
}

pub fn change(now: i64, before: i64) -> String {
    if before == 0 {
        return if now != 0 { "new" } else { "-" }.into();
    }
    #[allow(clippy::cast_precision_loss)]
    let pct = round_half_even((now - before) as f64 * 100.0 / before as f64);
    format!("{pct:+}%")
}

/// `change` in at most 4 characters: a rise of 100% or more as a multiple ("4.2x").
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
        format!("{}x", round_half_even(times).min(999))
    }
}

fn sort_key(n: &str) -> (usize, String) {
    (ORDER.iter().position(|o| *o == n).unwrap_or(ORDER.len()), n.to_string())
}

pub fn table(
    gross: &Counts,
    canc: &HashMap<String, HashMap<NaiveDate, i64>>,
    day: NaiveDate,
    before: NaiveDate,
) -> String {
    let mut lines: Vec<&(String, HashMap<NaiveDate, i64>)> = gross.iter().collect();
    lines.sort_by_key(|(n, _)| sort_key(n));
    let mut out = vec![format!(
        "{:<11}{:>6}{:>6}{:>5}",
        "Channel",
        day.format("%d%b").to_string(),
        before.format("%d%b").to_string(),
        "\u{b1}"
    )];
    let (mut tot_now, mut tot_before, mut tot_cancel) = (0i64, 0i64, 0i64);
    for (n, v) in lines {
        let (now, prev) = (get(v, day), get(v, before));
        if now == 0 && prev == 0 {
            continue;
        }
        tot_now += now;
        tot_before += prev;
        tot_cancel += canc.get(n).map_or(0, |c| get(c, day));
        out.push(format!(
            "{:<11}{now:>6}{prev:>6}{:>5}",
            head(n, 11),
            change_cell(now, prev)
        ));
    }
    out.push(format!(
        "{:<11}{tot_now:>6}{tot_before:>6}{:>5}",
        "Total",
        change_cell(tot_now, tot_before)
    ));
    let pct = if tot_now != 0 {
        format!(" ({}%)", py::floor_div(tot_cancel * 100, tot_now))
    } else {
        String::new()
    };
    format!(
        "<pre>{}</pre>\nCancelled yesterday: <b>{tot_cancel}</b>{pct}",
        esc(&out.join("\n"))
    )
}

/// Sudden-drop alerts: a channel that sold `least`+ units on the same weekday last week and nothing yesterday, or fell
/// by `pct` % or more.
pub fn drops(gross: &Counts, day: NaiveDate, before: NaiveDate, least: i64, pct: i64) -> Vec<String> {
    let mut lines: Vec<&(String, HashMap<NaiveDate, i64>)> = gross.iter().collect();
    lines.sort_by_key(|(_, v)| -get(v, before)); // stable, as Python's sorted
    let mut out = Vec::new();
    for (n, v) in lines {
        let (now, prev) = (get(v, day), get(v, before));
        if prev < least {
            continue;
        }
        if now == 0 {
            out.push(format!(
                "\u{1f534} {n}: no sale yesterday ({prev} on {}) - check the listing / account",
                before.format("%a")
            ));
        } else if (prev - now) * 100 >= pct * prev {
            #[allow(clippy::cast_precision_loss)]
            let down = round_half_even((prev - now) as f64 * 100.0 / prev as f64);
            out.push(format!("\u{26a0}\u{fe0f} {n}: down {down}% ({prev} \u{2192} {now})"));
        }
    }
    out
}

pub fn body(
    gross: &Counts,
    canc: &HashMap<String, HashMap<NaiveDate, i64>>,
    day: NaiveDate,
    before: NaiveDate,
    least: i64,
    pct: i64,
) -> String {
    let mut body = table(gross, canc, day, before);
    let alerts = drops(gross, day, before, least, pct);
    if !alerts.is_empty() {
        body.push_str("\n\n");
        body.push_str(&alerts.iter().map(|a| esc(a)).collect::<Vec<_>>().join("\n"));
    }
    body
}

pub fn text(day: NaiveDate, before: NaiveDate, body: &str, note_html: &str, notes: &[String]) -> String {
    let mut lines = vec![
        format!(
            "\u{2600}\u{fe0f} <b>Morning report \u{b7} {}</b>",
            day.format("%a %d %b")
        ),
        format!(
            "<i>yesterday vs last {} ({}), units</i>",
            before.format("%a"),
            before.format("%d %b")
        ),
        String::new(),
        body.to_string(),
    ];
    if !note_html.is_empty() {
        lines.push(String::new());
        lines.push(format!("\u{1f9e0} <b>Ultron's take</b>\n{note_html}"));
    }
    if !notes.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "\u{26a0}\u{fe0f} {}",
            notes
                .iter()
                .map(|n| esc(n))
                .collect::<Vec<_>>()
                .join("\n\u{26a0}\u{fe0f} ")
        ));
    }
    lines.join("\n")
}

fn day_counts(v: &Value) -> HashMap<NaiveDate, i64> {
    v.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, n)| Some((py::date(&Value::String(k.clone()))?, py::int(n)?)))
                .collect()
        })
        .unwrap_or_default()
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("morning");
    let day = b.get("day").and_then(py::date).context("day")?;
    let before = b.get("before").and_then(py::date).context("before")?;
    let gross: Counts = b
        .get("gross")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    Some((p.first()?.as_str()?.to_string(), day_counts(p.get(1)?)))
                })
                .collect()
        })
        .unwrap_or_default();
    let canc: HashMap<String, HashMap<NaiveDate, i64>> = b
        .get("canc")
        .and_then(Value::as_object)
        .map(|o| o.iter().map(|(k, v)| (k.clone(), day_counts(v))).collect())
        .unwrap_or_default();
    let notes = b.strings("notes");
    let body = body(
        &gross,
        &canc,
        day,
        before,
        b.num("DROP_MIN_UNITS", 20),
        b.num("DROP_PCT", 40),
    );
    r.text(
        "table and alerts",
        b.get("body").and_then(Value::as_str).unwrap_or_default(),
        &body,
    );
    let note = b.get("note_html").and_then(Value::as_str).unwrap_or_default();
    r.text(
        "Telegram report",
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
        &text(day, before, &body, note, &notes),
    );
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_cells_fit_four_characters() {
        assert_eq!(change(10, 0), "new");
        assert_eq!(change(0, 0), "-");
        assert_eq!(change(15, 10), "+50%");
        assert_eq!(change(5, 10), "-50%");
        assert_eq!(change_cell(42, 10), "4.2x");
        assert_eq!(change_cell(200, 10), "20x");
        assert_eq!(change_cell(19, 10), "+90%");
    }
}
