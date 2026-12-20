//! Myntra SPF claims, disputes and replies (Python `myntra_spf/tickets.py` and the claim / dispute steps of
//! pipeline.py): which master rows get a claim today and under which category, the SJIT / FBM items and why one is
//! not claimed, the TICKETS rows of the recent and open claims, the replies to claims waiting on us, the disputes
//! on rejected claims and the "not picked by Myntra" rejections checked on the courier's tracking. The portal is
//! reached through [`Portal`], so a rehearsal or a test can stand in for it.

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{Local, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::config::{env, num};

use super::engine::{Detail, Key, MASTER_NAME, PICKUP_CHECK, SHEETS, SPF_ACCEPTED, master_rows};
use super::{V, cut, norm, norm_text, or_text};

pub const RNR: &str = "RTS_ORDER_WAS_NEVER_DELIVERED";
pub const DELAYED: &str = "DELAYED_DELIVERED_RETURN";
pub const TRANSIT: &str = "RNR_TRANSIT";
pub const SJIT_INWARD: &str = "INWARD_REJECTIONS_DELAY_IN_RETURNS";
pub const SJIT_SHORT: &str = "SHORTAGE_IN_RSTN";
pub const SJIT_NOT_SETTLED: &str = "STN_GRN_AT_WAREHOUSE_NOT_SETTLED_NOR_RETURNED";
pub const SJIT_DESCRIPTION: &str = "Return Pending: customer return / RTO not received back at the Myntra warehouse, item neither settled (paid) nor returned to us";
pub const TICKET_FILE: &str = "SPF Tickets (portal).xlsx";
pub const BOT_FILE: &str = "SPF Tickets (raised by bot).xlsx";
pub const NEW_FILE: &str = "SPF Tickets (new).xlsx";
pub const TICKET_HEADER: [&str; 7] = [
    "ticketId",
    "orderLineId",
    "returnId",
    "issueCategory",
    "status",
    "createdOn",
    "validationReason",
];
pub const PICKED_MARK: &str = "PICKED UP";
pub const NOT_PICKED_MARK: &str = super::engine::NOT_PICKED_MARK;
pub const NOT_PICKED_STATUS: &str = super::engine::NOT_PICKED_STATUS;
const FINAL_STATUSES: [&str; 3] = ["REJECT", "PAYMENT_COMPLETED", "CLOSED"];
pub const AWAITING_US: &str = "AWAITING_SELLER_RESPONSE";
pub const SPF_BULK_MAX: usize = 500;

pub const SJIT_CLAIMED: &str = "CLAIM ON IT";
pub const SJIT_SETTLED: &str = "TICKETED / SETTLED ON THE MASTER";
pub const SJIT_NOT_TRANSIT: &str = "NOT IN TRANSIT (BACK / RECEIVED)";
pub const SJIT_NO_DATE: &str = "NO RETURN DATE";
pub const SJIT_YOUNG: &str = "TOO YOUNG";
pub const SJIT_OLD: &str = "TOO OLD";
pub const SJIT_BACK: &str = "BACK IN MYNTRA STOCK";
pub const SJIT_RAISED: &str = "RAISED";
pub const SJIT_DUE: &str = "DUE (claims off)";
pub const SJIT_FAILED: &str = "NOT CHECKED (lookup failed)";
pub const SJIT_CAPPED: &str = "NOT CHECKED (next run)";
pub const SJIT_NOT_RAISED: &str = "DUE, RAISE FAILED";
pub const SJIT_UNSURE: &str = "DUE, SENT, ANSWER LOST (checked next run)";
pub const SJIT_NO_GRN: &str = "NO GRN DATE";
pub const SJIT_GRN_YOUNG: &str = "GRN UNDER 182 DAYS";
pub const SJIT_GRN_OLD: &str = "GRN OVER 238 DAYS";

const DISPUTE_TEXT: &str = "Hi Team, this return has not been physically received at our warehouse and we have no proof of delivery for it. Kindly re-check and approve the claim.";
const TAT_DISPUTE_TEXT: &str = "Hi Team, this claim was raised more than 60 days after the return / RTO was created, so it is within the claim window. The return has still not been physically received at our warehouse and we have no proof of delivery for it. Kindly re-check the dates and approve the claim.";
const DEFAULT_REPLY: &str = "Requesting an update on this claim. The return has still not been received at our end. Kindly re-check and share the current status.";

fn re(p: &str) -> Regex {
    Regex::new(p).expect("regex")
}

static NOT_PICKED_REJECT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)not_picked"));
static SUPERSEDED: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)new .*ticket"));
static TAT_REJECT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)60[_ ]days"));
static SJIT_TAT_REJECT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)TAT_within_180"));
static OURS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)vendor|bindal"));
static PICKUP_SCAN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(?:pickupreceived|pickup from seller)\b"));
static REPLY_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            re(r"(?i)shipping label|label (photo|image|proof)"),
            "The shipping label photograph is already attached to this ticket. Kindly re-check the uploaded proof and let us know if anything else is needed.",
        ),
        (
            re(r"(?i)(share|provide|upload|attach).{0,40}(proof|photo|image|document|pod)"),
            "The available proofs are already attached to this ticket. Please confirm exactly which document is still required so we can upload it.",
        ),
        (
            re(r"(?i)return (has been|was) delivered|delivered to (the )?seller"),
            "The return has not been received at our warehouse. Kindly share the POD for the delivery, or process the claim.",
        ),
        (
            re(r"(?i)working on (it|this|your)|will (get back|update)|under (review|process)"),
            "Requesting an update on this claim. Kindly share the current status.",
        ),
    ]
});

/// The issue category's name in the report.
pub fn category_name(cat: &str) -> String {
    match cat {
        RNR => "Return Not Received",
        DELAYED => "Delayed Returns",
        TRANSIT => "Return Not Received (in transit)",
        SJIT_INWARD => "Inward Rejections - Delay in Returns",
        SJIT_SHORT => "Shortage in RSTN",
        SJIT_NOT_SETTLED => "STN GRN'd at the Warehouse but not settled nor returned",
        other => other,
    }
    .to_string()
}

fn description(cat: &str) -> &'static str {
    match cat {
        RNR => "RETURN DELIVERED BUT PHYSICAL RETURN PARCEL NOT RECEIVED YET",
        DELAYED => "RETURN SHOWING IN TRANSIT, KINDLY CHECK AND RETURN THE PARCEL ASAP",
        _ => "Return Pending",
    }
}

/// What the portal answers, as `MyntraPortal` does (`unsure`: a claim whose answer was lost).
pub trait Portal {
    fn tickets(&self, model: &str, since: Option<NaiveDateTime>, page_size: usize) -> Result<Vec<Value>>;
    fn claim(&self, ticket_id: &str) -> Result<Value>;
    fn comments(&self, fw_ticket_id: &str) -> Result<Vec<Value>>;
    fn reply(&self, claim: &Value, comment: &str) -> Result<()>;
    fn dispute(&self, claim: &Value, comment: &str) -> Result<()>;
    fn sjit_item(&self, core: &str) -> Result<Value>;
    fn bulk_claim(
        &self,
        ids: &[Value],
        category: &str,
        description: &str,
        model: &str,
        seller: Option<i64>,
    ) -> Result<i64>;
    fn unsure(&self, e: &anyhow::Error) -> bool;
    fn pause(&self, secs: f64);
}

