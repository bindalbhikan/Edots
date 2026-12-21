//! `edots-ops run ajio-tat` (workings/ajio_tat/pipeline.py, 5:30 PM daily): the AJIO dispatch TAT master. The master
//! (AJIO_TAT_MASTER.xlsx in the Drive folder TAT_DRIVE_FOLDER_ID) is read; OMSGuru's AJIO orders of the window and
//! the open pickups from before it are read; the AWBs whose pickup is not confirmed are tracked on the couriers'
//! sites (`ajio_tat::tracking`, Chrome's TLS); the shadow's rules build and merge the master; the ERP's label prints
//! and AJIO's order report (pickup times, customer order numbers) go in; the courier pickup tickets are raised or
//! followed up on AJIO (and the AJIO pickup form sent once a day per courier); the master is written
//! (`ajio_tat::book`) and put back on Drive, the Google Sheet rewritten (`ajio_tat::gsheet`) when it is set; the
//! TAT report, the courier scorecard (with the model's take) and the pickup pending message go to Telegram, the
//! numbers to the dashboard.
//!
//! A rehearsal runs after the Python run has raised its tickets and put its master on Drive. It starts from the
//! master as the Python run read it (bundle `old`, `old_as_of`) with the Python run's clocks, reads OMSGuru, the
//! couriers, the ERP and AJIO's order report itself, takes the Python run's ticket answers (`ticket_ids`,
//! `courier_check`, `followup_due` and the tickets it raised: asking again would find them raised) and compares
//! what it read, the master, the merge counts, the ticket decisions, the TAT report, the pickup pending message and
//! the summary with the Python run's bundle (`output/ajio_tat/shadow/bundle.json`). Nothing is raised, commented,
//! uploaded, written to the sheet or sent.
//!
//! Not in Rust (exit 2, Python runs it): a master kept elsewhere than the Drive folder (no TAT_DRIVE_FOLDER_ID,
//! `--no-drive`, `--seed-xlsx`, `--xlsx`), `--probe` and `--no-telegram` (Python still raises tickets and uploads
//! with it).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, TimeDelta};
use ops_core::config::{csv_list, env, num};
use ops_core::drive::{Drive, DriveFile, DriveFolder, XLSX};
use ops_core::telegram::esc;
use ops_core::xlsx::{Cell, read_grid, sheet_names};
use ops_portals::ajio::{AjioClient, AjioIds, PICKUP_NOT_DONE, pickup_payload};
use ops_portals::omsguru::{Client, HistRow, ORDER_COLS, OrderRow};
use ops_workings::ajio_tat::book::{self, normalize};
use ops_workings::ajio_tat::bundle::{self, Table};
use ops_workings::ajio_tat::gsheet::{self, MasterSheet};
use ops_workings::ajio_tat::outputs::{
    ScoreRules, TicketRec, courier_scorecard, dashboard_data, form_responses, pickup_followup_text,
    pickup_pending_blocks, pickup_ticket_file, pickup_ticket_report, pickup_ticket_text, pickup_tickets, py_str,
    ticket_ids,
};
use ops_workings::ajio_tat::reports::{summarize, telegram_report};
use ops_workings::ajio_tat::rules::{
    AjioLine, Dt, Row, ajio_wanted, apply_ajio_report, apply_erp_labels, apply_status, apply_tracking, awbs_to_track,
    build_report, complete_orders, day_start, dispatch_deadlines, fmt_time, merge_master, open_before,
};
use ops_workings::ajio_tat::tickets::{self, Decision, TicketRules};
use ops_workings::ajio_tat::tracking::{self, Job};
use ops_workings::stock_out::{self, Block};
use serde_json::{Map, Value, json};

use crate::run::{Ctx, model_note, python_bundle, send_report, send_report_with};
use crate::run_erp_oms_return::read_excel_text;

const MASTER_NAME: &str = "AJIO_TAT_MASTER.xlsx";
const FORM_LOG: &str = "AJIO_PICKUP_FORMS.json";
const FOLDER_SHOWN: &str = "AGENT WORK/AJIO/Ajio Daily Order Tat Check Working";
/// A text table: its columns and its rows (column -> cell).
type TextTable = (Vec<String>, Vec<Map<String, Value>>);
/// AWB -> (first label print, printed by).
type Labels = HashMap<String, (Option<String>, Option<String>)>;
/// The pickup ticket run's records and every order's pickup ticket ids.
type TicketRun = (Vec<TicketRec>, HashMap<String, Vec<String>>);

const AJIO_REPORT_COLS: [&str; 5] = [
    "Cust Order No",
    "FWD Seller Order NO",
    "FWD AWB",
    "Seller Invoice No",
    "Pickup Timestamp",
];

fn yes(name: &str) -> bool {
    ["1", "true", "yes"].contains(&env(name, "").to_lowercase().as_str())
}

/// A clock the Python run recorded (a rehearsal uses it), else now.
fn clock(bundle: &Option<Value>, key: &str) -> Dt {
    bundle
        .as_ref()
        .and_then(|b| b.get(key))
        .and_then(bundle::time)
        .unwrap_or_else(|| Local::now().naive_local())
}

