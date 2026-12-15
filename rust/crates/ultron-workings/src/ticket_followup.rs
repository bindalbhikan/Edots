//! Ticket master and daily follow-up (workings/ticket_followup/pipeline.py) as a shadow: every portal ticket read into
//! a master row (Myntra SPF per account, AJIO Help Center), the merge with the last master (a ticket not read today
//! kept as it was, LAST FOLLOW-UP kept), which AJIO tickets get the fixed follow-up comment (open, read today, not too
//! old, our last word old enough, at most TICKET_OTHER_CAP), the owner's follow-up sheet (hand rows kept), the
//! SUMMARY / OPEN / ALL sheets and the follow-up sheet cell by cell with their column widths, and the Telegram text.
//! The portal answers (ticket lists, each ticket's detail, a failure) are what the Python run read; the workbooks are
//! compared with what Python wrote, read back. It posts no comment and writes nothing to Drive.

use std::cmp::Ordering;

use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;

use crate::reports_batch::num;
use crate::shadow_kit::{Bundle, Report, as_text, py_float_of, py_str};

pub const COLS: [&str; 14] = [
    "PORTAL",
    "ACCOUNT",
    "TYPE",
    "TICKET ID",
    "PARTICULAR",
    "ORDER ID",
    "RAISED ON",
    "LAST UPDATE",
    "AGE DAYS",
    "STATUS",
    "OPEN",
    "FOLLOWED UP BY",
    "LAST FOLLOW-UP",
    "CHECKED ON",
];
pub const SHEET_COLS: [&str; 5] = ["DATE", "PORTAL", "PARTICULAR", "TICKET ID", "STATUS"];
pub const SUMMARY_COLS: [&str; 7] = [
    "PORTAL",
    "ACCOUNT",
    "TYPE",
    "FOLLOWED UP BY",
    "TICKETS",
    "OPEN",
    "CHECKED ON",
];
const AJIO_CLOSED: [&str; 8] = [
    "RESOLVED",
    "CLOSED",
    "COMPLETED",
    "CANCELLED",
    "CANCELED",
    "REJECTED",
    "AUTO_CLOSED",
    "WITHDRAWN",
];
const MYNTRA_CLOSED: [&str; 3] = ["REJECT", "PAYMENT_COMPLETED", "CLOSED"];
const AJIO_YEARS_BACK: i64 = 2;
pub const BY_SPF: &str = "ajio-spf (Wed, Sat)";
pub const BY_PICKUP: &str = "ajio-tat (every 24 h)";
pub const BY_THIS: &str = "this run (every 24 h)";
pub const BY_HAND: &str = "by hand (no reply call known)";
/// portals/ajio.py PICKUP_NOT_DONE.
const PICKUP_NOT_DONE: &str = "PICKUP NOT DONE / SHIPMENT NOT SCANNING";
const MASTER: &str = "TICKET MASTER.xlsx";
const SHEET: &str = "TICKET FOLLOWUP SHEET.xlsx";

/// A row: its values by column name, in the order they were set (a Python dict).
pub type Row = Vec<(String, Value)>;

fn get<'a>(r: &'a Row, key: &str) -> &'a Value {
    r.iter().find(|(k, _)| k == key).map_or(&Value::Null, |(_, v)| v)
}

fn set(r: &mut Row, key: &str, v: Value) {
    match r.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = v,
        None => r.push((key.to_string(), v)),
    }
}

fn row_json(r: &Row) -> Value {
    Value::Object(r.iter().cloned().collect::<Map<String, Value>>())
}

fn rows_json(rows: &[Row]) -> Value {
    Value::Array(rows.iter().map(row_json).collect())
}

fn row_of(v: &Value) -> Result<Row> {
    Ok(v.as_object()
        .context("a row")?
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect())
}

fn rows_of(v: &Value) -> Result<Vec<Row>> {
    v.as_array().context("a list of rows")?.iter().map(row_of).collect()
}

/// Python truthiness of a recorded value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str(v or "")`.
fn str_or_empty(v: &Value) -> String {
    if truthy(v) { py_str(v) } else { String::new() }
}

