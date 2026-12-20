//! `ultron run morning`: the 10 AM morning report whole in Rust (workings/morning/pipeline.py). Yesterday's units per
//! channel against the same weekday a week before, with the cancels and the sudden-drop alerts, on Telegram with the
//! model's lines, and a short copy on WhatsApp. Nothing is written anywhere.
//!
//! What it reads: every OMSGuru channel's order list lines of the two days (the Myntra accounts apart, as
//! `channel_line` names them), Flipkart FBF's units from Seller Hub, and Myntra SJIT from the Seller_Orders_Report: the
//! report the 9 AM reports batch asked the partner portal for (nothing is asked for here; the saved MAIN login is read
//! from the worker and checked through Chrome's TLS, `MyntraPortal::live`) plus the reports dropped in the SJIT Drive
//! folder. A day no report holds in full is not a 0: SJIT is left out with a note. FBF or SJIT failing is a note, as in
//! Python; OMSGuru failing fails the run.
//!
//! The rules are the shadows': the table, the alerts and the text are `ultron_sales::morning`, the SJIT counts are the
//! sale shadow's `ultron_sales::sale::sjit` on the rows `ultron_workings::sjit_files` reads. Outward steps go through
//! [`Ctx`]: Telegram, WhatsApp and the renewed portal login saved back on the worker (held in a rehearsal).
//!
//! A rehearsal runs right after the Python run: it reads everything again (the Python run's day), asks no model and
//! waits at most [`REHEARSAL_SJIT_WAIT`] minutes for a report the Python run already waited for, then compares the day,
//! the counts, the notes, the table with its alerts and the whole text (with the Python run's model lines put in).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use chrono::{Local, NaiveDate, TimeDelta};
use serde_json::{Value, json};
use ultron_core::config::{csv_list, env, num};
use ultron_core::wire::Wire;
use ultron_portals::myntra_portal::{self as mp, MyntraPortal, PortalError, Report};
use ultron_portals::services::{self, Worker};
use ultron_sales::morning::{self, Counts};
use ultron_workings::listings::Names;
use ultron_workings::sjit_files;
use ultron_workings::stock_out::CANCELLED;

use crate::run::{Ctx, channel_names, model_note, omsguru, python_bundle};

/// {line: {day: cancelled units}}.
pub type Canc = HashMap<String, HashMap<NaiveDate, i64>>;
/// Units per day from one source (Python's Counter: a day not there is 0).
type Days = BTreeMap<NaiveDate, i64>;
/// What the partner portal gave: its report files and the days it fetched.
pub type Fetched = std::result::Result<(Vec<Report>, BTreeSet<NaiveDate>), PortalError>;

/// The longest a rehearsal waits for the 9 AM batch's SJIT report (minutes): the Python run before it already waited
/// SJIT_WAIT_MINUTES, and the rehearsal has REHEARSAL_TIMEOUT (25 minutes) for the whole run.
pub const REHEARSAL_SJIT_WAIT: i64 = 5;

/// Python `str(exc)[:n]`.
fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

fn ymd(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// Sets a line's counts in place (a line already there keeps its place, as a Python dict does), else adds it last.
fn put<T>(list: &mut Vec<(String, T)>, line: &str, value: T) {
    match list.iter_mut().find(|(n, _)| n == line) {
        Some(slot) => slot.1 = value,
        None => list.push((line.to_string(), value)),
    }
}

/// Python `oms_counts` on what `order_lines` read: (day, channel id, units, status) per order list line. Lines in the
/// order their (day, channel) first came (Python's Counter, then the dict built from it); each line's days only as
/// read; a channel with no name keeps its id, a blank id is "(blank)".
pub fn oms_counts<'a>(
    lines: impl IntoIterator<Item = (NaiveDate, &'a str, i64, &'a str)>,
    names: &BTreeMap<String, String>,
    cn: &Names,
) -> (Counts, Canc) {
    let mut keys: Vec<(NaiveDate, &str)> = vec![];
    let mut units: HashMap<(NaiveDate, &str), (i64, i64)> = HashMap::new();
    for (day, channel, qty, status) in lines {
        let e = units.entry((day, channel)).or_insert_with(|| {
            keys.push((day, channel));
            (0, 0)
        });
        e.0 += qty;
        if CANCELLED.is_match(status) {
            e.1 += qty;
        }
    }
    let mut gross: Counts = vec![];
    let mut canc: Canc = HashMap::new();
    for key in keys {
        let (qty, cancelled) = units[&key];
        let (day, chid) = key;
        let name = names
            .get(chid)
            .cloned()
            .unwrap_or_else(|| if chid.is_empty() { "(blank)".into() } else { chid.into() });
        let line = cn.line(&name);
        if !gross.iter().any(|(n, _)| *n == line) {
            gross.push((line.clone(), HashMap::new()));
        }
        if let Some((_, days)) = gross.iter_mut().find(|(n, _)| *n == line) {
            *days.entry(day).or_insert(0) += qty;
        }
        *canc.entry(line).or_default().entry(day).or_insert(0) += cancelled;
    }
    (gross, canc)
}