/// `csv_list_of`: numbers split on spaces and commas, upper case, each once.
fn csv_list_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in text.split(|c: char| c.is_whitespace() || c == ',') {
        let t = t.to_uppercase();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// A row of the master as the bundle's `final` holds it (times as text, the flag a bool).
pub(crate) fn row_json(r: &Row) -> Value {
    use ops_workings::ajio_tat::rules::Cell as C;
    Value::Array(
        r.cells()
            .into_iter()
            .map(|(_, c)| match c {
                C::Text(v) => v.clone().map_or(Value::Null, Value::String),
                C::Time(v) => v.map_or(Value::Null, |t| json!(fmt_time(t))),
                C::Flag(v) => v.map_or(Value::Null, Value::Bool),
            })
            .collect(),
    )
}

/// OMSGuru's order lines as the shadow's table (the frame `fetch_orders` gives).
pub(crate) fn orders_table(rows: &[OrderRow]) -> Table {
    let columns: Vec<String> = ORDER_COLS.iter().map(|c| (*c).to_string()).collect();
    let rows = rows
        .iter()
        .map(|r| {
            vec![
                json!(r.input_identifier),
                json!(r.internal_order_id),
                json!(r.channel_order_id),
                json!(r.sub_order_internal_id),
                json!(r.sku_code),
                json!(r.qty),
                json!(r.item_status),
                json!(r.order_date),
                json!(r.invoice_date),
                json!(r.sla_date),
                json!(r.pack_log),
                json!(r.dispatch_log),
                json!(r.awb),
                json!(r.shipping_company),
                json!(r.warehouse),
                json!(r.payment_mode),
                json!(r.channel),
            ]
        })
        .collect();
    Table { columns, rows }
}

pub(crate) fn hist_table(rows: &[HistRow]) -> Table {
    Table {
        columns: vec!["Internal Order ID".into(), "Status".into(), "Timestamp".into()],
        rows: rows
            .iter()
            .map(|h| vec![json!(h.internal_order_id), json!(h.status), json!(h.timestamp)])
            .collect(),
    }
}

/// `read_master_xlsx`: the master's rows (its `_data` sheet) and its tracking time (`_meta`).
pub(crate) fn read_master(path: &Path) -> Result<(Vec<Row>, Option<Dt>)> {
    let (head, body) = read_excel_text(path, "_data")?;
    let rows = normalize(&head, &body);
    let as_of = read_grid(path, "_meta")
        .ok()
        .and_then(|g| match g.get(1).and_then(|r| r.first()) {
            Some(Cell::DateTime(t)) => Some(*t),
            Some(Cell::Date(d)) => d.and_hms_opt(0, 0, 0),
            Some(Cell::Text(s)) => ops_workings::ajio_tat::rules::parse_when(Some(s)),
            _ => None,
        });
    Ok((rows, as_of))
}

/// The AJIO client, logged in on first use (one login for the order report and the tickets).
#[derive(Default)]
struct Ajio {
    client: Option<AjioClient>,
}

impl Ajio {
    fn get(&mut self) -> Result<&AjioClient> {
        if self.client.is_none() {
            let mut c = AjioClient::live(&env("AJIO_USERNAME", ""), &env("AJIO_PASSWORD", ""))?;
            c.login().context("AJIO login")?;
            self.client = Some(c);
        }
        self.client.as_ref().context("AJIO client")
    }

    /// `ajio_order_report`: the Dropship order report for order dates first..last, read 30 days at a time, as one
    /// text table (the pieces' columns together).
    fn order_report(&mut self, first: NaiveDate, last: NaiveDate, work: &Path) -> Result<TextTable> {
        let client = self.get()?;
        let (mut cols, mut rows): (Vec<String>, Vec<Map<String, Value>>) = (Vec::new(), Vec::new());
        let mut a = first;
        let mut n = 0;
        while a <= last {
            let b = (a + TimeDelta::days(29)).min(last);
            let data = client.order_report_or_empty(a, b)?;
            if !data.is_empty() {
                n += 1;
                let path = work.join(format!("ajio_orders_{n}.xlsx"));
                std::fs::write(&path, &data)?;
                let sheet = sheet_names(&path)?
                    .first()
                    .cloned()
                    .context("AJIO order report has no sheet")?;
                let (head, body) = read_excel_text(&path, &sheet)?;
                for h in &head {
                    if !cols.contains(h) {
                        cols.push(h.clone());
                    }
                }
                for r in body {
                    rows.push(
                        head.iter()
                            .zip(r)
                            .map(|(h, v)| (h.clone(), v.map_or(Value::Null, Value::String)))
                            .collect(),
                    );
                }
            }
            a = b + TimeDelta::days(1);
        }
        Ok((cols, rows))
    }
}

fn field(r: &Map<String, Value>, k: &str) -> Option<String> {
    r.get(k).and_then(Value::as_str).map(String::from)
}

/// `seller_orders`: AJIO customer order numbers (FN... / EX...) as the seller order numbers OMSGuru knows, from the
/// AJIO order report of the last ORDERS_LOOKBACK_DAYS; other numbers as they are.
fn seller_orders(numbers: &[String], ajio: &mut Ajio, today: NaiveDate, work: &Path) -> Result<Vec<String>> {
    let is_cust = |n: &str| {
        let b = n.as_bytes();
        b.len() >= 10 && b[..2].iter().all(u8::is_ascii_uppercase) && b[2..].iter().all(u8::is_ascii_digit)
    };
    let cust: Vec<&String> = numbers.iter().filter(|n| is_cust(n)).collect();
    if cust.is_empty() {
        return Ok(numbers.to_vec());
    }
    let (_, rows) = ajio.order_report(today - TimeDelta::days(num("ORDERS_LOOKBACK_DAYS", 180)), today, work)?;
    let mut to_seller: HashMap<String, Option<String>> = HashMap::new();
    for r in &rows {
        if let Some(c) = field(r, "Cust Order No") {
            to_seller.entry(c).or_insert_with(|| field(r, "FWD Seller Order NO"));
        }
    }
    let missing: Vec<&str> = cust
        .iter()
        .filter(|n| !to_seller.contains_key(n.as_str()))
        .map(|n| n.as_str())
        .collect();
    if !missing.is_empty() {
        eprintln!("WARNING Not in the AJIO order report: {}", missing.join(", "));
    }
    let mut out: Vec<String> = numbers.iter().filter(|n| !is_cust(n)).cloned().collect();
    for n in cust {
        if let Some(s) = to_seller.get(n.as_str()) {
            out.push(s.clone().unwrap_or_else(|| "None".into()));
        }
    }
    Ok(out)
}

/// OMSGURU_WAREHOUSE_IDS, else every warehouse OMSGuru lists, else the current one (an empty id).
pub(crate) fn warehouse_ids(client: &Client) -> Result<Vec<String>> {
    let mut whs = csv_list("OMSGURU_WAREHOUSE_IDS", "");
    if whs.is_empty() {
        whs = client.warehouses()?.into_keys().collect();
    }
    if whs.is_empty() {
        whs.push(String::new());
    }
    Ok(whs)
}

/// OMSGuru `fetch_window`: every order of the window on the channels, warehouse by warehouse, the order pages opened
/// only for orders whose channel order id is not in `skip` (complete in the master). (lines, history, errors)
pub(crate) fn fetch_window(
    client: &Client,
    start: Dt,
    end: Dt,
    channels: &[String],
    whs: &[String],
    skip: &HashSet<String>,
) -> Result<(Vec<OrderRow>, Vec<HistRow>, Vec<String>)> {
    let (mut o, mut hist, mut errors) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen: HashSet<String> = HashSet::new();
    for wh in whs {
        if !wh.is_empty() {
            client.set_warehouse(wh)?;
        }
        let listed = client.list_orders(start, end, channels)?;
        let ids: Vec<String> = listed
            .iter()
            .filter(|(i, co)| !seen.contains(i) && !skip.contains(co))
            .map(|(i, _)| i.clone())
            .collect();
        seen.extend(listed.iter().map(|(i, _)| i.clone()));
        println!(
            "Warehouse {}: {} AJIO orders listed, {} complete in master (skipped), {} to open",
            if wh.is_empty() { "current" } else { wh },
            listed.len(),
            listed.len() - ids.len(),
            ids.len()
        );
        let (a, b, c) = client.fetch_orders(&ids);
        o.extend(a);
        hist.extend(b);
        errors.extend(c);
    }
    Ok((o, hist, errors))
}

/// `fetch_oms`: the window's AJIO orders, warehouse by warehouse (the order pages of orders the master has complete
/// left unopened), and the extra orders whatever their date. (lines, history, errors)
fn fetch_oms(
    start: Dt,
    end: Dt,
    skip: &HashSet<String>,
    extra: &[String],
    ajio: &mut Ajio,
    today: NaiveDate,
    work: &Path,
) -> Result<(Vec<OrderRow>, Vec<HistRow>, Vec<String>)> {
    let mut client = Client::from_env().context("OMSGuru")?;
    client.workers = usize::try_from(num("OMSGURU_WORKERS", 6)).unwrap_or(6).max(1);
    client.login().context("OMSGuru login")?;
    let channels = csv_list("AJIO_CHANNEL_IDS", "57285,34958");
    println!(
        "Listing AJIO orders {start} -> {end} (channels {})",
        channels.join(", ")
    );
    let whs = warehouse_ids(&client)?;
    let (mut o, mut hist, mut errors) = fetch_window(&client, start, end, &channels, &whs, skip)?;
    if !extra.is_empty() {
        let terms = seller_orders(extra, ajio, today, work)?;
        let mut ids: Vec<String> = Vec::new();
        for wh in &whs {
            if !wh.is_empty() {
                client.set_warehouse(wh)?;
            }
            for t in &terms {
                for i in client.search(t, "order")? {
                    if !ids.contains(&i) {
                        ids.push(i);
                    }
                }
            }
        }
        println!("--orders: {} numbers, {} OMSGuru orders found", extra.len(), ids.len());
        let (a, b, c) = client.fetch_orders(&ids);
        o.extend(a);
        hist.extend(b);
        errors.extend(c);
    }
    println!("{} AJIO order lines fetched", o.len());
    Ok((o, hist, errors))
}

/// An ERP value as Python's `str()` of what its client read (an ISO time is a datetime there).
fn erp_text(v: &Value) -> String {
    match v {
        Value::String(s) if s.len() >= 19 && s.as_bytes()[10] == b'T' && s[..4].chars().all(|c| c.is_ascii_digit()) => {
            s[..19].replacen('T', " ", 1)
        }
        other => py_str(other),
    }
}

/// `erp_labels`' read: AWB -> (first print, printed by) of the ERP's AJIO packing lines from `first`.
fn erp_label_prints(first: NaiveDate) -> Result<Labels> {
    let mut erp = ops_portals::erp::Erp::live()?;
    erp.login().context("ERP login")?;
    let mut labels: Labels = HashMap::new();
    for line in erp.packed("AJIO", first)? {
        let truthy = |k: &str| line.get(k).filter(|v| !v.is_null() && v.as_str() != Some(""));
        let awb = truthy("Order ID").map(py_str).unwrap_or_default().trim().to_uppercase();
        let Some(when) = truthy("Created On").or_else(|| truthy("Voucher Date")).map(erp_text) else {
            continue;
        };
        if awb.is_empty() {
            continue;
        }
        let by = truthy("Created By").map(erp_text).unwrap_or_default();
        let older = labels
            .get(&awb)
            .is_none_or(|(w, _)| when < w.clone().unwrap_or_default());
        if older {
            labels.insert(awb, (Some(when), Some(by)));
        }
    }
    Ok(labels)
}

/// The pickup ticket run's settings.
fn ticket_rules(track_days: i64) -> TicketRules {
    TicketRules {
        track_days,
        only_over: yes("TICKET_ONLY_OVER"),
        grace_hours: num("TICKET_GRACE_HOURS", 24),
        cap: num("TICKET_CAP", 200),
        follow_cap: num("TICKET_FOLLOWUP_CAP", 40),
    }
}

/// A decision as Python's record before the run acts on it (a follow-up starts as "already has ticket", a new
/// ticket with no result).
fn rec_of(d: &Decision, deadline: Option<Dt>) -> TicketRec {
    let result = match d.decision.as_str() {
        "raise" => String::new(),
        "follow-up" => "already has ticket".to_string(),
        other => other.to_string(),
    };
    TicketRec {
        order_id: d.order_id.clone(),
        awb: d.awb.clone(),
        courier: d.courier.clone(),
        deadline,
        ticket: d.ticket.clone(),
        result,
        cancelled: d.cancelled,
        courier_site: d.courier_site.clone(),
        new: None,
    }
}

fn short_error(prefix: &str, e: &anyhow::Error) -> String {
    format!("{prefix}{e}").chars().take(200).collect()
}

/// `raise_pickup_tickets`: one AJIO ticket per courier for the pickup pending orders neither AJIO's report nor the
/// courier's site shows picked, a follow-up comment on a courier ticket whose orders still wait. (the records, every
/// order's pickup ticket ids). A rehearsal takes the Python run's answers and raises nothing.
fn raise_tickets(
    ctx: &Ctx,
    rows: &[Row],
    now: Dt,
    dry: bool,
    ajio: &mut Ajio,
    bundle: &Option<Value>,
    track_days: i64,
) -> Result<TicketRun> {
    if env("AJIO_USERNAME", "").is_empty() {
        return Ok((Vec::new(), HashMap::new()));
    }
    let rules = ticket_rules(track_days);
    let replay = bundle.as_ref().filter(|b| b.get("ticket_ids").is_some());
    let (mut ids, courier_tickets): (HashMap<String, Vec<String>>, HashMap<String, Value>) = match replay {
        Some(b) => (
            bundle::ticket_ids(b.get("ticket_ids")).into_iter().collect(),
            HashMap::new(),
        ),
        None => {
            let client = ajio.get()?;
            let listed = client.ticket_list((now - TimeDelta::days(30)).date(), now.date(), 200)?;
            let (pickup, courier_ids) = pickup_tickets(&listed, PICKUP_NOT_DONE);
            let details: HashMap<String, Value> = client
                .ticket_details(&courier_ids)?
                .into_iter()
                .map(|t| (py_str(&t["ticketId"]), t))
                .collect();
            let unread = courier_ids.iter().filter(|t| !details.contains_key(*t)).count();
            if unread > 0 {
                bail!(
                    "{unread} of {} pickup tickets' details not read; no ticket raised this run",
                    courier_ids.len()
                );
            }
            (ticket_ids(&pickup, &details).into_iter().collect(), details)
        }
    };
    let cands = tickets::candidates(rows, now, &rules);
    if cands.is_empty() {
        return Ok((Vec::new(), ids));
    }
    let courier: HashMap<String, String> = match replay {
        Some(b) => bundle::string_map(b.get("courier_check")),
        None => {
            let jobs: Vec<Job> = cands
                .iter()
                .map(|r| Job::new(&r.awb.clone().unwrap_or_else(|| "None".into()), r.courier.as_deref()))
                .collect();
            tracking::pickup_check(&tracking::track_all(
                &jobs,
                &ops_core::wire::chrome()?,
                tracking::project_config(),
            ))
        }
    };
    ctx.fact_private("courier_check", json!(courier));
    let follow_hours = num("TICKET_FOLLOWUP_HOURS", 22);
    let gap = std::time::Duration::from_millis(u64::try_from(num("TICKET_DELAY_MS", 30)).unwrap_or(30));
    // which courier tickets are due a follow-up: our last word on them is old enough
    let mut due: HashMap<String, bool> = HashMap::new();
    let mut follow_errors: HashMap<String, String> = HashMap::new();
    match replay {
        Some(b) => due = bundle::flag_map(b.get("followup_due")),
        None => {
            let first = tickets::decide(&cands, &ids, &courier, &HashMap::new(), &rules);
            let mut tids: Vec<String> = Vec::new();
            for d in first.iter().filter(|d| d.decision == "follow-up") {
                if !tids.contains(&d.target) {
                    tids.push(d.target.clone());
                }
            }
            let client = ajio.get()?;
            for tid in tids {
                let ticket = match courier_tickets.get(&tid) {
                    Some(t) => Ok(t.clone()),
                    None => client
                        .ticket_detail(&tid)
                        .map(|t| t.unwrap_or_else(|| json!({})))
                        .map_err(anyhow::Error::from),
                };
                match ticket {
                    Ok(t) => {
                        due.insert(
                            tid.clone(),
                            ops_workings::ajio_tat::outputs::due_followup(&t, &client.seller_id, now, follow_hours),
                        );
                    }
                    Err(e) => {
                        follow_errors.insert(tid.clone(), short_error("error: follow-up ", &e));
                    }
                }
            }
        }
    }
    let decided = tickets::decide(&cands, &ids, &courier, &due, &rules);
    let mut done: Vec<TicketRec> = decided
        .iter()
        .zip(&cands)
        .map(|(d, r)| rec_of(d, r.dispatch_deadline))
        .collect();
    if let Some(b) = replay {
        // the tickets and follow-ups the Python run made: their results, not made again
        let theirs: HashMap<String, &Value> = b["ticket_done"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| Some((v.get("Order ID").and_then(bundle::text)?, v)))
            .collect();
        for (rec, d) in done.iter_mut().zip(&decided) {
            if d.decision != "raise" && d.decision != "follow-up" {
                continue;
            }
            let Some(p) = theirs.get(&rec.order_id) else {
                rec.result = "not in the Python run".into();
                continue;
            };
            rec.result = p.get("Result").and_then(bundle::text).unwrap_or_default();
            rec.ticket = p.get("Ticket").and_then(bundle::text).unwrap_or_default();
            rec.new = p.get("New").and_then(bundle::text);
            if let Some(tid) = rec.new.clone() {
                let v = ids.entry(rec.order_id.clone()).or_default();
                if !v.contains(&tid) {
                    v.push(tid);
                }
            }
        }
        if ctx.holding() {
            ctx.hold(json!({"kind": "ajio tickets", "replayed": true}));
        }
        return Ok((done, ids));
    }

    // follow-ups, at most TICKET_FOLLOWUP_CAP tickets (decide picked them)
    let mut follow: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, d) in decided.iter().enumerate() {
        if d.decision == "follow-up" {
            match follow.iter_mut().find(|(t, _)| *t == d.target) {
                Some((_, v)) => v.push(i),
                None => follow.push((d.target.clone(), vec![i])),
            }
        }
    }
    for (tid, at) in &follow {
        if let Some(err) = follow_errors.get(tid) {
            for &i in at {
                done[i].result.clone_from(err);
            }
            continue;
        }
        let recs: Vec<&TicketRec> = at.iter().map(|&i| &done[i]).collect();
        let text = pickup_followup_text(&recs);
        let sent = if dry {
            Ok(())
        } else if ctx.holding() {
            ctx.hold(json!({"kind": "ajio comment", "ticket": tid, "text": text}));
            Ok(())
        } else {
            ctx.outward();
            let r = ajio.get()?.comment(tid, &text).map(|_| ()).map_err(anyhow::Error::from);
            std::thread::sleep(gap);
            r
        };
        for &i in at {
            done[i].result = match &sent {
                Ok(()) if dry => "follow-up due (dry run)".into(),
                Ok(()) => "followed up".into(),
                Err(e) => short_error("error: follow-up ", e),
            };
        }
    }
    // new tickets: one per courier, TICKET_BATCH orders a ticket at most
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, d) in decided.iter().enumerate() {
        if d.decision == "raise" {
            match groups.iter_mut().find(|(c, _)| *c == d.target) {
                Some((_, v)) => v.push(i),
                None => groups.push((d.target.clone(), vec![i])),
            }
        }
    }
    let batch = usize::try_from(num("TICKET_BATCH", 50)).unwrap_or(50).max(1);
    let ids_cfg = if groups.is_empty() || dry {
        None
    } else {
        Some(AjioIds::from_env()?)
    };
    for (_, at) in &groups {
        let name = done[at[0]].courier.trim().to_uppercase();
        let parts: Vec<&[usize]> = at.chunks(batch).collect();
        for (n, part) in parts.iter().enumerate() {
            if dry {
                for &i in *part {
                    done[i].result = "dry-run".into();
                }
                continue;
            }
            let recs: Vec<&TicketRec> = part.iter().map(|&i| &done[i]).collect();
            let (subject, description) = pickup_ticket_text(&name, &recs, n + 1, parts.len());
            let (file_name, file) = pickup_ticket_file(&name, &recs, now)?;
            let cfg = ids_cfg.as_ref().context("AJIO ids")?;
            let payload = pickup_payload(
                cfg,
                &recs[0].order_id,
                &subject,
                &description,
                cfg.main_pob(),
                &env("AJIO_USERNAME", ""),
            );
            let tid = if ctx.holding() {
                ctx.hold(json!({"kind": "ajio ticket", "subject": subject, "orders": recs.len()}));
                Ok("(held)".to_string())
            } else {
                ctx.outward();
                let r = ajio.get()?.create_ticket(&payload).map_err(anyhow::Error::from);
                std::thread::sleep(gap);
                r
            };
            let tid = match tid {
                Ok(t) => t,
                Err(e) => {
                    for &i in *part {
                        done[i].result = short_error("error: ", &e);
                    }
                    continue;
                }
            };
            if !ctx.holding() {
                match ajio.get()?.attach(&tid, &file_name, &file, XLSX) {
                    Ok(_) => std::thread::sleep(gap),
                    Err(e) => eprintln!("WARNING Ticket {tid}: Excel not attached: {e}"),
                }
            }
            for &i in *part {
                let oid = done[i].order_id.clone();
                let v = ids.entry(oid).or_default();
                v.push(tid.clone());
                done[i].ticket = v.join(", ");
                done[i].result = "created".into();
                done[i].new = Some(tid.clone());
            }
        }
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for d in &done {
        match counts.iter_mut().find(|(r, _)| *r == d.result) {
            Some((_, n)) => *n += 1,
            None => counts.push((d.result.clone(), 1)),
        }
    }
    println!("Pickup tickets: {counts:?}");
    Ok((done, ids))
}