/// `_s`: a value as pandas' astype(str) showed it: an empty one is "nan".
pub fn s_of(v: &Value) -> String {
    if v.is_null() { "nan".into() } else { py_str(v) }
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The first line of a text as Python's `splitlines()[0]` reads it ("" for an empty text).
pub fn first_line(s: &str) -> String {
    let breaks = [
        '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    s.split(|c| breaks.contains(&c)).next().unwrap_or("").to_string()
}

/// Python's `date.fromisoformat` for the texts a ticket gives (YYYY-MM-DD or YYYYMMDD).
fn digits(t: Option<&str>) -> Option<&str> {
    t.filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
}

pub fn iso_date(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    if s.len() == 10 && b[4] == b'-' && b[7] == b'-' {
        return NaiveDate::from_ymd_opt(
            digits(s.get(..4))?.parse().ok()?,
            digits(s.get(5..7))?.parse().ok()?,
            digits(s.get(8..))?.parse().ok()?,
        );
    }
    if s.len() == 8 && digits(Some(s)).is_some() {
        return NaiveDate::from_ymd_opt(s[..4].parse().ok()?, s[4..6].parse().ok()?, s[6..].parse().ok()?);
    }
    None
}

/// Python's `datetime.fromisoformat` for the forms portals write, the zone dropped (its wall time kept).
pub fn iso_time(text: &str) -> Option<NaiveDateTime> {
    let date_len = if text.len() >= 10 && text.as_bytes().get(4) == Some(&b'-') {
        10
    } else {
        8
    };
    let day = iso_date(text.get(..date_len)?)?;
    let rest = text.get(date_len..)?;
    let mut chars = rest.chars();
    let Some(_sep) = chars.next() else {
        return day.and_hms_opt(0, 0, 0);
    };
    let rest = chars.as_str();
    // the time ends where a zone starts
    let end = rest.find(['+', '-', 'Z']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(end);
    if !zone.is_empty() && !valid_zone(zone) {
        return None;
    }
    let (hms, frac) = match clock.split_once(['.', ',']) {
        Some((a, f)) => (a, Some(f)),
        None => (clock, None),
    };
    let parts: Vec<&str> = if hms.contains(':') {
        hms.split(':').collect()
    } else {
        (0..hms.len())
            .step_by(2)
            .map(|i| hms.get(i..(i + 2).min(hms.len())).unwrap_or(""))
            .collect()
    };
    if parts.is_empty()
        || parts.len() > 3
        || parts
            .iter()
            .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let n = |i: usize| parts.get(i).map_or(Some(0), |p| p.parse::<u32>().ok());
    let micro = match frac {
        None => 0,
        Some(f) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) && parts.len() == 3 => {
            let six: String = f.chars().chain(std::iter::repeat('0')).take(6).collect();
            six.parse().ok()?
        }
        Some(_) => return None,
    };
    let t = NaiveTime::from_hms_micro_opt(n(0)?, n(1)?, n(2)?, micro)?;
    Some(day.and_time(t))
}

fn valid_zone(zone: &str) -> bool {
    if zone == "Z" {
        return true;
    }
    let body = &zone[1..];
    let digits: String = body.chars().filter(|c| *c != ':').collect();
    !digits.is_empty()
        && digits.len().is_multiple_of(2)
        && digits.len() <= 6
        && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `_day`: YYYY-MM-DD of a portal's time, as it gives it.
fn day_of(v: &Value) -> String {
    head(&str_or_empty(v), 10)
}

/// `_myntra_day`: Myntra gives UTC; the day in IST (a time it cannot read: as it gives it).
pub fn myntra_day(v: &Value) -> String {
    let text = head(&py_str(v), 19);
    match NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S") {
        Ok(t) => (t + Duration::minutes(330)).format("%Y-%m-%d").to_string(),
        Err(_) => day_of(v),
    }
}

/// `_age`: days since raised, or "" when it is no date.
fn age(raised: &str, today: NaiveDate) -> Value {
    iso_date(raised).map_or(json!(""), |d| json!((today - d).num_days()))
}

pub fn myntra_rows(account: &str, tickets: &[Value], today: NaiveDate) -> Vec<Row> {
    tickets
        .iter()
        .map(|t| {
            let status = str_or_empty(&t["status"]);
            let raised = myntra_day(&t["createdOn"]);
            let open = if MYNTRA_CLOSED.contains(&status.as_str()) {
                "NO"
            } else {
                "YES"
            };
            vec![
                ("PORTAL".into(), json!("MYNTRA")),
                ("ACCOUNT".into(), json!(account)),
                ("TYPE".into(), json!("SPF")),
                ("TICKET ID".into(), json!(py_str(&t["ticketId"]))),
                ("PARTICULAR".into(), json!(str_or_empty(&t["issueCategory"]))),
                ("ORDER ID".into(), json!(str_or_empty(&t["orderId"]))),
                ("RAISED ON".into(), json!(raised)),
                ("LAST UPDATE".into(), json!(myntra_day(&t["lastModifiedOn"]))),
                ("AGE DAYS".into(), age(&raised, today)),
                ("STATUS".into(), json!(status)),
                ("OPEN".into(), json!(open)),
                ("FOLLOWED UP BY".into(), json!(BY_HAND)),
                ("CHECKED ON".into(), json!(today.format("%Y-%m-%d").to_string())),
            ]
        })
        .collect()
}

pub fn ajio_rows(tickets: &[Value], today: NaiveDate) -> Vec<Row> {
    tickets
        .iter()
        .map(|t| {
            let kind = str_or_empty(&t["ticketType"]).trim().to_uppercase();
            let sub = str_or_empty(&t["subCategory"]);
            let status = str_or_empty(&t["status"]);
            let raised = day_of(&t["createdDate"]);
            let by = if kind == "SPF" {
                BY_SPF
            } else if sub.to_uppercase() == PICKUP_NOT_DONE {
                BY_PICKUP
            } else {
                BY_THIS
            };
            let open = if AJIO_CLOSED.contains(&status.to_uppercase().as_str()) {
                "NO"
            } else {
                "YES"
            };
            vec![
                ("PORTAL".into(), json!("AJIO")),
                ("ACCOUNT".into(), json!("")),
                ("TYPE".into(), json!(kind)),
                ("TICKET ID".into(), json!(py_str(&t["ticketId"]))),
                (
                    "PARTICULAR".into(),
                    json!(head(&format!("{sub}: {}", str_or_empty(&t["subject"])), 200)),
                ),
                ("ORDER ID".into(), json!(str_or_empty(&t["orderId"]))),
                ("RAISED ON".into(), json!(raised)),
                ("LAST UPDATE".into(), json!(day_of(&t["lastUpdatedOn"]))),
                ("AGE DAYS".into(), age(&raised, today)),
                ("STATUS".into(), json!(status)),
                ("OPEN".into(), json!(open)),
                ("FOLLOWED UP BY".into(), json!(by)),
                ("CHECKED ON".into(), json!(today.format("%Y-%m-%d").to_string())),
            ]
        })
        .collect()
}

fn key(r: &Row) -> String {
    format!("{}|{}", s_of(get(r, "PORTAL")), s_of(get(r, "TICKET ID")))
}

fn project(r: &Row, cols: &[&str]) -> Row {
    cols.iter().map(|c| ((*c).to_string(), get(r, c).clone())).collect()
}

/// `merge`: the newest read of every ticket, a ticket not read today as it was; LAST FOLLOW-UP stays.
pub fn merge(old: &[Row], new: &[Row]) -> Vec<Row> {
    let mut last: Vec<(String, Value)> = Vec::new();
    for r in old {
        let k = key(r);
        let v = get(r, "LAST FOLLOW-UP").clone();
        match last.iter_mut().find(|(x, _)| *x == k) {
            Some(slot) => slot.1 = v,
            None => last.push((k, v)),
        }
    }
    let new: Vec<Row> = new
        .iter()
        .map(|r| {
            let mut r = r.clone();
            let k = key(&r);
            set(
                &mut r,
                "LAST FOLLOW-UP",
                last.iter()
                    .find(|(x, _)| *x == k)
                    .map_or(Value::Null, |(_, v)| v.clone()),
            );
            r
        })
        .collect();
    let fresh: Vec<String> = new.iter().map(key).collect();
    let kept: Vec<Row> = if !old.is_empty() && !new.is_empty() {
        old.iter().filter(|r| !fresh.contains(&key(r))).cloned().collect()
    } else {
        old.to_vec()
    };
    new.iter().chain(kept.iter()).map(|r| project(r, &COLS)).collect()
}

/// `due_followup`: our last word on the ticket (its creation, or our last comment) is `hours` old or more.
pub fn due_followup(ticket: &Value, seller: &str, now: NaiveDateTime, hours: i64) -> bool {
    let at = |v: &Value| iso_time(&head(&py_str(v), 26).replace('Z', "+00:00"));
    let mut times: Vec<NaiveDateTime> = ticket["comments"]
        .as_array()
        .map(|cs| {
            cs.iter()
                .filter(|c| {
                    str_or_empty(&c["authorType"]).to_uppercase() == "SELLER" || str_or_empty(&c["authorId"]) == seller
                })
                .filter_map(|c| at(&c["createdAt"]))
                .collect()
        })
        .unwrap_or_default();
    times.extend(at(&ticket["createdDate"]));
    match times.into_iter().max() {
        None => true,
        Some(last) => now - last >= Duration::hours(hours),
    }
}

/// `follow_up` on the recorded detail answers: (ticket ids followed up, problems).
pub fn follow_up(
    master: &[Row],
    today: NaiveDate,
    details: &[Value],
    seller: &str,
    now: NaiveDateTime,
    env: &Value,
) -> (Vec<String>, Vec<String>) {
    let most = num(env, "TICKET_OTHER_MAX_DAYS", 90);
    let cap = num(env, "TICKET_OTHER_CAP", 10);
    let hours = num(env, "TICKET_FOLLOWUP_HOURS", 22);
    let day = today.format("%Y-%m-%d").to_string();
    #[allow(clippy::cast_precision_loss)]
    let todo: Vec<String> = master
        .iter()
        .filter(|r| {
            get(r, "PORTAL").as_str() == Some("AJIO")
                && get(r, "OPEN").as_str() == Some("YES")
                && get(r, "FOLLOWED UP BY").as_str() == Some(BY_THIS)
                && get(r, "CHECKED ON").as_str() == Some(day.as_str())
                && py_float_of(get(r, "AGE DAYS")).is_some_and(|a| a <= most as f64)
        })
        .map(|r| s_of(get(r, "TICKET ID")))
        .collect();
    let (mut done, mut problems) = (Vec::new(), Vec::new());
    let mut at = 0;
    for tid in todo {
        if i64::try_from(done.len()).unwrap_or(i64::MAX) >= cap {
            break;
        }
        let entry = details.get(at).cloned().unwrap_or(Value::Null);
        at += 1;
        let failed_after = |at: usize| {
            details
                .get(at)
                .filter(|d| d.get("error").is_some() && as_text(&d["tid"]) == tid)
                .map(|d| as_text(&d["error"]))
        };
        if entry.get("error").is_some() {
            problems.push(format!(
                "AJIO {tid}: {}",
                head(&first_line(&as_text(&entry["error"])), 100)
            ));
            continue;
        }
        let ticket = &entry["ticket"];
        if !truthy(ticket) {
            problems.push(format!("AJIO {tid}: not read"));
        } else if AJIO_CLOSED.contains(&str_or_empty(&ticket["status"]).to_uppercase().as_str()) {
            continue;
        } else if due_followup(ticket, seller, now, hours) {
            match failed_after(at) {
                Some(err) => {
                    at += 1;
                    problems.push(format!("AJIO {tid}: {}", head(&first_line(&err), 100)));
                }
                None => done.push(tid),
            }
            continue;
        }
        if let Some(err) = failed_after(at) {
            at += 1;
            problems.push(format!("AJIO {tid}: {}", head(&first_line(&err), 100)));
        }
    }
    (done, problems)
}

/// `sheet_rows`: the owner's sheet (every open ticket, a ticket already on it with its status now, hand rows as
/// written; open first, then by date) and the number of hand rows still open.
pub fn sheet_rows(hand: &[Row], master: &[Row]) -> (Vec<Row>, usize) {
    let known: Vec<String> = master.iter().map(|r| s_of(get(r, "TICKET ID"))).collect();
    let ids: Vec<String> = hand.iter().map(|r| s_of(get(r, "TICKET ID"))).collect();
    let mut rows: Vec<(bool, Row)> = master
        .iter()
        .filter(|r| get(r, "OPEN").as_str() == Some("YES") || ids.contains(&s_of(get(r, "TICKET ID"))))
        .map(|r| {
            let portal = if get(r, "ACCOUNT").is_null() {
                get(r, "PORTAL").clone()
            } else {
                json!(format!("{} {}", py_str(get(r, "PORTAL")), py_str(get(r, "ACCOUNT"))).trim())
            };
            (
                get(r, "OPEN").as_str() == Some("YES"),
                vec![
                    ("DATE".into(), get(r, "RAISED ON").clone()),
                    ("PORTAL".into(), portal),
                    ("PARTICULAR".into(), get(r, "PARTICULAR").clone()),
                    ("TICKET ID".into(), json!(s_of(get(r, "TICKET ID")))),
                    ("STATUS".into(), get(r, "STATUS").clone()),
                ],
            )
        })
        .collect();
    let mut still = 0;
    for r in hand {
        if known.contains(&s_of(get(r, "TICKET ID"))) {
            continue;
        }
        let status = s_of(get(r, "STATUS")).trim().to_uppercase();
        let is_open = !(AJIO_CLOSED.contains(&status.as_str())
            || MYNTRA_CLOSED.contains(&status.as_str())
            || status == "DONE"
            || status == "SOLVED");
        still += usize::from(is_open);
        rows.push((is_open, project(r, &SHEET_COLS)));
    }
    rows.sort_by_key(|a| (!a.0, s_of(get(&a.1, "DATE"))));
    (rows.into_iter().map(|(_, r)| r).collect(), still)
}

/// `write_master`'s sheets: (SUMMARY rows, ALL rows newest first). OPEN is ALL's open rows.
pub fn master_sheets(master: &[Row]) -> (Vec<Row>, Vec<Row>) {
    let mut rows = master.to_vec();
    rows.sort_by_key(|r| std::cmp::Reverse(s_of(get(r, "RAISED ON")))); // stable: ties keep their order
    let mut groups: Vec<([Value; 4], Vec<&Row>)> = Vec::new();
    for r in &rows {
        let account = if get(r, "ACCOUNT").is_null() {
            json!("")
        } else {
            get(r, "ACCOUNT").clone()
        };
        let k = [
            get(r, "PORTAL").clone(),
            account,
            get(r, "TYPE").clone(),
            get(r, "FOLLOWED UP BY").clone(),
        ];
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, g)) => g.push(r),
            None => groups.push((k, vec![r])),
        }
    }
    let last = |v: &Value| (v.is_null(), if v.is_null() { String::new() } else { py_str(v) });
    groups.sort_by(|(a, _), (b, _)| {
        a.iter()
            .map(last)
            .collect::<Vec<_>>()
            .cmp(&b.iter().map(last).collect::<Vec<_>>())
    });
    let summary = groups
        .iter()
        .map(|(k, g)| {
            let checked =
                g.iter()
                    .map(|r| get(r, "CHECKED ON"))
                    .filter(|v| !v.is_null())
                    .fold(None::<&Value>, |m, v| match m {
                        Some(x) if py_str(x).cmp(&py_str(v)) != Ordering::Less => Some(x),
                        _ => Some(v),
                    });
            let open = g.iter().filter(|r| get(r, "OPEN").as_str() == Some("YES")).count();
            let mut row: Row = SUMMARY_COLS[..4]
                .iter()
                .map(|c| (*c).to_string())
                .zip(k.iter().cloned())
                .collect();
            row.push(("TICKETS".into(), json!(g.len())));
            row.push(("OPEN".into(), json!(open)));
            row.push(("CHECKED ON".into(), checked.cloned().unwrap_or(Value::Null)));
            row
        })
        .collect();
    (summary, rows)
}