pub type Row = HashMap<String, V>;

/// Python `str(v or "")` of an answer value.
pub fn s(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        Value::Number(n) => n.as_i64().map_or_else(
            || crate::shadow_kit::py_float(n.as_f64().unwrap_or(0.0)),
            |i| i.to_string(),
        ),
        Value::Bool(b) => (if *b { "True" } else { "False" }).into(),
        other => other.to_string(),
    }
}

/// Python `str(t.get(k))` ("None" for none).
pub fn pystr(v: &Value) -> String {
    if v.is_null() { "None".into() } else { s(v) }
}

fn blank_j(v: &Value) -> bool {
    s(v).trim().is_empty()
}

// ------------------------------------------------------------------------------------------------ master rows

fn pnum(v: Option<&V>) -> Option<f64> {
    match v? {
        V::Int(n) => Some(*n as f64),
        V::Float(f) => Some(*f),
        V::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        V::Str(t) if t.is_empty() => None,
        V::Str(t) => super::engine::py_float_parse(t),
        V::Dt(_) => None,
    }
}

/// pipeline `final_status`.
pub fn final_status(r: &Row) -> &'static str {
    let g = |k: &str| r.get(k);
    if !or_text(g("SPF PAID")).trim().is_empty() {
        return "SPF Paid";
    }
    if SPF_ACCEPTED.contains(&or_text(g("STATUS")).trim().to_uppercase().as_str())
        && !or_text(g("TICKET ID")).trim().is_empty()
    {
        return "SPF Accepted";
    }
    let (oms, man) = (
        or_text(g("OMSGURU STATUS")).to_uppercase(),
        or_text(g("MANUAL RETURN STATUS")).to_uppercase(),
    );
    if oms.contains("RECEIVED") || man.contains("RECEIVED") || man.contains("PICKUP NOT DONE") {
        return "Return Received";
    }
    if pnum(g("ORDER SETTLEMENT")).is_some()
        && or_text(g("RETURN DEBIT")).trim().is_empty()
        && or_text(g("RETURN CHARGE")).trim().is_empty()
    {
        return "Payment Received";
    }
    ""
}

pub fn resolved(r: &Row) -> bool {
    !matches!(final_status(r), "" | "Payment Received")
}

pub fn not_worked(r: &Row) -> bool {
    ["SJIT", "FBM"].contains(&or_text(r.get("model")).trim().to_uppercase().as_str())
}

fn day(v: Option<&V>) -> Option<NaiveDate> {
    v.and_then(V::dt).map(|t| t.date())
}

fn blank(v: Option<&V>) -> bool {
    v.is_none_or(|v| v.text().trim().is_empty())
}

fn pod_yes(r: &Row) -> bool {
    or_text(r.get("RETURN POD")).trim().to_uppercase() == "YES"
}

fn delivered_status(r: &Row) -> bool {
    norm(r.get("status")).contains("DELIVERED")
}

/// The category to claim this master row under today.
pub fn claim_of(r: &Row, today: NaiveDate, ticketed: &HashSet<String>) -> Option<&'static str> {
    let oli = norm(r.get("order_line_id"));
    if oli.is_empty() || ticketed.contains(&oli) || !blank(r.get("TICKET ID")) {
        return None;
    }
    if not_worked(r) || resolved(r) || pod_yes(r) {
        return None;
    }
    let delivered = day(r.get("deliver_to_seller_date"));
    if delivered.is_some() || delivered_status(r) {
        let age = (today - delivered?).num_days();
        let (lo, hi) = (
            num("MYNTRA_SPF_RNR_AFTER_DAYS", 4) as i64,
            num("MYNTRA_SPF_RNR_MAX_DAYS", 7) as i64,
        );
        return (lo..=hi).contains(&age).then_some(RNR);
    }
    let age = (today - day(r.get("return_created_date"))?).num_days();
    let (lo, hi) = (
        num("MYNTRA_SPF_DELAY_AFTER_DAYS", 63) as i64,
        num("MYNTRA_SPF_DELAY_MAX_DAYS", 120) as i64,
    );
    if !(lo..=hi).contains(&age) {
        return None;
    }
    Some(if env("MYNTRA_SPF_TRANSIT_CATEGORY", "").to_uppercase() == "DELAYED" {
        DELAYED
    } else {
        TRANSIT
    })
}

/// The claims due, per account and category, plus the order lines an SJIT claim leaves alone (`blocked`) and the
/// ones still in transit on the master (`transit`).
#[derive(Debug, Default, Clone)]
pub struct Due {
    pub claims: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub blocked: HashMap<String, HashSet<String>>,
    pub transit: HashMap<String, HashSet<String>>,
}

/// tickets `candidates` over the written master and the data file next to it.
pub fn candidates(
    work: &Path,
    today: NaiveDate,
    ticketed: &HashMap<String, HashSet<String>>,
    skip: &HashSet<Key>,
) -> Result<Due> {
    let mut out = Due::default();
    let none = HashSet::new();
    for name in SHEETS {
        let (mut seen, mut moving, mut stopped) = (HashSet::new(), HashSet::new(), HashSet::new());
        for r in master_rows(&work.join(MASTER_NAME), name, true)? {
            let key = (norm(r.get("order_line_id")), norm(r.get("return_id")));
            let done = skip.contains(&key) || !blank(r.get("TICKET ID")) || resolved(&r) || pod_yes(&r);
            if done || final_status(&r) == "Payment Received" {
                out.blocked.entry(name.into()).or_default().insert(key.0.clone());
            }
            if done || day(r.get("deliver_to_seller_date")).is_some() || delivered_status(&r) {
                stopped.insert(key.0.clone());
            } else if !key.0.is_empty() {
                moving.insert(key.0.clone());
            }
            if skip.contains(&key) {
                continue;
            }
            let oli = norm(r.get("order_line_id"));
            if let Some(cat) = claim_of(&r, today, ticketed.get(name).unwrap_or(&none))
                && seen.insert(oli.clone())
            {
                out.claims
                    .entry(name.into())
                    .or_default()
                    .entry(cat.into())
                    .or_default()
                    .push(oli);
            }
        }
        out.transit
            .insert(name.into(), moving.difference(&stopped).cloned().collect());
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ SJIT / FBM

/// One SJIT / FBM item of the SJIT returns report (or of the previous SJIT master).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub core: String,
    pub order_line_id: String,
    pub kind: Option<String>,
    pub created: Option<NaiveDate>,
    pub status: Option<String>,
}

fn sjit_created(r: &HashMap<String, Option<String>>) -> Option<NaiveDate> {
    let typ = r.get("type").cloned().flatten().unwrap_or_else(|| "None".into());
    let cols = if typ.to_uppercase() == "RTO" {
        ["order_rto_date", "return_created_date"]
    } else {
        ["return_created_date", "order_rto_date"]
    };
    for col in cols {
        let v = r.get(col).cloned().flatten().unwrap_or_default();
        if let Ok(d) = NaiveDate::parse_from_str(&cut(&v, 10), "%Y-%m-%d")
            && d.format("%Y").to_string().parse::<i32>().unwrap_or(0) > 2000
        {
            return Some(d);
        }
    }
    None
}

/// tickets `sjit_returns`: the SJIT_Customer_Returns_Report rows in folder with a core_item_id, one per item.
pub fn sjit_returns(folder: &Path) -> Result<Vec<Item>> {
    let mut out: super::engine::Ordered<String, Item> = super::engine::Ordered::new();
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.sort();
    for f in files {
        let mut data = std::fs::read(&f)?;
        if data.starts_with(b"PK") {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(data))?;
            let mut first = z.by_index(0)?;
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut first, &mut buf)?;
            data = buf;
        }
        let text = String::from_utf8_lossy(&data).into_owned();
        let rows = crate::master_files::csv_rows(&text, ',');
        let Some(head) = rows.first() else { continue };
        let Some(ci) = head.iter().position(|h| h == "core_item_id") else {
            continue;
        };
        for row in rows.iter().skip(1).filter(|r| !r.is_empty()) {
            let r: HashMap<String, Option<String>> = head
                .iter()
                .enumerate()
                .map(|(i, h)| (h.clone(), row.get(i).filter(|v| !v.is_empty()).cloned()))
                .collect();
            let core = row.get(ci).map(|c| c.trim().to_string()).unwrap_or_default();
            if core.is_empty() {
                continue;
            }
            let item = Item {
                core: core.clone(),
                order_line_id: r
                    .get("order_line_id")
                    .cloned()
                    .flatten()
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                kind: r.get("type").cloned().flatten(),
                created: sjit_created(&r),
                status: r.get("status").cloned().flatten(),
            };
            out.insert(core, item);
        }
    }
    Ok(out.into_values())
}