// ------------------------------------------------------------------ the AJIO pickup form

/// `form_settings`: (submit address, question name -> id).
fn form_settings() -> Result<(String, HashMap<String, String>)> {
    let url = env("AJIO_PICKUP_FORM_URL", "");
    let q: HashMap<String, String> = env("AJIO_PICKUP_FORM_QUESTIONS", "")
        .split(',')
        .filter_map(|x| x.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let missing: Vec<&str> = ["seller", "pob", "contact", "issue", "courier", "since"]
        .into_iter()
        .filter(|n| q.get(*n).is_none_or(String::is_empty))
        .collect();
    if url.is_empty() || !missing.is_empty() {
        let mut parts = Vec::new();
        if url.is_empty() {
            parts.push("AJIO_PICKUP_FORM_URL".to_string());
        }
        if !missing.is_empty() {
            parts.push(format!("AJIO_PICKUP_FORM_QUESTIONS ({})", missing.join(", ")));
        }
        bail!(
            "Setting {} is missing: set it as a GitHub secret or in .env",
            parts.join(" / ")
        );
    }
    Ok((url, q))
}

fn main_pob() -> Result<String> {
    env("AJIO_POB_IDS", "")
        .split(',')
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(String::from)
        .context("AJIO_POB_IDS is not set")
}

/// A random id in uuid4's shape (the form's correlation and session headers).
fn uuid4() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = Vec::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        bytes.extend(h.finish().to_be_bytes());
    }
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// Python's `json.dumps` of a list of {questionId, answer1} (", " and ": " between).
fn py_dumps_answers(answers: &[(String, String)]) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let items: Vec<String> = answers
        .iter()
        .map(|(id, a)| format!("{{\"questionId\": {}, \"answer1\": {}}}", q(id), q(a)))
        .collect();
    format!("[{}]", items.join(", "))
}