/// A sheet as `_write` writes it and openpyxl reads it back: the header and each row's cells (an empty one None),
/// trailing empty rows left out.
pub fn cells(cols: &[&str], rows: &[Row]) -> Value {
    let mut out: Vec<Value> = vec![json!(cols)];
    for r in rows {
        out.push(Value::Array(
            cols.iter()
                .map(|c| match get(r, c) {
                    Value::Null => Value::Null,
                    Value::String(s) if s.is_empty() => Value::Null,
                    v @ (Value::Bool(_) | Value::Number(_)) => v.clone(),
                    v => json!(py_str(v)),
                })
                .collect(),
        ));
    }
    while out.len() > 1
        && out
            .last()
            .is_some_and(|r| r.as_array().is_some_and(|c| c.iter().all(Value::is_null)))
    {
        out.pop();
    }
    Value::Array(out)
}

/// Each column's width as `_write` sets it (the longest of the header and the first 199 rows plus 2, 10 to 60),
/// as xlsxwriter stores it (Calibri 11: 7 pixels a digit, 5 of padding).
pub fn widths(cols: &[&str], rows: &[Row]) -> Value {
    Value::Array(
        cols.iter()
            .map(|c| {
                let longest = std::iter::once(c.chars().count())
                    .chain(
                        rows.iter()
                            .take(199)
                            .map(|r| get(r, c))
                            .filter(|v| !v.is_null())
                            .map(|v| py_str(v).chars().count()),
                    )
                    .max()
                    .unwrap_or(0);
                let w = (longest + 2).clamp(10, 60);
                #[allow(clippy::cast_precision_loss)]
                let pixels = (w * 7 + 5) as f64;
                json!((pixels / 7.0 * 256.0).floor() / 256.0)
            })
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn text(
    today: NaiveDate,
    summary: &[Row],
    master: &[Row],
    hand_open: usize,
    done: usize,
    problems: &[String],
    dry: bool,
    no_upload: bool,
) -> String {
    let mut lines = vec![
        format!("\u{1f3ab} <b>Ticket follow-up</b> {}", today.format("%Y-%m-%d")),
        String::new(),
    ];
    for r in summary {
        if get(r, "OPEN").as_i64().unwrap_or(0) > 0 {
            let name = format!("{} {}", py_str(get(r, "PORTAL")), py_str(get(r, "ACCOUNT")));
            lines.push(format!(
                "<b>{}</b> {}: {} open \u{b7} {}",
                esc(name.trim()),
                esc(&py_str(get(r, "TYPE"))),
                get(r, "OPEN"),
                esc(&py_str(get(r, "FOLLOWED UP BY")))
            ));
        }
    }
    let open = master.iter().filter(|r| get(r, "OPEN").as_str() == Some("YES")).count();
    lines.push(format!(
        "\nTotal open: <b>{open}</b>{}",
        if hand_open > 0 {
            format!(" + {hand_open} added by hand")
        } else {
            String::new()
        }
    ));
    lines.push(format!(
        "Followed up in this run: <b>{done}</b>{}",
        if dry || no_upload {
            " (dry run, nothing posted)"
        } else {
            ""
        }
    ));
    lines.extend(problems.iter().take(12).map(|x| format!("\u{274c} {}", esc(x))));
    if no_upload {
        lines.push("\n<i>test run: Drive not changed</i>".into());
    } else {
        lines.push(format!("\n<i>Drive AGENT WORK: {MASTER}, {SHEET}</i>"));
    }
    lines.join("\n")
}

/// The last recorded answer for `account` (Myntra) or the only source (AJIO, `account` None).
fn answer<'a>(list: &'a [Value], account: Option<&str>) -> Option<&'a Value> {
    list.iter()
        .rev()
        .find(|e| account.is_none_or(|a| as_text(&e["account"]) == a))
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("ticket-followup");
    let today = b.date("today")?;
    let env = b.value("env").clone();
    let dry_run = b.value("dry_run").as_bool().unwrap_or(false);
    let no_upload = b.value("no_upload").as_bool().unwrap_or(false);
    let dry = dry_run || no_upload;
    let old = rows_of(b.get("old")?)?;
    let empty = Vec::new();
    let myntra = b.value("myntra").as_array().unwrap_or(&empty);
    let ajio = b.value("ajio").as_array().unwrap_or(&empty);

    let (mut fresh, mut problems) = (Vec::new(), Vec::new());
    for account in b.get("accounts")?.as_array().context("accounts")?.iter().map(as_text) {
        match answer(myntra, Some(&account)) {
            Some(e) if e.get("error").is_some() => problems.push(format!(
                "Myntra {account}: not read, last known rows kept ({})",
                head(&first_line(&as_text(&e["error"])), 90)
            )),
            Some(e) => fresh.extend(myntra_rows(
                &account,
                e["tickets"].as_array().map_or(&[][..], Vec::as_slice),
                today,
            )),
            None => problems.push(format!("Myntra {account}: no answer recorded")),
        }
    }
    let ajio_read = match answer(ajio, None) {
        Some(e) if e.get("error").is_some() => {
            problems.push(format!(
                "AJIO: not read, last known rows kept ({})",
                head(&first_line(&as_text(&e["error"])), 90)
            ));
            false
        }
        Some(e) => {
            let start = today - Duration::days(365 * AJIO_YEARS_BACK);
            r.same_value(
                "AJIO tickets asked for",
                &e["window"],
                &json!([
                    start.format("%Y-%m-%d").to_string(),
                    today.format("%Y-%m-%d").to_string()
                ]),
            );
            fresh.extend(ajio_rows(e["tickets"].as_array().map_or(&[][..], Vec::as_slice), today));
            true
        }
        None => false,
    };
    r.same_value("tickets read", b.get("fresh")?, &rows_json(&fresh));
    let mut master = merge(&old, &fresh);

    let (done, bad) = if ajio_read {
        let seller = b
            .value("seller")
            .as_array()
            .and_then(|s| s.last())
            .map(as_text)
            .unwrap_or_default();
        let details = b.value("details").as_array().cloned().unwrap_or_default();
        follow_up(&master, today, &details, &seller, b.time("now")?, &env)
    } else {
        (Vec::new(), Vec::new())
    };
    problems.extend(bad);
    if !dry {
        let day = today.format("%Y-%m-%d").to_string();
        for row in &mut master {
            if get(row, "PORTAL").as_str() == Some("AJIO") && done.contains(&s_of(get(row, "TICKET ID"))) {
                set(row, "LAST FOLLOW-UP", json!(day));
            }
        }
    }
    r.same_value("follow-ups posted", b.get("done")?, &json!(done));
    r.same_value("problems", b.get("problems")?, &json!(problems));
    r.same_value("master rows", b.get("master")?, &rows_json(&master));

    let hand = rows_of(b.get("hand")?)?;
    let (sheet, hand_open) = sheet_rows(&hand, &master);
    r.same_value(
        "follow-up sheet rows",
        &json!([b.get("sheet")?, b.get("hand_open")?]),
        &json!([rows_json(&sheet), hand_open]),
    );
    let (summary, all) = master_sheets(&master);
    r.same_value("summary", b.get("summary")?, &rows_json(&summary));
    if b.has("books") {
        let open: Vec<Row> = all
            .iter()
            .filter(|x| get(x, "OPEN").as_str() == Some("YES"))
            .cloned()
            .collect();
        let books = b.get("books")?;
        for (name, cols, rows) in [
            ("SUMMARY", &SUMMARY_COLS[..], &summary),
            ("OPEN", &COLS[..], &open),
            ("ALL", &COLS[..], &all),
            ("Sheet1", &SHEET_COLS[..], &sheet),
        ] {
            r.same_value(&format!("{name} sheet cells"), &books[name]["rows"], &cells(cols, rows));
            r.same_value(
                &format!("{name} sheet widths"),
                &books[name]["widths"],
                &widths(cols, rows),
            );
        }
    }
    if b.has("text") {
        r.same_text(
            "Telegram report",
            &b.text("text")?,
            &text(
                today,
                &summary,
                &master,
                hand_open,
                done.len(),
                &problems,
                dry_run,
                no_upload,
            ),
        );
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_as_python_reads_them() {
        let t = |s: &str| iso_time(s).map(|x| x.format("%Y-%m-%d %H:%M:%S%.6f").to_string());
        assert_eq!(
            t("2026-12-14T10:00:00+00:00").as_deref(),
            Some("2026-12-14 10:00:00.000000")
        );
        assert_eq!(
            t("2026-12-14T10:00:00.123+05").as_deref(),
            Some("2026-12-14 10:00:00.123000")
        );
        assert_eq!(t("2026-12-14 10:00").as_deref(), Some("2026-12-14 10:00:00.000000"));
        assert_eq!(t("2026-12-14").as_deref(), Some("2026-12-14 00:00:00.000000"));
        assert_eq!(t("20261214").as_deref(), Some("2026-12-14 00:00:00.000000"));
        assert_eq!(t("None"), None);
        assert_eq!(t("2026-12-14T25:00:00"), None);
        assert_eq!(myntra_day(&json!("2026-12-14T19:00:00.000Z")), "2026-12-15");
        assert_eq!(myntra_day(&json!(null)), "");
        assert_eq!(first_line("a\r\nb"), "a");
    }

    #[test]
    fn our_last_word_decides_a_follow_up() {
        let now = iso_time("2026-12-15T12:00:00").unwrap_or_default();
        let t = json!({"createdDate": "2026-12-14T10:00:00", "comments": [
            {"authorType": "seller", "createdAt": "2026-12-15T01:00:00Z"},
            {"authorType": "AGENT", "authorId": "9", "createdAt": "2026-12-15T11:00:00Z"}]});
        assert!(!due_followup(&t, "7", now, 22));
        assert!(due_followup(&t, "7", now, 11));
        assert!(due_followup(&json!({"comments": null}), "7", now, 22));
    }
}