/// FBF's part (Python `run`): its two days on the line "FBF", or a note.
pub fn add_fbf(
    gross: &mut Counts,
    canc: &mut Canc,
    notes: &mut Vec<String>,
    read: std::result::Result<(Days, Days), String>,
    day: NaiveDate,
    before: NaiveDate,
) {
    match read {
        Ok((fg, fc)) => {
            let two = |c: &Days| {
                HashMap::from([
                    (before, c.get(&before).copied().unwrap_or(0)),
                    (day, c.get(&day).copied().unwrap_or(0)),
                ])
            };
            put(gross, "FBF", two(&fg));
            canc.insert("FBF".into(), two(&fc));
        }
        Err(e) => {
            eprintln!("WARNING FBF skipped: {e}");
            notes.push(format!("FBF not read ({})", cut(&e, 60)));
        }
    }
}

/// SJIT's part (Python `run`): its two days on the line "SJIT" when the reports hold both in full, else a note naming
/// the day missing; then the session alerts. A source that failed is a note (its alerts are not added, as in Python).
pub fn add_sjit(
    gross: &mut Counts,
    canc: &mut Canc,
    notes: &mut Vec<String>,
    read: std::result::Result<(Days, Days, BTreeSet<NaiveDate>), String>,
    alerts: Vec<String>,
    day: NaiveDate,
    before: NaiveDate,
) {
    match read {
        Ok((sg, sc, covered)) => {
            if covered.contains(&day) && covered.contains(&before) {
                let two = |c: &Days| {
                    HashMap::from([
                        (before, c.get(&before).copied().unwrap_or(0)),
                        (day, c.get(&day).copied().unwrap_or(0)),
                    ])
                };
                put(gross, "SJIT", two(&sg));
                canc.insert("SJIT".into(), two(&sc));
            } else {
                let missing = if covered.contains(&day) { before } else { day };
                notes.push(format!("SJIT report for {} not ready yet", missing.format("%d %b")));
            }
            notes.extend(alerts);
        }
        Err(e) => {
            eprintln!("WARNING SJIT skipped: {e}");
            notes.push(format!("SJIT not read ({})", cut(&e, 60)));
        }
    }
}

/// The rest of `sale/pipeline.py sjit_source` once the portal was asked: the portal's outcome (None: no working
/// login, or the day not over yet) and the dropped reports, counted by `sjit.parse` (the portal's report wins for its
/// lines; every day the portal fetched counts as covered).
pub fn sjit_counts(
    portal: Option<Fetched>,
    dropped: impl FnOnce() -> Result<Vec<Report>>,
    today: NaiveDate,
    notes: &mut Vec<String>,
    alerts: &mut Vec<String>,
) -> Result<(Days, Days, BTreeSet<NaiveDate>)> {
    let (mut files, mut fetched) = (vec![], BTreeSet::new());
    match portal {
        Some(Ok((f, got))) => (files, fetched) = (f, got),
        Some(Err(PortalError::SessionExpired(m))) => alerts.push(format!("Myntra portal session expired ({m})")),
        Some(Err(e)) => {
            eprintln!("WARNING SJIT portal fetch failed: {e}");
            notes.push(format!("SJIT portal fetch failed ({})", cut(&e.to_string(), 80)));
        }
        None => {}
    }
    match dropped() {
        Ok(more) => files.extend(more),
        Err(e) if files.is_empty() => return Err(e),
        Err(e) => eprintln!("WARNING SJIT drop folder not read: {e}"),
    }
    if files.is_empty() {
        bail!("no SJIT report file found");
    }
    let texts = sjit_files::texts(&files)?;
    let (gross, cancel, mut covered) = ultron_sales::sale::sjit(&json!({"today": ymd(today), "texts": texts}));
    covered.extend(fetched);
    Ok((gross, cancel, covered))
}