/// `submit`: one form response.
fn submit(courier: &str, since: Dt) -> Result<()> {
    let (url, q) = form_settings()?;
    let pob = main_pob()?;
    let pob6: String = pob
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let answers = vec![
        (q["seller"].clone(), env("AJIO_FORM_SELLER", "Bindal Exports Limited")),
        (q["pob"].clone(), pob6),
        (q["contact"].clone(), env("AJIO_FORM_CONTACT", "")),
        (q["issue"].clone(), "Pick-up not done".to_string()),
        (q["courier"].clone(), format!("[{}]", serde_json::to_string(courier)?)),
        (q["since"].clone(), since.format("%Y-%m-%d").to_string()),
    ];
    let now = chrono::Utc::now();
    let z = |t: chrono::DateTime<chrono::Utc>| t.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();
    let body = json!({"startDate": z(now - TimeDelta::minutes(2)), "submitDate": z(now),
                      "answers": py_dumps_answers(&answers), "submitLanguage": "en-US",
                      "emailReceiptConsent": false});
    let wire: Arc<dyn ops_core::wire::Wire> = Arc::new(ops_core::wire::Live::new()?);
    let s = ops_core::wire::Session::new(wire, std::time::Duration::from_secs(60));
    let (cid, sid) = (uuid4(), uuid4());
    let r = s
        .post(&url)
        .json(body)
        .headers(&[
            ("accept", "application/json"),
            ("content-type", "application/json"),
            ("origin", "https://forms.cloud.microsoft"),
            ("referer", "https://forms.cloud.microsoft/"),
            ("x-ms-form-request-ring", "business"),
            ("x-ms-form-request-source", "ms-formweb"),
            ("x-correlationid", &cid),
            ("x-usersessionid", &sid),
            (
                "user-agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/141.0.0.0 Safari/537.36",
            ),
        ])
        .send()?;
    if !matches!(r.status, 200 | 201) {
        bail!(
            "form not accepted: HTTP {} {}",
            r.status,
            r.text().chars().take(200).collect::<String>()
        );
    }
    println!("Pickup form sent: {courier} since {}", since.format("%d %b"));
    Ok(())
}