pub fn sjit_window() -> (i64, i64) {
    (
        num("MYNTRA_SPF_SJIT_AFTER_DAYS", num("MYNTRA_SPF_DELAY_AFTER_DAYS", 63)) as i64,
        num("MYNTRA_SPF_SJIT_MAX_DAYS", 238) as i64,
    )
}

pub fn sjit_grn_window() -> (i64, i64) {
    (
        num("MYNTRA_SPF_SJIT_GRN_MIN_DAYS", 182) as i64,
        num("MYNTRA_SPF_SJIT_GRN_MAX_DAYS", 238) as i64,
    )
}

pub fn sjit_grn_age(item: &Value, today: NaiveDate) -> Option<i64> {
    let v = if !blank_j(&item["inwardDate"]) {
        s(&item["inwardDate"])
    } else {
        s(&item["grnDate"])
    };
    NaiveDate::parse_from_str(&cut(&v, 10), "%Y-%m-%d")
        .ok()
        .map(|d| (today - d).num_days())
}

pub fn sjit_grn_reason(age: Option<i64>) -> &'static str {
    let Some(age) = age else { return SJIT_NO_GRN };
    let (lo, hi) = sjit_grn_window();
    if age < lo {
        SJIT_GRN_YOUNG
    } else if age > hi {
        SJIT_GRN_OLD
    } else {
        ""
    }
}

pub fn sjit_reason(
    r: &Item,
    today: NaiveDate,
    ticketed: &HashSet<String>,
    blocked: &HashSet<String>,
    transit: &HashSet<String>,
) -> &'static str {
    let oli = norm_text(&r.order_line_id);
    if ticketed.contains(&r.core) || (!oli.is_empty() && ticketed.contains(&oli)) {
        return SJIT_CLAIMED;
    }
    if !oli.is_empty() && blocked.contains(&oli) {
        return SJIT_SETTLED;
    }
    if oli.is_empty() || !transit.contains(&oli) {
        return SJIT_NOT_TRANSIT;
    }
    let Some(created) = r.created else { return SJIT_NO_DATE };
    let (lo, hi) = sjit_window();
    let age = (today - created).num_days();
    if age < lo {
        SJIT_YOUNG
    } else if age > hi {
        SJIT_OLD
    } else {
        ""
    }
}

pub fn sjit_category() -> String {
    let cat = env("MYNTRA_SPF_SJIT_CATEGORY", "").trim().to_uppercase();
    if [SJIT_INWARD, SJIT_SHORT, SJIT_NOT_SETTLED].contains(&cat.as_str()) {
        cat
    } else {
        SJIT_NOT_SETTLED.into()
    }
}

pub fn sjit_ticketed(rows: &[Value]) -> HashSet<String> {
    let mut out = HashSet::new();
    for t in rows {
        for k in ["factCoreId", "orderLineId"] {
            if !blank_j(&t[k]) {
                out.insert(pystr(&t[k]).trim().to_string());
            }
        }
    }
    out
}

/// What the SJIT check found for one item (the SJIT master's columns).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemResult {
    pub result: String,
    pub stock: String,
    pub checked: String,
    pub job: Option<i64>,
    pub category: String,
}

impl ItemResult {
    pub fn json(&self) -> Value {
        json!({"result": self.result, "stock": self.stock, "checked": self.checked, "job": self.job, "category": self.category})
    }
    pub fn from_json(v: &Value) -> Self {
        Self {
            result: s(&v["result"]),
            stock: s(&v["stock"]),
            checked: s(&v["checked"]),
            job: v["job"].as_i64(),
            category: s(&v["category"]),
        }
    }
}

/// tickets `raise_sjit_claims`: each item checked on the SJIT tool, raised in bulk (live) or counted.
pub fn raise_sjit_claims(
    portal: &dyn Portal,
    account: &str,
    rows: &[Item],
    live: bool,
    today: NaiveDate,
    res: &mut BTreeMap<String, ItemResult>,
) -> Vec<String> {
    let cap = num("MYNTRA_SPF_SJIT_CHECK_MAX", 1000) as usize;
    let (todo, rest) = (&rows[..rows.len().min(cap)], rows.len().saturating_sub(cap));
    let stamp = Local::now().format("%d-%b-%Y %H:%M").to_string();
    for r in rows.iter().skip(cap) {
        res.insert(
            r.core.clone(),
            ItemResult {
                result: SJIT_CAPPED.into(),
                ..Default::default()
            },
        );
    }
    let mut failed = 0;
    let mut due: Vec<String> = Vec::new();
    for r in todo {
        let core = &r.core;
        let item = match portal.sjit_item(core) {
            Ok(i) => i,
            Err(_) => {
                failed += 1;
                res.insert(
                    core.clone(),
                    ItemResult {
                        result: SJIT_FAILED.into(),
                        checked: stamp.clone(),
                        ..Default::default()
                    },
                );
                continue;
            }
        };
        let stock = s(&item["itemStatus"]).to_uppercase();
        let mut e = ItemResult {
            stock: if stock.is_empty() {
                "UNKNOWN TO THE TOOL".into()
            } else {
                stock.clone()
            },
            checked: stamp.clone(),
            ..Default::default()
        };
        e.result = if stock != "SHIPPED" {
            SJIT_BACK.into()
        } else if !(blank_j(&item["ticketId"]) && blank_j(&item["issueCategory"])) {
            SJIT_CLAIMED.into()
        } else {
            let grn = sjit_grn_reason(sjit_grn_age(&item, today));
            if grn.is_empty() {
                due.push(core.clone());
                SJIT_DUE.into()
            } else {
                grn.into()
            }
        };
        res.insert(core.clone(), e);
    }
    let cat = sjit_category();
    let name = format!("{account} SJIT/FBM {}", category_name(&cat));
    let more = format!(
        "{}{}",
        if rest > 0 {
            format!(", {rest} left for the next run")
        } else {
            String::new()
        },
        if failed > 0 {
            format!(", {failed} not checked")
        } else {
            String::new()
        }
    );
    if due.is_empty() {
        let (lo, hi) = sjit_grn_window();
        return vec![format!(
            "{name}: none due of {} checked (back in Myntra's stock, claimed, or GRN outside {lo}-{hi} days){more}",
            todo.len()
        )];
    }
    if !live {
        return vec![format!(
            "{name}: {} due of {} checked (not raised: MYNTRA_SPF_SJIT_TICKETS is off){more}",
            due.len(),
            todo.len()
        )];
    }
    let (mut lines, mut jobs, mut raised) = (Vec::new(), Vec::new(), 0);
    for part in due.chunks(SPF_BULK_MAX) {
        let ids: Vec<Value> = part.iter().map(|c| json!(c)).collect();
        let (result, job) = match portal.bulk_claim(&ids, &cat, SJIT_DESCRIPTION, "SJIT", None) {
            Ok(job) => {
                jobs.push(job);
                raised += part.len();
                (SJIT_RAISED, Some(job))
            }
            Err(e) if portal.unsure(&e) => {
                lines.push(format!(
                    "{name}: {} sent but the portal's answer was lost (not sent again; checked next run)",
                    part.len()
                ));
                (SJIT_UNSURE, None)
            }
            Err(e) => {
                lines.push(format!(
                    "{name}: {} NOT raised: {}",
                    part.len(),
                    cut(&format!("{e:#}"), 80)
                ));
                (SJIT_NOT_RAISED, None)
            }
        };
        for core in part {
            if let Some(x) = res.get_mut(core) {
                x.result = result.into();
                if job.is_some() {
                    x.job = job;
                    x.category = cat.clone();
                }
            }
        }
    }
    if !jobs.is_empty() {
        let j: Vec<String> = jobs.iter().map(i64::to_string).collect();
        lines.push(format!("{name}: {raised} raised (job {}){more}", j.join(", ")));
    }
    lines
}