fn plain_wire() -> Option<Arc<dyn Wire>> {
    match ultron_core::wire::Live::new() {
        Ok(w) => Some(Arc::new(w)),
        Err(e) => {
            eprintln!("WARNING no network: {e}");
            None
        }
    }
}

/// portals/myntra.py `session_text` for MAIN: the login saved on the worker, else MYNTRA_SESSION_JSON, else the file
/// MYNTRA_SESSION_FILE (myntra_session.json in the project folder when unset).
fn session_text() -> String {
    let saved = plain_wire()
        .map(|w| services::myntra_session_read(&w, &Worker::from_env(), "MAIN"))
        .unwrap_or_default();
    if !saved.is_empty() {
        return saved;
    }
    let text = env("MYNTRA_SESSION_JSON", "");
    if !text.is_empty() {
        return text;
    }
    let file = env("MYNTRA_SESSION_FILE", "");
    let path = if file.is_empty() {
        ultron_core::config::project_root().join("myntra_session.json")
    } else {
        PathBuf::from(file)
    };
    std::fs::read_to_string(path).unwrap_or_default()
}

/// sale/pipeline.py `myntra_portal`: the partner portal on the saved login, checked; None (the reason in `alerts`
/// when the login is the trouble) when there is no working login. Any other failure of the check is an error.
fn myntra_portal(alerts: &mut Vec<String>) -> std::result::Result<Option<MyntraPortal>, PortalError> {
    let text = session_text();
    if text.is_empty() {
        println!("No Myntra session saved: SJIT only from dropped reports");
        return Ok(None);
    }
    let tz = mp::ist();
    let opened = mp::parse_session(&text, tz).and_then(|s| {
        let portal = MyntraPortal::live(&s)?;
        portal.check()?;
        Ok((s, portal))
    });
    let (session, portal) = match opened {
        Ok(p) => p,
        Err(PortalError::SessionExpired(m)) => {
            alerts.push(format!("Myntra portal session expired ({m})"));
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let now = chrono::Utc::now().with_timezone(&tz).naive_local();
    let warning = mp::expiry_warning(
        &session,
        num("MYNTRA_SESSION_WARN_DAYS", 3),
        now,
        num("MYNTRA_SESSION_LIFE_DAYS", 15),
        tz,
    );
    if !warning.is_empty() {
        alerts.push(warning);
    }
    Ok(Some(portal))
}

/// sale/sjit.py `files_from_drive`: the newest CSV / ZIP files of the SJIT drop folder (10 at most).
fn files_from_drive(folder: &str) -> Result<Vec<Report>> {
    const API: &str = "https://www.googleapis.com/drive/v3/files";
    let drive = ultron_core::drive::Drive::connect()?;
    let q = format!("'{folder}' in parents and trashed=false");
    let list = drive.get(
        API,
        &[
            ("q", q.as_str()),
            ("orderBy", "modifiedTime desc"),
            ("pageSize", "10"),
            ("fields", "files(id,name,modifiedTime)"),
            ("supportsAllDrives", "true"),
            ("includeItemsFromAllDrives", "true"),
        ],
        60,
    )?;
    if !list.ok() {
        bail!(
            "SJIT folder listing failed: HTTP {} {}",
            list.status,
            cut(&list.text(), 200)
        );
    }
    let mut out = vec![];
    for f in list.json()?["files"].as_array().cloned().unwrap_or_default() {
        let name = f["name"].as_str().unwrap_or_default().to_string();
        let lower = name.to_lowercase();
        if !(lower.ends_with(".csv") || lower.ends_with(".zip")) {
            continue;
        }
        let id = f["id"].as_str().unwrap_or_default();
        let d = drive.get(
            &format!("{API}/{id}"),
            &[("alt", "media"), ("supportsAllDrives", "true")],
            120,
        )?;
        if d.ok() {
            out.push((name, d.body));
        }
    }
    println!(
        "SJIT files read from Drive: {}",
        out.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
    );
    Ok(out)
}

/// The reports dropped by hand: the SJIT Drive folder (SJIT_DRIVE_FOLDER_ID), else the CSV / ZIP files of the local
/// folder SJIT_LOCAL_DIR (sjit/ in the project folder), newest first.
fn dropped_reports() -> Result<Vec<Report>> {
    let folder = env("SJIT_DRIVE_FOLDER_ID", "");
    if !folder.is_empty() {
        return files_from_drive(&folder);
    }
    let dir = env("SJIT_LOCAL_DIR", "");
    let dir = if dir.is_empty() {
        ultron_core::config::project_root().join("sjit")
    } else {
        PathBuf::from(dir)
    };
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .is_some_and(|x| x == "csv" || x == "zip")
        })
        .map(|p| {
            (
                std::fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH),
                p,
            )
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
        .into_iter()
        .map(|(_, p)| {
            Ok((
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                std::fs::read(&p)?,
            ))
        })
        .collect()
}

/// The renewed portal login put back on the worker (Python `mp.save_to_worker`): held in a rehearsal only, as
/// Python saves it with --no-telegram too. Never fails the run.
fn save_session(ctx: &Ctx, cookies: &[Value]) {
    if ctx.rehearse {
        ctx.hold(json!({"kind": "myntra-session", "account": "MAIN", "cookies": cookies.len()}));
        return;
    }
    if let Some(w) = plain_wire() {
        services::myntra_session_save(&w, &Worker::from_env(), cookies, "MAIN", Local::now().naive_local());
    }
}

/// `sjit_source(days, notes, alerts, ask=False)`: the 9 AM batch's portal report and the dropped reports.
fn sjit_source(
    ctx: &Ctx,
    days: [NaiveDate; 2],
    notes: &mut Vec<String>,
    alerts: &mut Vec<String>,
) -> Result<(Days, Days, BTreeSet<NaiveDate>)> {
    let today = Local::now().date_naive();
    let portal = myntra_portal(alerts)?;
    let fetched = match portal {
        Some(p) if days[1] < today => {
            let extra_from = days[1] - TimeDelta::days(num("SJIT_FETCH_DAYS", 30) - 1);
            let mut wait = num("SJIT_WAIT_MINUTES", 20);
            if ctx.rehearse {
                wait = wait.min(REHEARSAL_SJIT_WAIT);
            }
            #[allow(clippy::cast_precision_loss)]
            let got = p.reports(&days, Some(extra_from), wait as f64, 30.0, false);
            if let Ok((files, _)) = &got {
                let dir = ctx.dir.join("sale");
                if std::fs::create_dir_all(&dir).is_ok() {
                    for (name, data) in files {
                        std::fs::write(dir.join(name), data).ok();
                    }
                }
                save_session(ctx, &p.cookies());
            }
            Some(got)
        }
        _ => None,
    };
    sjit_counts(fetched, dropped_reports, today, notes, alerts)
}

/// Flipkart FBF's units of the two days (Python `fbf_source`).
fn fbf_source(days: [NaiveDate; 2]) -> std::result::Result<(Days, Days), String> {
    let client = ultron_portals::flipkart::FlipkartClient::live().map_err(|e| e.to_string())?;
    let locations = csv_list("FBF_LOCATIONS", "");
    let locations: Vec<&str> = locations.iter().map(String::as_str).collect();
    client.fbf_units(&days, &locations).map_err(|e| e.to_string())
}

/// Python `gross` as recorded (`rust_shadow.pairs`): [[line, {day: units}], ...] in the dict's order.
pub fn gross_json(gross: &Counts) -> Value {
    Value::Array(
        gross
            .iter()
            .map(|(n, d)| {
                json!([
                    n,
                    d.iter()
                        .map(|(k, v)| (ymd(*k), json!(v)))
                        .collect::<serde_json::Map<_, _>>()
                ])
            })
            .collect(),
    )
}

/// Python `canc` as recorded: {line: {day: cancelled units}}.
pub fn canc_json(canc: &Canc) -> Value {
    Value::Object(
        canc.iter()
            .map(|(n, d)| {
                (
                    n.clone(),
                    Value::Object(d.iter().map(|(k, v)| (ymd(*k), json!(v))).collect()),
                )
            })
            .collect(),
    )
}

/// The table without its HTML marks (the model's input and the WhatsApp copy).
pub fn plain(body: &str) -> String {
    body.replace("<pre>", "")
        .replace("</pre>", "")
        .replace("<b>", "")
        .replace("</b>", "")
}

/// workings/morning/pipeline.py `run`. `day`: `--day` (empty: yesterday); `no_comment`: `--no-comment`.
pub fn run(ctx: &Ctx, day: Option<&str>, no_comment: bool) -> Result<u8> {
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let day = match day.filter(|d| !d.is_empty()) {
        Some(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d")?,
        // a rehearsal reports on the Python run's day (a run just before midnight)
        None => bundle
            .as_ref()
            .and_then(|b| b["day"].as_str())
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .unwrap_or_else(|| Local::now().date_naive() - TimeDelta::days(1)),
    };
    let before = day - TimeDelta::days(7);
    ctx.fact("day", json!(ymd(day)));
    ctx.fact("before", json!(ymd(before)));

    let client = omsguru()?;
    let (lines, names) = client.order_lines(&[before, day], 80)?;
    let cn = channel_names()?;
    let (mut gross, mut canc) = oms_counts(
        lines
            .iter()
            .map(|l| (l.day, l.channel.as_str(), l.qty, l.status.as_str())),
        &names,
        &cn,
    );
    let mut notes: Vec<String> = vec![];
    add_fbf(
        &mut gross,
        &mut canc,
        &mut notes,
        fbf_source([before, day]),
        day,
        before,
    );
    let mut alerts: Vec<String> = vec![];
    // never asks Myntra itself: the 9 AM reports batch asks for the order report (owner, 16 Nov 2026)
    let sjit = sjit_source(ctx, [before, day], &mut notes, &mut alerts).map_err(|e| e.to_string());
    add_sjit(&mut gross, &mut canc, &mut notes, sjit, alerts, day, before);

    ctx.fact("gross", gross_json(&gross));
    ctx.fact("canc", canc_json(&canc));
    ctx.fact("notes", json!(notes));
    let body = morning::body(
        &gross,
        &canc,
        day,
        before,
        num("DROP_MIN_UNITS", 20),
        num("DROP_PCT", 40),
    );
    ctx.fact("body", json!(body));
    let plain = plain(&body);
    let note = if no_comment {
        String::new()
    } else {
        let input = format!(
            "Yesterday {}, compared with {}:\n{plain}",
            day.format("%a %d %b"),
            before.format("%a %d %b")
        );
        model_note(ctx, crate::prompts::MORNING, &input, 1500)
    };
    let note_html = if note.is_empty() {
        String::new()
    } else {
        ultron_core::llm::md(&note)
    };
    let text = morning::text(day, before, &body, &note_html, &notes);
    // the model's lines are never the same twice: a rehearsal asks no model and compares its text with the Python
    // run's lines put in
    let compared = match &bundle {
        Some(b) => morning::text(day, before, &body, b["note_html"].as_str().unwrap_or_default(), &notes),
        None => text.clone(),
    };
    ctx.fact("text", json!(compared));
    println!(
        "Morning report: {}",
        gross
            .iter()
            .map(|(n, d)| format!("{n}: {}", d.get(&day).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    ctx.send(&text)?;
    if !ctx.no_telegram {
        let short = format!(
            "\u{2600}\u{fe0f} Morning report, {} (units, vs last {})\n\n{plain}",
            day.format("%a %d %b"),
            before.format("%a")
        );
        whatsapp(ctx, &short);
    }
    Ok(0)
}

/// integrations/whatsapp.py `send` (CALLMEBOT_PHONE / CALLMEBOT_APIKEY): held in a rehearsal; never fails the run.
fn whatsapp(ctx: &Ctx, text: &str) {
    if ctx.rehearse {
        ctx.hold(json!({"kind": "whatsapp", "text": text}));
        return;
    }
    let (phone, key) = (env("CALLMEBOT_PHONE", ""), env("CALLMEBOT_APIKEY", ""));
    if phone.is_empty() || key.is_empty() {
        return;
    }
    ctx.outward();
    if let Some(w) = plain_wire() {
        services::whatsapp(&w, &phone, &key, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(v: &Value) -> NaiveDate {
        NaiveDate::parse_from_str(v.as_str().expect("date"), "%Y-%m-%d").expect("date")
    }

    fn reports(v: &Value) -> Vec<Report> {
        v.as_array()
            .expect("files")
            .iter()
            .map(|f| {
                (
                    f[0].as_str().expect("name").to_string(),
                    f[1].as_str().expect("text").as_bytes().to_vec(),
                )
            })
            .collect()
    }

    /// Four whole Python runs with only the outside services faked (rust/fixtures/golden/morning_run.json from
    /// rust/tools/golden.py): the same order list lines, Flipkart answer, portal outcome and dropped reports give the
    /// same counts, notes, table and text, word for word.
    #[test]
    fn same_as_the_python_runs() {
        let path = ultron_core::config::project_root().join("rust/fixtures/golden/morning_run.json");
        let cases: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json");
        for (name, b) in cases.as_object().expect("cases") {
            let i = &b["in"];
            let (day, before) = (date(&b["day"]), date(&b["before"]));
            let lines: Vec<(NaiveDate, String, i64, String)> = i["lines"]
                .as_array()
                .expect("lines")
                .iter()
                .map(|l| {
                    (
                        date(&l[0]),
                        l[1].as_str().expect("channel").to_string(),
                        l[2].as_i64().expect("qty"),
                        l[3].as_str().expect("status").to_string(),
                    )
                })
                .collect();
            let names: BTreeMap<String, String> = i["names"]
                .as_object()
                .expect("names")
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().expect("name").to_string()))
                .collect();
            let cn = Names::of(&i["channels"]);
            let (mut gross, mut canc) = oms_counts(
                lines.iter().map(|(d, c, q, s)| (*d, c.as_str(), *q, s.as_str())),
                &names,
                &cn,
            );
            let mut notes = vec![];
            let fbf = match i["fbf"].get("error") {
                Some(e) => Err(e.as_str().expect("error").to_string()),
                None => {
                    let n = |k: usize| i["fbf"][k].as_i64().expect("fbf");
                    let cancel: Days = if n(2) == 0 {
                        Days::new()
                    } else {
                        Days::from([(day, n(2))])
                    };
                    Ok((Days::from([(before, n(1)), (day, n(0))]), cancel))
                }
            };
            add_fbf(&mut gross, &mut canc, &mut notes, fbf, day, before);
            let mut alerts = vec![];
            if let Some(w) = i["warn"].as_str().filter(|w| !w.is_empty()) {
                alerts.push(w.to_string());
            }
            let portal = match i["portal"].get("error") {
                Some(e) if i["portal_session_expired"] == true => {
                    Err(PortalError::SessionExpired(e.as_str().expect("error").into()))
                }
                Some(e) => Err(PortalError::Failed(e.as_str().expect("error").into())),
                None => Ok((
                    reports(&i["portal"]["files"]),
                    i["portal"]["fetched"]
                        .as_array()
                        .expect("fetched")
                        .iter()
                        .map(date)
                        .collect(),
                )),
            };
            let dropped = || match i["dropped"].get("error") {
                Some(e) => Err(anyhow::anyhow!("{}", e.as_str().expect("error"))),
                None => Ok(reports(&i["dropped"])),
            };
            let sjit = sjit_counts(Some(portal), dropped, date(&i["today"]), &mut notes, &mut alerts)
                .map_err(|e| e.to_string());
            add_sjit(&mut gross, &mut canc, &mut notes, sjit, alerts, day, before);
            assert_eq!(gross_json(&gross), b["gross"], "{name}: gross");
            assert_eq!(canc_json(&canc), b["canc"], "{name}: canc");
            assert_eq!(json!(notes), b["notes"], "{name}: notes");
            let body = morning::body(&gross, &canc, day, before, 20, 40);
            assert_eq!(json!(body), b["body"], "{name}: body");
            let text = morning::text(day, before, &body, b["note_html"].as_str().unwrap_or_default(), &notes);
            assert_eq!(json!(text), b["text"], "{name}: text");
        }
    }

    #[test]
    fn a_line_set_again_keeps_its_place() {
        let mut list = vec![("A".to_string(), 1), ("FBF".to_string(), 2), ("B".to_string(), 3)];
        put(&mut list, "FBF", 9);
        put(&mut list, "SJIT", 4);
        assert_eq!(
            list.iter().map(|(n, v)| format!("{n}{v}")).collect::<Vec<_>>(),
            ["A1", "FBF9", "B3", "SJIT4"]
        );
        assert_eq!(cut("abcdef", 3), "abc");
        assert_eq!(plain("<pre>x</pre> <b>1</b>"), "x 1");
    }

    #[test]
    fn no_report_file_is_an_error() {
        let (mut notes, mut alerts) = (vec![], vec![]);
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).expect("day");
        let e = sjit_counts(None, || Ok(vec![]), today, &mut notes, &mut alerts).expect_err("no files");
        assert_eq!(e.to_string(), "no SJIT report file found");
        // the drop folder failing with a portal report in hand is only a warning
        let portal = Some(Ok((
            vec![("r.csv".to_string(), b"order line id\n".to_vec())],
            BTreeSet::new(),
        )));
        assert!(sjit_counts(portal, || bail!("Drive down"), today, &mut notes, &mut alerts).is_ok());
    }
}