/// `pickup_forms` with `send_forms`: today's forms, a courier once a day (the couriers sent each day kept in
/// AJIO_PICKUP_FORMS.json next to the master, written before a form goes). Telegram lines.
fn pickup_forms(ctx: &Ctx, done: &[TicketRec], now: Dt, folder: &DriveFolder<'_>, work: &Path) -> Vec<String> {
    let go = || -> Result<Vec<String>> {
        let path = work.join(FORM_LOG);
        let mut log: Map<String, Value> = match folder.download(FORM_LOG, &path)? {
            Some(p) => serde_json::from_str(&std::fs::read_to_string(p)?).unwrap_or_default(),
            None => Map::new(),
        };
        let today = now.format("%Y-%m-%d").to_string();
        let before: Vec<String> = log
            .get(&today)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let mut save = |couriers: &[String]| -> Result<()> {
            let mut c: Vec<String> = couriers.to_vec();
            c.sort();
            c.dedup();
            log.insert(today.clone(), json!(c));
            let mut keys: Vec<String> = log.keys().cloned().collect();
            keys.sort();
            let keep: Map<String, Value> = keys
                .iter()
                .rev()
                .take(60)
                .rev()
                .map(|k| (k.clone(), log[k].clone()))
                .collect();
            std::fs::write(&path, serde_json::to_string_pretty(&keep)?)?;
            ctx.put_drive(folder, &path, "application/json", FOLDER_SHOWN)?;
            Ok(())
        };
        let want: Vec<_> = form_responses(done, now)
            .into_iter()
            .filter(|r| !before.iter().any(|b| b == r.courier))
            .collect();
        if want.is_empty() {
            return Ok(Vec::new());
        }
        let live = yes("AJIO_PICKUP_FORM");
        if live && env("AJIO_FORM_CONTACT", "").is_empty() {
            return Ok(vec![
                "\u{26a0}\u{fe0f} AJIO pickup form not sent: AJIO_FORM_CONTACT (contact number) is not set".into(),
            ]);
        }
        if live && let Err(e) = form_settings().and_then(|_| main_pob()) {
            let t: String = e.to_string().chars().take(160).collect();
            return Ok(vec![format!("\u{26a0}\u{fe0f} AJIO pickup form not sent: {t}")]);
        }
        let mut claimed: Vec<String> = Vec::new();
        if live {
            let all: Vec<String> = before
                .iter()
                .cloned()
                .chain(want.iter().map(|r| r.courier.to_string()))
                .collect();
            if let Err(e) = save(&all) {
                let t: String = e.to_string().chars().take(120).collect();
                return Ok(vec![format!(
                    "\u{26a0}\u{fe0f} AJIO pickup form not sent: the day's log was not saved ({t})"
                )]);
            }
            claimed = want.iter().map(|r| r.courier.to_string()).collect();
        }
        let (mut lines, mut sent) = (Vec::new(), Vec::new());
        for r in &want {
            let what = r.what();
            if !live {
                lines.push(format!("\u{1f4dd} would send the AJIO pickup form: {what}"));
                continue;
            }
            let res = if ctx.holding() {
                ctx.hold(json!({"kind": "ajio pickup form", "courier": r.courier}));
                Ok(())
            } else {
                ctx.outward();
                submit(r.courier, r.since)
            };
            match res {
                Ok(()) => {
                    sent.push(r.courier.to_string());
                    lines.push(format!("\u{1f4dd} AJIO pickup form sent: {what}"));
                }
                Err(e) => {
                    let t: String = e.to_string().chars().take(120).collect();
                    lines.push(format!(
                        "\u{26a0}\u{fe0f} AJIO pickup form for {} not sent: {t}",
                        r.courier
                    ));
                }
            }
        }
        let failed: Vec<&String> = claimed.iter().filter(|c| !sent.contains(c)).collect();
        if !failed.is_empty() {
            let keep: Vec<String> = before.iter().cloned().chain(sent.iter().cloned()).collect();
            if let Err(e) = save(&keep) {
                eprintln!("WARNING Failed pickup forms left on the log: {e}");
                let mut f: Vec<&str> = failed.iter().map(|s| s.as_str()).collect();
                f.sort_unstable();
                lines.push(format!(
                    "\u{26a0}\u{fe0f} AJIO pickup form for {} not sent and kept off until tomorrow (the day's log was \
                     not saved)",
                    f.join(", ")
                ));
            }
        }
        Ok(lines)
    };
    match go() {
        Ok(lines) => lines,
        Err(e) => {
            eprintln!("WARNING Pickup forms not sent: {e:#}");
            vec![format!(
                "\u{26a0}\u{fe0f} AJIO pickup form not sent: {}",
                esc(&e.to_string().chars().take(150).collect::<String>())
            )]
        }
    }
}

// ------------------------------------------------------------------ the run