// ------------------------------------------------------------------------------------------------ ticket files

/// A ticket file the engine reads (xlsx, so ticket ids stay numbers): TICKET_HEADER and the tickets' fields.
pub fn write_ticket_file(path: &Path, rows: &[Value]) -> Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet().set_name("tickets")?;
    for (c, h) in TICKET_HEADER.iter().enumerate() {
        ws.write_string(0, c as u16, *h)?;
    }
    for (r, t) in rows.iter().enumerate() {
        for (c, h) in TICKET_HEADER.iter().enumerate() {
            let (r, c) = ((r + 1) as u32, c as u16);
            match &t[*h] {
                Value::Null => {}
                Value::Number(n) => {
                    ws.write_number(r, c, n.as_f64().unwrap_or(0.0))?;
                }
                Value::Bool(b) => {
                    ws.write_boolean(r, c, *b)?;
                }
                Value::String(x) => {
                    ws.write_string(r, c, x)?;
                }
                other => {
                    ws.write_string(r, c, other.to_string())?;
                }
            }
        }
    }
    wb.save(path)?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------ TICKETS rows

pub fn utc(v: &Value) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(&cut(&s(v), 19), "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|t| t + TimeDelta::minutes(330))
}

fn ist(v: &Value) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(&cut(&s(v), 19), "%m-%d-%Y %H:%M:%S").ok()
}

pub fn when(d: Option<NaiveDateTime>) -> String {
    d.map(|d| d.format("%d-%b-%Y %H:%M").to_string()).unwrap_or_default()
}

/// tickets `plain`: HTML as one line of text.
pub fn plain(html: &Value) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"<[^>]+>"));
    static WS: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
    let t = TAG
        .replace_all(&s(html), " ")
        .replace("&nbsp;", " ")
        .replace('\u{a0}', " ");
    WS.replace_all(&t, " ")
        .trim()
        .trim_start_matches([':', ' '])
        .trim()
        .to_string()
}

fn history_text(h: &Value) -> String {
    let map = match h {
        Value::String(t) => match serde_json::from_str::<Value>(t) {
            Ok(Value::Object(m)) => m,
            _ => return t.clone(),
        },
        Value::Object(m) => m.clone(),
        Value::Null => serde_json::Map::new(),
        other => return other.to_string(),
    };
    let mut steps: Vec<(Option<NaiveDateTime>, String)> = map.iter().map(|(k, v)| (ist(v), k.clone())).collect();
    steps.sort_by_key(|(d, _)| d.unwrap_or(NaiveDateTime::MIN));
    steps
        .iter()
        .map(|(d, k)| match d {
            Some(d) => format!("{k} {}", d.format("%d-%b %H:%M")),
            None => k.clone(),
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

fn falsy(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(t) => t.is_empty(),
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::Bool(b) => !b,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// Python `a or b`.
fn or_first(a: &Value, b: &Value) -> Value {
    if falsy(a) { b.clone() } else { a.clone() }
}

/// A JSON answer value as a cell (None for null).
pub fn json_v(v: &Value) -> Option<V> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(V::Bool(*b)),
        Value::Number(n) => Some(match n.as_i64() {
            Some(i) if !n.is_f64() => V::Int(i),
            _ => V::Float(n.as_f64().unwrap_or(0.0)),
        }),
        Value::String(t) => Some(V::s(t.as_str())),
        other => Some(V::s(other.to_string())),
    }
}

/// tickets `detail_row`.
pub fn detail_row(account: &str, t: &Value, claim: &Value, comments: &[Value]) -> Detail {
    let empty = json!({});
    let last = comments.first().unwrap_or(&empty);
    let status = or_first(&claim["status"], &t["status"]);
    let reason = or_first(
        &or_first(&claim["rejectReasonDescription"], &claim["rejectReason"]),
        &claim["validationReason"],
    );
    let mut d = Detail::new();
    let mut put = |k: &str, v: Option<V>| {
        if let Some(v) = v {
            d.insert(k.into(), v);
        }
    };
    let txt = |v: &Value| Some(V::s(s(v)));
    put("ACCOUNT", Some(V::s(account)));
    put("TICKET ID", Some(V::s(pystr(&t["ticketId"]))));
    put("ORDER LINE ID", txt(&t["orderLineId"]));
    put("RETURN ID", txt(&or_first(&t["returnId"], &claim["returnId"])));
    put("ORDER ID", txt(&or_first(&t["orderId"], &claim["orderId"])));
    put(
        "CATEGORY",
        if t["issueCategory"].is_null() {
            None
        } else {
            Some(V::s(category_name(&s(&t["issueCategory"]))))
        },
    );
    put("STATUS", json_v(&status));
    put(
        "NEEDS OUR REPLY",
        Some(V::s(if s(&status) == AWAITING_US { "YES" } else { "" })),
    );
    put("CREATED", Some(V::s(when(utc(&t["createdOn"])))));
    put("LAST UPDATED", Some(V::s(when(utc(&t["lastModifiedOn"])))));
    put("STATUS HISTORY", Some(V::s(history_text(&claim["history"]))));
    put("REASON", Some(V::s(s(&reason))));
    put("COMPENSATION", json_v(&claim["compensationAmount"]));
    put("UTR", txt(&claim["utr"]));
    put("PAYMENT INITIATED", Some(V::s(s(&claim["paymentInitiatedOn"]))));
    put("DESCRIPTION", txt(&claim["description"]));
    put("SUPPORT TICKET", Some(V::s(s(&claim["fwTicketId"]))));
    put("REPLIES", Some(V::Int(comments.len() as i64)));
    put("LAST REPLY BY", txt(&last["user"]));
    put("LAST REPLY AT", Some(V::s(when(ist(&last["createdOn"])))));
    put("LAST REPLY", Some(V::s(cut(&plain(&last["comment"]), 2000))));
    d
}

fn dtext(d: &Detail, k: &str) -> String {
    or_text(d.get(k))
}

/// tickets `ticket_details`: the TICKETS rows of the account (recent or still open), a ticket unchanged since the
/// cached row not read again.
pub fn ticket_details(
    portal: &dyn Portal,
    account: &str,
    rows: &[Value],
    cached: &BTreeMap<String, Detail>,
    today: NaiveDate,
) -> Vec<Detail> {
    let since = super::midnight(today - TimeDelta::days(num("MYNTRA_SPF_DETAIL_DAYS", 120) as i64));
    let keep: Vec<&Value> = rows
        .iter()
        .filter(|t| {
            utc(&t["createdOn"]).unwrap_or(NaiveDateTime::MIN) >= since
                || !FINAL_STATUSES.contains(&s(&t["status"]).as_str())
        })
        .collect();
    let mut out: BTreeMap<String, Detail> = BTreeMap::new();
    let mut todo: Vec<&Value> = Vec::new();
    for t in &keep {
        let key = pystr(&t["ticketId"]);
        match cached.get(&key) {
            Some(c) if dtext(c, "LAST UPDATED") == when(utc(&t["lastModifiedOn"])) => {
                let mut c = c.clone();
                c.insert("ACCOUNT".into(), V::s(account));
                out.insert(key, c);
            }
            _ => todo.push(t),
        }
    }
    let cap = num("MYNTRA_SPF_DETAIL_MAX", 3000) as usize;
    for t in todo.iter().take(cap) {
        let key = pystr(&t["ticketId"]);
        let read = || -> Result<Detail> {
            let claim = portal.claim(&key)?;
            let comments = if falsy(&claim["fwTicketId"]) {
                Vec::new()
            } else {
                portal.comments(&s(&claim["fwTicketId"]))?
            };
            Ok(detail_row(account, t, &claim, &comments))
        };
        let mut row = read().unwrap_or_else(|_| {
            cached
                .get(&key)
                .cloned()
                .unwrap_or_else(|| detail_row(account, t, &json!({}), &[]))
        });
        let check = cached
            .get(&dtext(&row, "TICKET ID"))
            .and_then(|c| c.get(PICKUP_CHECK))
            .cloned();
        if let Some(c) = check
            && super::truthy(Some(&c))
            && !super::truthy(row.get(PICKUP_CHECK))
        {
            row.insert(PICKUP_CHECK.into(), c);
        }
        out.insert(dtext(&row, "TICKET ID"), row);
    }
    for t in todo.iter().skip(cap) {
        let key = pystr(&t["ticketId"]);
        out.insert(
            key.clone(),
            cached
                .get(&key)
                .cloned()
                .unwrap_or_else(|| detail_row(account, t, &json!({}), &[])),
        );
    }
    for (key, c) in cached {
        if !out.contains_key(key) && dtext(c, "ACCOUNT") == account {
            out.insert(key.clone(), c.clone());
        }
    }
    let mut rows: Vec<Detail> = out.into_values().collect();
    rows.sort_by_key(|d| std::cmp::Reverse(dtext(d, "TICKET ID")));
    rows
}

/// tickets `read_details`: the previous TICKETS rows by ticket id (from the data file, else the master).
pub fn read_details(work: &Path) -> Result<BTreeMap<String, Detail>> {
    let data = work.join(super::engine::DATA_NAME);
    let path = if data.exists() { data } else { work.join(MASTER_NAME) };
    if !path.exists()
        || !super::book::sheet_names(&path)
            .iter()
            .any(|n| n == super::engine::DETAIL_SHEET)
    {
        return Ok(BTreeMap::new());
    }
    let rows = super::book::rows(&path, Some(super::engine::DETAIL_SHEET), false)?;
    let Some(head) = rows.first() else {
        return Ok(BTreeMap::new());
    };
    let head: Vec<String> = head.iter().map(|h| or_text(h.as_ref())).collect();
    let mut out = BTreeMap::new();
    for v in &rows[1..] {
        let mut r: Detail = head
            .iter()
            .enumerate()
            .map(|(i, h)| (h.clone(), v.get(i).cloned().flatten().unwrap_or(V::s(""))))
            .collect();
        if super::truthy(r.get("TICKET ID")) {
            let id = or_text(r.get("TICKET ID"));
            r.insert("TICKET ID".into(), V::s(id.clone()));
            out.insert(id, r);
        }
    }
    Ok(out)
}

/// tickets `portal_tickets`: every ticket of the account into its ticket file, the recent / open claims read in
/// full into `details`, the replies to claims waiting on us (sent when `reply`); the order lines with a ticket.
#[allow(clippy::too_many_arguments)]
pub fn portal_tickets(
    portal: &dyn Portal,
    account: &str,
    input: &Path,
    cached: &BTreeMap<String, Detail>,
    details: &mut Vec<Detail>,
    replies: &mut Vec<String>,
    reply: bool,
    today: NaiveDate,
) -> Result<HashSet<String>> {
    let since = super::midnight(today - TimeDelta::days(num("MYNTRA_SPF_DETAIL_DAYS", 120) as i64));
    let all = portal.tickets("PPMP", None, 500)?;
    let recent = portal.tickets("PPMP", Some(since), 500)?;
    let mut seen = HashSet::new();
    let mut rows: Vec<Value> = all
        .into_iter()
        .chain(recent)
        .filter(|t| seen.insert(t["ticketId"].to_string()))
        .collect();
    *details = ticket_details(portal, account, &rows, cached, today);
    let reason: HashMap<String, String> = details
        .iter()
        .filter(|d| super::truthy(d.get("REASON")))
        .map(|d| (dtext(d, "TICKET ID"), dtext(d, "REASON")))
        .collect();
    for t in rows.iter_mut() {
        let r = reason.get(&pystr(&t["ticketId"])).cloned();
        t["validationReason"] = r.map_or(Value::Null, Value::String);
    }
    write_ticket_file(&input.join(account).join(TICKET_FILE), &rows)?;
    replies.extend(reply_waiting(portal, account, &rows, reply));
    Ok(rows
        .iter()
        .filter(|t| !falsy(&t["orderLineId"]))
        .map(|t| norm_text(&s(&t["orderLineId"])))
        .collect())
}

/// tickets `reply_for`: (rule, reply) for a support thread (newest first); None when we spoke last.
pub fn reply_for(comments: &[Value]) -> Option<(String, &'static str)> {
    if comments.first().is_some_and(|c| OURS.is_match(&s(&c["user"]))) {
        return None;
    }
    let empty = json!({});
    let theirs = comments
        .iter()
        .find(|c| !OURS.is_match(&s(&c["user"])))
        .unwrap_or(&empty);
    let text = plain(&theirs["comment"]);
    for (i, (p, reply)) in REPLY_RULES.iter().enumerate() {
        if p.is_match(&text) {
            return Some((format!("rule {}", i + 1), reply));
        }
    }
    Some(("default".into(), DEFAULT_REPLY))
}

/// tickets `reply_waiting`.
pub fn reply_waiting(portal: &dyn Portal, account: &str, rows: &[Value], live: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for t in rows.iter().filter(|t| s(&t["status"]) == AWAITING_US) {
        let tid = pystr(&t["ticketId"]);
        let one = || -> Result<Option<String>> {
            let claim = portal.claim(&tid)?;
            if s(&claim["status"]) != AWAITING_US || falsy(&claim["fwTicketId"]) || falsy(&claim["description"]) {
                return Ok(None);
            }
            let Some((rule, reply)) = reply_for(&portal.comments(&s(&claim["fwTicketId"]))?) else {
                return Ok(Some(format!("{account} SPF {tid}: we replied last, left")));
            };
            if live {
                portal.reply(&claim, reply)?;
                portal.pause(1.2);
            }
            Ok(Some(format!(
                "{account} SPF {tid} waiting on us: {} ({rule})",
                if live { "replied" } else { "would reply" }
            )))
        };
        match one() {
            Ok(Some(l)) => lines.push(l),
            Ok(None) => {}
            Err(e) => lines.push(format!(
                "{account} SPF {tid} waiting on us: reply failed ({})",
                cut(&format!("{e:#}"), 60)
            )),
        }
    }
    lines
}

// ------------------------------------------------------------------------------------------------ disputes

fn dispute_text(claim: &Value) -> &'static str {
    let reason = ["rejectReason", "rejectReasonDescription", "validationReason"]
        .iter()
        .map(|k| s(&claim[*k]))
        .collect::<Vec<_>>()
        .join(" ");
    if TAT_REJECT.is_match(&reason) {
        TAT_DISPUTE_TEXT
    } else {
        DISPUTE_TEXT
    }
}

fn dispute_due(row: &Detail, master: Option<&Row>, today: NaiveDate) -> bool {
    let reason = dtext(row, "REASON");
    if dtext(row, "STATUS") != "REJECT" || SUPERSEDED.is_match(&reason) {
        return false;
    }
    let Some(m) = master else { return false };
    if NOT_PICKED_REJECT.is_match(&reason) || not_worked(m) || resolved(m) || pod_yes(m) {
        return false;
    }
    if dtext(row, "CATEGORY") == category_name(DELAYED) && env("MYNTRA_SPF_DISPUTE_DELAYED", "") != "1" {
        return false;
    }
    let wait = num("MYNTRA_SPF_DISPUTE_DAYS", 0) as i64;
    if wait <= 0 {
        return true;
    }
    NaiveDate::parse_from_str(&cut(&super::text(row.get("LAST UPDATED")), 11), "%d-%b-%Y")
        .is_ok_and(|u| (today - u).num_days() >= wait)
}

fn pickup_due(row: &Detail, master: Option<&Row>) -> bool {
    if dtext(row, "STATUS") != "REJECT" || !NOT_PICKED_REJECT.is_match(&dtext(row, "REASON")) {
        return false;
    }
    if super::truthy(row.get(PICKUP_CHECK)) || super::truthy(row.get("SUPPORT TICKET")) {
        return false;
    }
    master.is_none_or(|m| !(not_worked(m) || resolved(m)))
}

/// tickets `disputes`: (account -> ticket ids to dispute, account -> the TICKETS rows (indexes into `details`) whose
/// pickup is to be tracked).
pub fn disputes(
    work: &Path,
    today: NaiveDate,
    details: &BTreeMap<String, Vec<Detail>>,
    skip: &HashSet<Key>,
) -> Result<(BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<usize>>)> {
    let (mut out, mut pick) = (BTreeMap::new(), BTreeMap::new());
    for name in SHEETS {
        let mut rows: HashMap<String, Row> = HashMap::new();
        for r in master_rows(&work.join(MASTER_NAME), name, false)? {
            let key = (norm(r.get("order_line_id")), norm(r.get("return_id")));
            if !skip.contains(&key) {
                rows.insert(key.0, r);
            }
        }
        let empty = Vec::new();
        let ds = details.get(name).unwrap_or(&empty);
        let due: Vec<String> = ds
            .iter()
            .filter(|d| dispute_due(d, rows.get(&norm(d.get("ORDER LINE ID"))), today))
            .map(|d| dtext(d, "TICKET ID"))
            .collect();
        if !due.is_empty() {
            out.insert(name.to_string(), due);
        }
        let check: Vec<usize> = ds
            .iter()
            .enumerate()
            .filter(|(_, d)| pickup_due(d, rows.get(&norm(d.get("ORDER LINE ID")))))
            .map(|(i, _)| i)
            .collect();
        if !check.is_empty() {
            pick.insert(name.to_string(), check);
        }
    }
    Ok((out, pick))
}

/// tickets `open_disputes`.
pub fn open_disputes(portal: Option<&dyn Portal>, account: &str, ids: &[String], live: bool) -> Vec<String> {
    let Some(portal) = portal.filter(|_| live) else {
        return vec![format!(
            "{account} SPF disputes: {} due, none opened (MYNTRA_SPF_DISPUTE is off)",
            ids.len()
        )];
    };
    let (mut done, mut failed, mut again, mut closed) = (0, 0, Vec::new(), 0);
    for tid in ids {
        let r = (|| -> Result<()> {
            let claim = portal.claim(tid)?;
            if s(&claim["status"]) != "REJECT" {
                closed += 1;
                return Ok(());
            }
            if !falsy(&claim["fwTicketId"]) {
                again.push(tid.clone());
                return Ok(());
            }
            portal.dispute(&claim, dispute_text(&claim))?;
            done += 1;
            portal.pause(1.2);
            Ok(())
        })();
        if r.is_err() {
            failed += 1;
        }
    }
    let due = ids.len() - again.len() - closed;
    let mut lines = Vec::new();
    if due > 0 {
        lines.push(format!(
            "{account} SPF disputes: {done} opened of {due} due{}",
            if failed > 0 {
                format!(", {failed} failed")
            } else {
                String::new()
            }
        ));
    }
    if !again.is_empty() {
        lines.push(format!(
            "{account} SPF: {} rejected again after a dispute (the portal takes no second one; Partner Support): {}{}",
            again.len(),
            again.iter().take(20).cloned().collect::<Vec<_>>().join(", "),
            if again.len() > 20 { " ..." } else { "" }
        ));
    }
    lines
}

/// tickets `track_pickup` on what the tracker found (ok, scans, error, the courier's last words): (PICKED_MARK /
/// NOT_PICKED_MARK / "", evidence).
pub fn pickup_verdict(ok: bool, events: &[crate::awb::Event], error: &str, status_raw: &str) -> (String, String) {
    if !ok || events.is_empty() {
        return (
            String::new(),
            if error.is_empty() {
                "no tracking".into()
            } else {
                error.to_string()
            },
        );
    }
    let mut ev: Vec<&crate::awb::Event> = events.iter().collect();
    ev.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    for e in ev {
        if PICKUP_SCAN.is_match(&e.status) {
            let w = cut(&e.timestamp, 16).replace('T', " ");
            let place = if e.location.is_empty() {
                String::new()
            } else {
                format!(" ({})", e.location)
            };
            return (PICKED_MARK.into(), format!("{} on {w}{place}", e.status));
        }
    }
    (NOT_PICKED_MARK.into(), format!("no pickup scan, last: {status_raw}"))
}

/// What the courier tracking of an AWB gave: (ok, scans, error, the courier's last words).
pub type Tracked = (bool, Vec<crate::awb::Event>, String, String);

/// tickets `check_pickups`: each "not picked by Myntra" claim's forward AWB tracked; the rows get PICKUP CHECK.
pub fn check_pickups(
    portal: &dyn Portal,
    account: &str,
    rows: &mut [&mut Detail],
    live: bool,
    track: &dyn Fn(&str) -> Tracked,
) -> Vec<String> {
    let (mut picked, mut not_picked, mut unknown, mut failed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for d in rows.iter_mut() {
        let tid = dtext(d, "TICKET ID");
        let r = (|| -> Result<()> {
            let claim = portal.claim(&tid)?;
            let awb = s(&claim["trackingId"]).trim().to_string();
            if s(&claim["status"]) != "REJECT" || !falsy(&claim["fwTicketId"]) {
                return Ok(());
            }
            let (verdict, evidence) = if awb.is_empty() {
                (String::new(), "no AWB on the claim".to_string())
            } else {
                let (ok, ev, err, raw) = track(&awb);
                pickup_verdict(ok, &ev, &err, &raw)
            };
            if verdict == PICKED_MARK {
                if live {
                    let text = format!(
                        "Hi Team, the courier tracking of AWB {awb} shows the shipment was picked up from us: {evidence}. It was picked by Myntra's courier and has not been received back at our warehouse. Kindly re-check the tracking and approve the claim."
                    );
                    portal.dispute(&claim, &text)?;
                    portal.pause(1.2);
                    d.insert(
                        PICKUP_CHECK.into(),
                        V::s(cut(&format!("{PICKED_MARK} - disputed ({evidence})"), 300)),
                    );
                }
                picked.push(tid.clone());
            } else if verdict == NOT_PICKED_MARK {
                d.insert(
                    PICKUP_CHECK.into(),
                    V::s(cut(&format!("{NOT_PICKED_MARK} ({awb}: {evidence})"), 300)),
                );
                not_picked.push(tid.clone());
            } else {
                unknown.push(format!(
                    "{tid} ({}: {})",
                    if awb.is_empty() { "-" } else { &awb },
                    cut(&evidence, 40)
                ));
            }
            Ok(())
        })();
        if r.is_err() {
            failed.push(tid);
        }
    }
    let mut lines = Vec::new();
    let first = |v: &[String]| v.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
    if !picked.is_empty() {
        lines.push(format!(
            "{account} SPF not-picked rejections: {} picked up per tracking, {}: {}",
            picked.len(),
            if live {
                "disputed"
            } else {
                "would dispute (MYNTRA_SPF_DISPUTE is off)"
            },
            first(&picked)
        ));
    }
    if !not_picked.is_empty() {
        lines.push(format!(
            "{account} SPF not-picked rejections: {} really not picked, left, marked {NOT_PICKED_STATUS}: {}",
            not_picked.len(),
            first(&not_picked)
        ));
    }
    if !unknown.is_empty() || !failed.is_empty() {
        let all: Vec<String> = unknown.into_iter().chain(failed).collect();
        lines.push(format!(
            "{account} SPF not-picked rejections not checked (no tracking / failed): {}",
            first(&all)
        ));
    }
    lines
}

/// tickets `sjit_tat_disputes`.
pub fn sjit_tat_disputes(
    portal: &dyn Portal,
    account: &str,
    sjit_tickets: &[Value],
    live: bool,
    today: NaiveDate,
) -> Vec<String> {
    let rejected: Vec<&Value> = sjit_tickets
        .iter()
        .filter(|t| {
            let why = if !falsy(&t["validationReason"]) {
                s(&t["validationReason"])
            } else if !falsy(&t["rejectReason"]) {
                s(&t["rejectReason"])
            } else {
                "TAT_within_180".into()
            };
            s(&t["status"]).to_uppercase() == "REJECT" && SJIT_TAT_REJECT.is_match(&why)
        })
        .collect();
    if rejected.is_empty() {
        return Vec::new();
    }
    enum Got {
        Due(Value, i64),
        Why(&'static str),
        Nothing,
    }
    let got: Vec<Got> = rejected
        .iter()
        .map(|t| {
            let one = || -> Result<Got> {
                let claim = portal.claim(&pystr(&t["ticketId"]))?;
                if s(&claim["status"]) != "REJECT"
                    || !falsy(&claim["fwTicketId"])
                    || !SJIT_TAT_REJECT.is_match(&s(&claim["validationReason"]))
                {
                    return Ok(Got::Nothing);
                }
                let age = sjit_grn_age(&claim, today);
                let why = sjit_grn_reason(age);
                if !why.is_empty() {
                    return Ok(Got::Why(why));
                }
                let item = portal.sjit_item(&s(&claim["factCoreId"]))?;
                if s(&item["itemStatus"]).to_uppercase() != "SHIPPED" {
                    return Ok(Got::Why(SJIT_BACK));
                }
                Ok(Got::Due(claim, age.unwrap_or(0)))
            };
            one().unwrap_or(Got::Why(SJIT_FAILED))
        })
        .collect();
    let due: Vec<(&Value, i64)> = got
        .iter()
        .filter_map(|g| if let Got::Due(c, a) = g { Some((c, *a)) } else { None })
        .collect();
    let rest = [SJIT_GRN_YOUNG, SJIT_GRN_OLD, SJIT_BACK, SJIT_FAILED, SJIT_NO_GRN]
        .iter()
        .filter_map(|k| {
            let n = got.iter().filter(|g| matches!(g, Got::Why(w) if w == k)).count();
            (n > 0).then(|| format!("{n} {}", k.to_lowercase()))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let name = format!("{account} SJIT claims rejected under 180 days from GRN");
    if due.is_empty() {
        return vec![format!(
            "{name}: none due for a dispute{}",
            if rest.is_empty() {
                String::new()
            } else {
                format!(" ({rest})")
            }
        )];
    }
    if !live {
        return vec![format!(
            "{name}: {} due for a dispute (MYNTRA_SPF_DISPUTE is off){}",
            due.len(),
            if rest.is_empty() {
                String::new()
            } else {
                format!("; {rest}")
            }
        )];
    }
    let (mut done, mut failed) = (Vec::new(), 0);
    for (claim, age) in &due {
        let grn = cut(&pystr(&or_first(&claim["grnDate"], &claim["inwardDate"])), 10);
        let text = format!(
            "Hi Team, this item was GRN'd at your warehouse on {grn} ({age} days ago), so it is within the 180-240 day window now, and it has neither been returned to us nor settled. Kindly re-check and approve the claim."
        );
        match portal.dispute(claim, &text) {
            Ok(()) => {
                done.push(pystr(&claim["ticketId"]));
                portal.pause(1.2);
            }
            Err(_) => failed += 1,
        }
    }
    vec![format!(
        "{name}: {} disputed of {} due{}{}{}",
        done.len(),
        due.len(),
        if failed > 0 {
            format!(", {failed} failed")
        } else {
            String::new()
        },
        if done.is_empty() {
            String::new()
        } else {
            format!(": {}", done.iter().take(20).cloned().collect::<Vec<_>>().join(", "))
        },
        if rest.is_empty() {
            String::new()
        } else {
            format!("; {rest}")
        }
    )]
}

// ------------------------------------------------------------------------------------------------ raising claims

/// tickets `resolve_raised`: the real tickets of claims just raised, asked every 20 s for a while.
pub fn resolve_raised(
    portal: &dyn Portal,
    olis: &[String],
    since: NaiveDateTime,
    cats: &HashMap<String, String>,
) -> Vec<Value> {
    let want: HashSet<String> = olis.iter().map(|o| norm_text(o)).collect();
    let mut found: super::engine::Ordered<String, Value> = super::engine::Ordered::new();
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs_f64(60.0 * num("MYNTRA_SPF_RESOLVE_MINUTES", 2) as f64);
    loop {
        if let Ok(rows) = portal.tickets("PPMP", Some(since - TimeDelta::minutes(10)), 200) {
            for t in rows {
                let oli = norm_text(&s(&t["orderLineId"]));
                if want.contains(&oli)
                    && (!found.contains(&oli) || cats.get(&oli).is_some_and(|c| *c == pystr(&t["issueCategory"])))
                {
                    found.insert(oli, t);
                }
            }
        }
        if found.len() == want.len() || std::time::Instant::now() > deadline {
            break;
        }
        portal.pause(20.0);
    }
    found.into_values()
}

/// tickets `raise_claims`: this account's claims raised (live) or listed; the real tickets waited for and written as
/// the new ticket file, the rest as "BOT JOB <job id>"; their TICKETS rows into `details`.
pub fn raise_claims(
    portal: Option<&dyn Portal>,
    account: &str,
    wanted: &BTreeMap<String, Vec<String>>,
    input: &Path,
    live: bool,
    seller: Option<i64>,
    details: &mut Vec<Detail>,
) -> Result<Vec<String>> {
    let cap = num("MYNTRA_SPF_TICKET_MAX", SPF_BULK_MAX as i64) as usize;
    let (mut lines, mut raised, mut unsure) = (Vec::new(), Vec::<Value>::new(), Vec::<Value>::new());
    let started = Local::now().naive_local();
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    for cat in [RNR, TRANSIT, DELAYED] {
        let ids = wanted.get(cat).cloned().unwrap_or_default();
        if ids.is_empty() {
            continue;
        }
        let todo = &ids[..ids.len().min(cap)];
        let rest = ids.len() - todo.len();
        let more = if rest > 0 {
            format!(", {rest} left for the next run")
        } else {
            String::new()
        };
        let Some(portal) = portal.filter(|_| live) else {
            lines.push(format!(
                "{account} {}: {} due (not raised: tickets off){more}",
                category_name(cat),
                todo.len()
            ));
            continue;
        };
        let issue = if cat == TRANSIT { RNR } else { cat };
        let mut jobs = Vec::new();
        for part in todo.chunks(SPF_BULK_MAX) {
            let ids: Vec<Value> = part.iter().map(|o| json!(o)).collect();
            match portal.bulk_claim(&ids, issue, description(cat), "PPMP", seller) {
                Ok(job) => {
                    jobs.push(job);
                    raised.extend(part.iter().map(|o| {
                        json!({"ticketId": format!("BOT JOB {job}"), "orderLineId": o, "issueCategory": issue,
                               "status": "RAISED BY BOT", "createdOn": now, "_ours": cat})
                    }));
                }
                Err(e) if portal.unsure(&e) => {
                    unsure.extend(
                        part.iter()
                            .map(|o| json!({"orderLineId": o, "issueCategory": issue, "_ours": cat})),
                    );
                }
                Err(e) => lines.push(format!(
                    "{account} {}: {} NOT raised: {}",
                    category_name(cat),
                    part.len(),
                    cut(&format!("{e:#}"), 80)
                )),
            }
        }
        if !jobs.is_empty() {
            let n = raised.iter().filter(|t| t["_ours"] == cat).count();
            let j: Vec<String> = jobs.iter().map(i64::to_string).collect();
            lines.push(format!(
                "{account} {}: {n} raised (job {}){more}",
                category_name(cat),
                j.join(", ")
            ));
        }
    }
    if let Some(portal) = portal
        && (!raised.is_empty() || !unsure.is_empty())
    {
        let both: Vec<&Value> = raised.iter().chain(unsure.iter()).collect();
        let olis: Vec<String> = both.iter().map(|t| s(&t["orderLineId"])).collect();
        let cats: HashMap<String, String> = both
            .iter()
            .map(|t| (s(&t["orderLineId"]), s(&t["issueCategory"])))
            .collect();
        let real = resolve_raised(portal, &olis, started, &cats);
        let got: HashSet<String> = real.iter().map(|t| norm_text(&s(&t["orderLineId"]))).collect();
        write_ticket_file(&input.join(account).join(NEW_FILE), &real)?;
        let left: Vec<Value> = raised
            .iter()
            .filter(|t| !got.contains(&s(&t["orderLineId"])))
            .cloned()
            .collect();
        write_ticket_file(&input.join(account).join(BOT_FILE), &left)?;
        details.extend(real.iter().map(|t| detail_row(account, t, &json!({}), &[])));
        let missing = raised
            .iter()
            .filter(|t| !got.contains(&norm_text(&s(&t["orderLineId"]))))
            .count();
        if missing > 0 {
            lines.push(format!(
                "{account}: {missing} claims raised but no ticket id yet (BOT JOB, next run)"
            ));
        }
        if !unsure.is_empty() {
            let seen = unsure
                .iter()
                .filter(|t| got.contains(&norm_text(&s(&t["orderLineId"]))))
                .count();
            lines.push(format!(
                "{account}: {} claims sent but the portal's answer was lost: {seen} have their ticket, {} not seen yet (not sent again; the next run checks the portal)",
                unsure.len(),
                unsure.len() - seen
            ));
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_rules_like_python() {
        let c = |u: &str, t: &str| json!({"user": u, "comment": t});
        assert_eq!(reply_for(&[c("Ravi - Vendor", "x")]), None);
        assert_eq!(
            reply_for(&[c("Sellersupport", "<p>Please share the shipping label</p>")]).map(|r| r.0),
            Some("rule 1".into())
        );
        assert_eq!(
            reply_for(&[c("Agent", "Kindly upload the POD")]).map(|r| r.0),
            Some("rule 2".into())
        );
        assert_eq!(reply_for(&[c("Agent", "hello")]).map(|r| r.0), Some("default".into()));
        assert_eq!(plain(&json!("<b>:</b>  Hi&nbsp;there ")), "Hi there");
    }

    #[test]
    fn pickup_verdicts() {
        let ev = |t: &str, st: &str| crate::awb::Event {
            timestamp: t.into(),
            status: st.into(),
            location: "Surat".into(),
            remark: String::new(),
        };
        let (v, e) = pickup_verdict(
            true,
            &[
                ev("2026-12-02T10:00:00", "NotPicked"),
                ev("2026-12-03T11:30:00", "PickupReceived"),
            ],
            "",
            "x",
        );
        assert_eq!(
            (v.as_str(), e.as_str()),
            (PICKED_MARK, "PickupReceived on 2026-12-03 11:30 (Surat)")
        );
        assert_eq!(
            pickup_verdict(true, &[ev("2026-12-02T10:00:00", "RTO")], "", "RTO").0,
            NOT_PICKED_MARK
        );
        assert_eq!(pickup_verdict(false, &[], "", "").1, "no tracking");
    }

    #[test]
    fn history_in_order() {
        let h = json!("{\"REJECT\": \"10-01-2026 18:37:21\", \"OPEN\": \"09-30-2026 17:28:03\"}");
        assert_eq!(history_text(&h), "OPEN 30-Sep 17:28 > REJECT 01-Oct 18:37");
    }
}