/// workings/ajio_tat/pipeline.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let folder_id = env("TAT_DRIVE_FOLDER_ID", "");
    if folder_id.is_empty() {
        println!(
            "rust run ajio-tat: the master is read from the Drive folder only (TAT_DRIVE_FOLDER_ID not set): Python runs it"
        );
        return Ok(2);
    }
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    if ctx.rehearse && bundle.is_none() {
        println!(
            "rehearsal {}: no Python bundle (the master the Python run read is needed): nothing done",
            ctx.bot
        );
        return Ok(0);
    }
    let track_days = num("TRACK_DAYS", 15);
    let work = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;
    let drive = Drive::connect().context("Drive")?;
    let folder = DriveFolder::new(&drive, &folder_id);
    let sheet_id = env("TAT_GOOGLE_SHEET_ID", "");
    let sheet = if !sheet_id.is_empty() && !ctx.opts.contains_key("no-sheet") {
        let token = ops_core::gauth::TokenSource::service(gsheet::SCOPE)?.token()?;
        let wire: Arc<dyn ops_core::wire::Wire> = Arc::new(ops_core::wire::Live::new()?);
        Some(MasterSheet::open(&wire, &token, &sheet_id).context("Google Sheet")?)
    } else {
        None
    };

    // 1) the master
    let path = work.join(MASTER_NAME);
    let found = folder.children()?.remove(MASTER_NAME);
    let mut master_file = found
        .as_ref()
        .and_then(|f| f["id"].as_str())
        .map(|id| DriveFile::new(&drive, id));
    let (old, old_as_of) = match &bundle {
        Some(b) => {
            if let Some(f) = master_file.as_mut() {
                // the file the Python run put on Drive: its invoices read back as it wrote them
                let read = f.download(&path, false).and_then(|p| read_master(&p));
                let theirs = Table::from_value(&b["final"]).text("Invoice No");
                let same = read
                    .as_ref()
                    .is_ok_and(|(rows, _)| rows.iter().map(|r| r.invoice_no.clone()).collect::<Vec<_>>() == theirs);
                println!(
                    "rehearsal {} master read back: {}",
                    ctx.bot,
                    if same { "same" } else { "differs" }
                );
            }
            (
                bundle::rows(&Table::from_value(&b["old"])),
                b.get("old_as_of").and_then(bundle::time),
            )
        }
        None => match master_file.as_mut() {
            Some(f) => {
                f.download(&path, true)?;
                read_master(&path)?
            }
            None if !env("TAT_DRIVE_FILE_ID", "").is_empty() => {
                println!("No {MASTER_NAME} in the Drive folder yet: it will be created");
                let mut old_file = DriveFile::new(&drive, &env("TAT_DRIVE_FILE_ID", ""));
                let seed = work.join("seed").join(MASTER_NAME);
                old_file.download(&seed, false)?;
                println!("Master seeded from the old file {}", old_file.name());
                read_master(&seed)?
            }
            None => {
                println!("No {MASTER_NAME} in the Drive folder yet: it will be created");
                (Vec::new(), None)
            }
        },
    };
    println!("Master loaded: {} orders", old.len());

    // 2) OMSGuru: the window's orders and the open pickups from before it
    let status_now = clock(&bundle, "status_now");
    let mut old_status = old.clone();
    if !old_status.is_empty() {
        apply_status(&mut old_status, status_now);
    }
    let complete = complete_orders(&old_status);
    let today = day_start(status_now.date());
    let days = match ctx.opts.get("days") {
        Some(d) => d.parse::<i64>().context("--days needs a whole number")?,
        None => num("TAT_LOOKBACK_DAYS", 1),
    };
    let day_of = |k: &str| -> Result<Option<Dt>> {
        ctx.opts
            .get(k)
            .map(|d| {
                NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .map(day_start)
                    .with_context(|| format!("--{k} YYYY-MM-DD"))
            })
            .transpose()
    };
    let end = day_of("to")?.unwrap_or(today) + TimeDelta::days(1);
    let start = day_of("from")?.unwrap_or(today - TimeDelta::days(days));
    let orders_arg = csv_list_of(ctx.opts.get("orders").map_or("", String::as_str));
    let cap = usize::try_from(num("TAT_OPEN_RECHECK_CAP", 300)).unwrap_or(300);
    let mut extra = orders_arg.clone();
    let before = open_before(&old_status, start, today, track_days, cap);
    println!(
        "{} open pickups from before {}: their OMSGuru status read again",
        before.len(),
        start.format("%d-%b")
    );
    extra.extend(before);
    let mut skip: Vec<&String> = complete.iter().collect();
    skip.sort();
    ctx.fact("window", json!([fmt_time(start), fmt_time(end)]));
    ctx.fact_private("skip", json!(skip));
    ctx.fact_private("extra", json!(extra));
    let mut ajio = Ajio::default();
    let (o_rows, h_rows, mut errors) = fetch_oms(start, end, &complete, &extra, &mut ajio, status_now.date(), &work)?;
    let o_table = orders_table(&o_rows);
    ctx.fact_private("/oms_orders/rows", json!(o_table.rows));
    let o = bundle::oms_lines(&o_table);
    let hist = bundle::oms_hist(&hist_table(&h_rows));

    // 3) courier tracking where the pickup is not confirmed yet
    let pairs = awbs_to_track(&o, &old_status, today, track_days);
    ctx.fact_private(
        "/track_pairs/rows",
        json!(pairs.iter().map(|(a, c)| json!([a, c])).collect::<Vec<_>>()),
    );
    let results = if pairs.is_empty() {
        Vec::new()
    } else {
        println!("Tracking {} AWBs (pickup not confirmed yet)", pairs.len());
        let jobs: Vec<Job> = pairs.iter().map(|(a, c)| Job::new(a, c.as_deref())).collect();
        tracking::track_all(&jobs, &ops_core::wire::chrome()?, tracking::project_config())
    };
    let n_awbs = results.len();
    let (summ, ev, track_errors) = tracking::tracking(&results);
    let (summ_table, _) = tracking::tables(&results);
    ctx.fact_private("/track_summary/rows", summ_table["rows"].clone());
    if ctx.rehearse && !track_errors.is_empty() {
        // which couriers failed, and how (courier names and a fixed kind only: never an AWB or the error's text)
        let mut by: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for e in &track_errors {
            let courier = e.split_whitespace().next().unwrap_or("?").to_string();
            let low = e.to_ascii_lowercase();
            let kind = if let Some(i) = low.find("http ") {
                low[i..].chars().take(8).collect::<String>().to_uppercase()
            } else if low.contains("timed out") || low.contains("timeout") {
                "timed out".into()
            } else if low.contains("connect") {
                "connection".into()
            } else if low.contains("json") || low.contains("parse") {
                "answer not read".into()
            } else {
                "other".into()
            };
            *by.entry(format!("{courier} ({kind})")).or_default() += 1;
        }
        let parts: Vec<String> = by.iter().map(|(k, n)| format!("{k} {n}")).collect();
        println!("rehearsal ajio-tat tracking errors: {}", parts.join(", "));
    }
    errors.extend(track_errors);

    // 4) merge and rules
    let build_now = clock(&bundle, "build_now");
    let (new, mut as_of) = if o.is_empty() {
        (Vec::new(), build_now)
    } else {
        build_report(&o, &hist, &summ, &ev, build_now)
    };
    let (mut rows, stats) = merge_master(old, new);
    dispatch_deadlines(&mut rows);
    apply_tracking(&mut rows, &summ, &ev);
    if let Some(m) = ev.iter().filter_map(|e| e.ts).max() {
        as_of = as_of.max(m);
    }
    if let Some(t) = old_as_of {
        as_of = as_of.max(t);
    }
    if env("ERP_USERNAME", "").is_empty() {
        println!("ERP not configured: label prints not checked");
    } else {
        let first = start.date().min((status_now - TimeDelta::days(7)).date());
        match erp_label_prints(first) {
            Ok(labels) => {
                ctx.fact_private(
                    "erp_labels",
                    Value::Object(labels.iter().map(|(k, (w, b))| (k.clone(), json!([w, b]))).collect()),
                );
                let n = apply_erp_labels(&mut rows, &labels);
                println!(
                    "ERP: {} AJIO label prints since {first}, {n} new in the master",
                    labels.len()
                );
            }
            Err(e) => {
                eprintln!("WARNING ERP label prints not read: {e:#}");
                errors.push(format!("ERP label prints not read: {e}"));
            }
        }
    }
    let ajio_now = clock(&bundle, "ajio_now");
    let since = ajio_now - TimeDelta::days(num("AJIO_PICKUP_DAYS", 30));
    if !env("AJIO_USERNAME", "").is_empty() {
        let wanted: Vec<Dt> = rows
            .iter()
            .filter(|r| ajio_wanted(r, Some(since)))
            .filter_map(|r| r.order_time)
            .collect();
        if let (Some(first), Some(last)) = (wanted.iter().min(), wanted.iter().max()) {
            match ajio.order_report(first.date(), last.date(), &work) {
                Ok((cols, rep)) if !rep.is_empty() => {
                    let shown: Vec<&str> = AJIO_REPORT_COLS
                        .iter()
                        .copied()
                        .filter(|c| cols.iter().any(|x| x == c))
                        .collect();
                    ctx.fact_private(
                        "/ajio_report/rows",
                        json!(
                            rep.iter()
                                .map(|r| shown
                                    .iter()
                                    .map(|c| r.get(*c).cloned().unwrap_or(Value::Null))
                                    .collect())
                                .collect::<Vec<Vec<Value>>>()
                        ),
                    );
                    let lines: Vec<AjioLine> = rep
                        .iter()
                        .map(|r| AjioLine {
                            cust_order_no: field(r, "Cust Order No"),
                            seller_order_no: field(r, "FWD Seller Order NO"),
                            awb: field(r, "FWD AWB"),
                            seller_invoice_no: field(r, "Seller Invoice No"),
                            pickup_timestamp: field(r, "Pickup Timestamp"),
                        })
                        .collect();
                    apply_ajio_report(&mut rows, &lines, Some(since));
                    println!(
                        "AJIO order report {}..{}: {} lines",
                        first.date(),
                        last.date(),
                        rep.len()
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    eprintln!("WARNING AJIO order report not read: {e:#}");
                    let short: String = e.to_string().chars().take(100).collect();
                    errors.push(format!("AJIO order report not read: {short}"));
                }
            }
        }
    }
    ctx.fact_private("errors", json!(errors));
    ctx.fact("as_of", json!(fmt_time(as_of)));
    apply_status(&mut rows, as_of);

    // 5) the pickup tickets (and forms)
    let tickets_on =
        ctx.opts.contains_key("tickets") || ctx.opts.contains_key("tickets-dry") || yes("AJIO_PICKUP_TICKETS");
    let dry = ctx.opts.contains_key("tickets-dry");
    let mut ticket_report: Vec<Block> = Vec::new();
    if tickets_on {
        if errors.iter().any(|e| e.starts_with("AJIO order report not read")) {
            ticket_report.push(Block::Text(
                "\u{26a0}\u{fe0f} AJIO pickup tickets not raised: the AJIO order report (pickup times) was not read"
                    .into(),
            ));
        } else {
            let tickets_now = clock(&bundle, "tickets_now");
            match raise_tickets(ctx, &rows, tickets_now, dry, &mut ajio, &bundle, track_days) {
                Ok((done, ids)) => {
                    ctx.fact_private(
                        "ticket_done",
                        json!(done.iter().map(TicketRec::to_json).collect::<Vec<_>>()),
                    );
                    let live: Vec<TicketRec> = done.into_iter().filter(|d| !d.cancelled).collect();
                    tickets::add_ticket_ids(&mut rows, &ids);
                    ticket_report = pickup_ticket_report(&live);
                    if !dry {
                        ticket_report.extend(
                            pickup_forms(ctx, &live, Local::now().naive_local(), &folder, &work)
                                .into_iter()
                                .map(Block::Text),
                        );
                    }
                }
                Err(e) => {
                    eprintln!("ERROR Pickup tickets not raised: {e:#}");
                    ticket_report.push(Block::Text(format!(
                        "\u{26a0}\u{fe0f} AJIO pickup tickets not raised: {}",
                        esc(&e.to_string().chars().take(150).collect::<String>())
                    )));
                }
            }
        }
    }
    ctx.fact_private("/final/rows", json!(rows.iter().map(row_json).collect::<Vec<_>>()));
    ctx.fact(
        "stats",
        json!({"new": stats.new, "updated": stats.updated, "kept (not in input)": stats.kept,
               "pending rows replaced by invoice": stats.pending_replaced,
               "duplicates removed": stats.duplicates_removed}),
    );
    if !ticket_report.is_empty() {
        // at once: what was posted on the portal is told even if the master's upload then fails
        send_report(ctx, &ticket_report, "AJIO_pickup_tickets")?;
    }
    let s = summarize(&rows);
    let note = format!(
        "OMSGuru {} to {} ({} lines read) + courier tracking ({n_awbs} open AWBs)",
        start.format("%d-%b"),
        (end - TimeDelta::days(1)).format("%d-%b"),
        o.len()
    );
    println!(
        "Master after merge: {} (new {}, updated {}, kept {})",
        rows.len(),
        stats.new,
        stats.updated,
        stats.kept
    );

    // 6) the master on Drive, the Google Sheet
    let tmp = work.join("AJIO_TAT_MASTER_tmp.xlsx");
    book::write(&rows, &tmp, &note, Some(as_of), &s)?;
    let back = read_master(&tmp)?.0.len();
    if back != rows.len() {
        bail!(
            "New master failed verification; old master left unchanged ({})",
            tmp.display()
        );
    }
    std::fs::rename(&tmp, &path)?;
    println!("Master xlsx saved: {}", path.display());
    match master_file.as_mut() {
        Some(f) if !ctx.holding() => {
            ctx.outward();
            f.upload(&path)?;
        }
        Some(_) => {
            println!("Not uploaded: {} (Drive: {FOLDER_SHOWN})", path.display());
            ctx.hold(json!({"kind": "drive", "name": MASTER_NAME, "folder": FOLDER_SHOWN}));
        }
        None => {
            ctx.put_drive(&folder, &path, XLSX, FOLDER_SHOWN)?;
        }
    }
    if let Some(mut sh) = sheet {
        if ctx.holding() {
            ctx.hold(json!({"kind": "google sheet", "rows": rows.len()}));
        } else {
            ctx.outward();
            sh.ensure_tabs()?;
            sh.write_all(&rows, as_of, &note, &s)?;
            let g = |m: &std::collections::BTreeMap<String, usize>, k: &str| m.get(k).copied().unwrap_or(0) as i64;
            use ops_workings::ajio_tat::book::V;
            sh.append_run_log(&[
                V::Time(Local::now().naive_local()),
                V::Text(env("RUN_MODE", "local")),
                V::Int(o.len() as i64),
                V::Int(n_awbs as i64),
                V::Int(rows.len() as i64),
                V::Int(stats.new as i64),
                V::Int(stats.updated as i64),
                V::Int(g(&s.tat, "CORRECT")),
                V::Int(g(&s.tat, "NOT CORRECT")),
                V::Int(g(&s.tat, "PENDING")),
                V::Int(g(&s.tat, "CHECK")),
                V::Float((s.tat_pct * 10_000.0).round() / 10_000.0),
                V::Int(errors.len() as i64),
            ])?;
            println!("Google Sheet updated: {}", sh.url);
        }
    }
    std::fs::write(ctx.dir.join("errors.log"), errors.join("\n"))?;

    // 7) Telegram and the dashboard
    let report_now = clock(&bundle, "report_now");
    let mut report = telegram_report(&rows, report_now);
    ctx.fact("telegram_report", json!(report));
    ctx.fact("summary", serde_json::to_value(&s)?);
    let pob = main_pob().unwrap_or_default();
    let pending = pickup_pending_blocks(&rows, report_now, track_days, &pob);
    ctx.fact_private(
        "pending_report",
        json!(if pending.is_empty() {
            String::new()
        } else {
            stock_out::render(&pending, true)
        }),
    );
    if !pending.is_empty() {
        ctx.fact("pob", json!(pob));
    }
    if !errors.is_empty() {
        report.push_str(&format!(
            "\n\n\u{26a0}\u{fe0f} <b>Notes</b>\n\u{2022} {} order page / tracking lookups failed; those orders keep \
             their last known status (list in the run's errors.log)",
            errors.len()
        ));
    }
    let score_now = if ctx.rehearse {
        report_now
    } else {
        Local::now().naive_local()
    };
    let rules = ScoreRules {
        days: num("COURIER_DAYS", 7),
        alert_pct: num("COURIER_ALERT_PCT", 70) as f64,
        alert_days: usize::try_from(num("COURIER_ALERT_DAYS", 3)).unwrap_or(3),
    };
    let (mut score, plain) = courier_scorecard(&rows, score_now, rules);
    if !score.is_empty() {
        let take = model_note(ctx, crate::prompts::AJIO_SCORE, &plain, 1200);
        if !take.is_empty() {
            score.push_str(&format!(
                "\n\n\u{1f9e0} <b>eDots' take</b>\n{}",
                ops_core::llm::md(&take)
            ));
        }
    }
    ctx.send(&report)?;
    if !score.is_empty() {
        ctx.send(&score)?;
    }
    if !pending.is_empty() {
        send_report_with(ctx, &pending, "AJIO_pickup_pending", true)?;
    }
    let mut data = dashboard_data(&rows, score_now, score_now.date(), track_days);
    data["lookup_errors"] = json!(errors.len());
    ctx.publish("ajio_tat", &data);
    let mut counts: Vec<(String, usize)> = Vec::new();
    for r in &rows {
        let k = r.tat_result.clone().unwrap_or_else(|| "None".into());
        match counts.iter_mut().find(|(x, _)| *x == k) {
            Some((_, n)) => *n += 1,
            None => counts.push((k, 1)),
        }
    }
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (k, n) in counts {
        println!("{k}  {n}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_split_like_python() {
        assert_eq!(
            csv_list_of("fn123, fn123 300001\n EX9"),
            vec!["FN123".to_string(), "300001".to_string(), "EX9".to_string()]
        );
        assert!(csv_list_of("").is_empty());
    }

    #[test]
    fn erp_times_as_python_reads_them() {
        assert_eq!(erp_text(&json!("2026-12-14T10:05:07.123")), "2026-12-14 10:05:07");
        assert_eq!(erp_text(&json!("packer1")), "packer1");
        assert_eq!(erp_text(&Value::Null), "None");
    }

    #[test]
    fn form_answers_dumped_like_python() {
        assert_eq!(
            py_dumps_answers(&[("q1".into(), "a".into()), ("q2".into(), "[\"Bluedart\"]".into())]),
            r#"[{"questionId": "q1", "answer1": "a"}, {"questionId": "q2", "answer1": "[\"Bluedart\"]"}]"#
        );
        let u = uuid4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }

    /// The facts a rehearsal compares are in the shapes the Python run's bundle records.
    #[test]
    fn facts_in_the_bundles_shapes() {
        let b: Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/ajio_tat.json"),
            )
            .expect("golden"),
        )
        .expect("json");
        let rows = bundle::rows(&Table::from_value(&b["final"]));
        assert_eq!(json!(rows.iter().map(row_json).collect::<Vec<_>>()), b["final"]["rows"]);
        let status_now = clock(&Some(b.clone()), "status_now");
        let today = day_start(status_now.date());
        assert_eq!(
            json!([
                fmt_time(today - TimeDelta::days(1)),
                fmt_time(today + TimeDelta::days(1))
            ]),
            b["window"]
        );
        let mut old = bundle::rows(&Table::from_value(&b["old"]));
        apply_status(&mut old, status_now);
        let complete = complete_orders(&old);
        let mut skip: Vec<&String> = complete.iter().collect();
        skip.sort();
        assert_eq!(json!(skip), b["skip"]);
        let done: Vec<Value> = b["ticket_done"].as_array().expect("done").clone();
        let recs: Vec<Value> = done
            .iter()
            .map(|d| {
                TicketRec {
                    order_id: d["Order ID"].as_str().unwrap_or("").into(),
                    awb: d["AWB"].as_str().unwrap_or("").into(),
                    courier: d["Courier"].as_str().unwrap_or("").into(),
                    deadline: bundle::time(&d["Pickup Deadline"]),
                    ticket: d["Ticket"].as_str().unwrap_or("").into(),
                    result: d["Result"].as_str().unwrap_or("").into(),
                    cancelled: d["Cancelled"].as_bool().unwrap_or(false),
                    courier_site: d["Courier Site"].as_str().unwrap_or("").into(),
                    new: d["New"].as_str().map(String::from),
                }
                .to_json()
            })
            .collect();
        assert_eq!(json!(recs), json!(done));
    }

    #[test]
    fn master_round_trip() {
        let b: Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/ajio_tat.json"),
            )
            .expect("golden"),
        )
        .expect("json");
        let rows = bundle::rows(&Table::from_value(&b["final"]));
        let dir = std::env::temp_dir().join(format!("edots-ops-ajio-tat-book-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(MASTER_NAME);
        let as_of = bundle::time(&b["as_of"]);
        book::write(&rows, &path, "note", as_of, &summarize(&rows)).expect("write");
        let (back, meta) = read_master(&path).expect("read");
        assert_eq!(back.len(), rows.len());
        assert_eq!(
            meta.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()),
            as_of.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
        );
        for (x, y) in back.iter().zip(&rows) {
            // an empty text is written as an empty cell (xlsxwriter's `_write` too), so it reads back as none
            let blank = |v: &Option<String>| v.clone().filter(|t| !t.is_empty());
            assert_eq!(x.invoice_no, y.invoice_no);
            assert_eq!(x.awb, blank(&y.awb));
            assert_eq!(x.rts_exact, y.rts_exact);
            assert_eq!(
                x.order_time.map(|t| t.format("%Y-%m-%d %H:%M").to_string()),
                y.order_time.map(|t| t.format("%Y-%m-%d %H:%M").to_string())
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }
}
