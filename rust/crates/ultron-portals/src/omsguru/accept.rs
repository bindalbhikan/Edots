//! Accept a return in OMSGuru as Good, the way its Quick Returns screen does (Orders > Quick Returns, manual mode,
//! Accept Return), and write the ERP date in the order's notes (Python `workings/erp_oms_return/accept.py`). It never
//! touches Putaways, so OMSGuru's stock does not change.
//!
//! One AWB at a time: every SKU the ERP booked in under that AWB goes on one form. Nothing is sent when a SKU is not
//! on the form or the ERP's qty is above what was sent, and the result is read back from the order page. The steps
//! are written against [`Portal`], so they run the same on the real session ([`OmsStock`]) and on a test's pages.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Html};
use serde_json::{Value, json};

use super::html::{attr, next_sibling, root, select, select_one, text};
use super::returns::parse_order_page;
use super::stock::{OmsStock, StockError};

type Result<T> = std::result::Result<T, StockError>;

/// Every unit of the item back.
pub const RECEIVED: [&str; 2] = ["Return Received", "Cancelled Return Received"];
/// Only some units back: the rest is still open, so the order is not "already accepted" (12 Dec 2026).
pub const PARTIAL: [&str; 2] = ["Partial Return Received", "Partial Cancelled Return Received"];
pub const CANCELLED: [&str; 2] = ["Cancelled", "Cancelled Before Shipping"];

static STATUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"class="label label-\w+ status">\s*([^<]+?)\s*</span>"#).expect("status"));
static SKU_ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^data\[SkuQty\]\[(\d+)\]\[sku_code\]$").expect("sku row"));
static REASON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:message|msg|error|reason)"\s*:\s*"([^"]+)""#).expect("reason"));
static RETURN_TRACKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<dt>Return Tracking Id</dt>\s*<dd>\s*([^&<\s]*)").expect("tracker"));
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<meta name="csrf-token" content="([^"]+)""#).expect("token"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("spaces"));
static DISPATCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Dispatch Warehouse\s+(Warehouse \d+)").expect("dispatch"));

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(StockError::Failed(msg.into()))
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// What the steps need of OMSGuru: the search box, a page read (with the session's retries), a form POST sent once.
pub trait Portal {
    fn search(&self, term: &str, kind: &str) -> Result<Vec<String>>;
    /// A page of the site by its path (`/orders/view/1`).
    fn page(&self, path: &str) -> Result<String>;
    /// (HTTP status, body) of a form POST to a path.
    fn post(&self, path: &str, form: Vec<(String, String)>) -> Result<(u16, String)>;
}

impl Portal for OmsStock {
    fn search(&self, term: &str, kind: &str) -> Result<Vec<String>> {
        OmsStock::search(self, term, kind)
    }
    fn page(&self, path: &str) -> Result<String> {
        Ok(self.get(&format!("{}{path}", self.base))?.text())
    }
    fn post(&self, path: &str, form: Vec<(String, String)>) -> Result<(u16, String)> {
        let r = OmsStock::post(self, &format!("{}{path}", self.base), form)?;
        Ok((r.status, r.text()))
    }
}

/// One AWB's try.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub awb: String,
    /// Accepted, Already accepted, Partly received in OMS, OMS shows cancelled, Not found in OMS, SKU not on the
    /// form, Qty above sent, Would accept (a test run), Failed
    pub outcome: String,
    pub order: String,
    pub status: String,
    pub return_awb: String,
    pub note: bool,
    pub order_no: String,
    pub order_date: String,
    pub channel: String,
    pub detail: String,
    pub skus: Vec<(String, i64)>,
    /// when only some forms went through: the SKUs fully on those forms
    pub done: BTreeSet<String>,
}

impl Outcome {
    /// What the try answered, as Python's `result_of` records it.
    pub fn to_json(&self) -> Value {
        json!({
            "outcome": self.outcome, "detail": self.detail, "done": self.done, "note": self.note,
            "order_no": self.order_no, "order_date": self.order_date, "channel": self.channel,
            "return_awb": self.return_awb, "status": self.status,
        })
    }
}

/// (the order page, the status of each item, the return AWB).
pub fn read_order(p: &dyn Portal, order_id: &str) -> Result<(String, Vec<String>, String)> {
    let html = p.page(&format!("/orders/view/{order_id}"))?;
    Ok(order_state(html))
}

/// [`read_order`] on a page already read.
pub fn order_state(html: String) -> (String, Vec<String>, String) {
    let tracker = RETURN_TRACKER
        .captures(&html)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let statuses = STATUS.captures_iter(&html).map(|c| c[1].trim().to_string()).collect();
    (html, statuses, tracker)
}

/// The SKUs (capitals) of the items only partly received on these order pages; None when such an item's SKU cannot
/// be read from its page, or when there is none.
pub fn partly_received<'a>(pages: impl Iterator<Item = &'a str>) -> Result<Option<BTreeSet<String>>> {
    let mut out = BTreeSet::new();
    for html in pages {
        let (items, _) = parse_order_page(html).map_err(|e| StockError::Failed(e.to_string()))?;
        for it in items {
            if PARTIAL.contains(&it.status.as_str()) {
                if it.sku.is_empty() {
                    return Ok(None);
                }
                out.insert(it.sku.to_uppercase());
            }
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The order's number, date and channel, as its page shows them.
pub fn details(res: &mut Outcome, html: &str) {
    let doc = Html::parse_document(html);
    for dt in select(root(&doc), "dt") {
        let label = text(dt).trim_end_matches(':').trim().to_lowercase();
        let value = next_sibling(dt, "dd").map(text).unwrap_or_default();
        if label == "order" && res.order_no.is_empty() {
            res.order_no = cut(&value, 60);
        } else if label == "order date" && res.order_date.is_empty() {
            res.order_date = cut(&value, 30);
        } else if label == "channel" && res.channel.is_empty() {
            let last = value.rsplit(" - ").next().unwrap_or("");
            res.channel = cut(last, 40);
        }
    }
}

fn token(html: &str) -> String {
    TOKEN.captures(html).map(|c| c[1].to_string()).unwrap_or_default()
}

/// The note on the order (once: a note already on the page is not added again); true when the page then shows it.
pub fn add_note(p: &dyn Portal, order_id: &str, html: &str, note: &str) -> Result<bool> {
    if html.contains(note) {
        return Ok(true);
    }
    let (status, _) = p.post(
        &format!("/orders/addInvoiceNote/{order_id}"),
        vec![("data[note]".into(), note.into()), ("oms_token".into(), token(html))],
    )?;
    if status != 200 {
        return Ok(false);
    }
    Ok(p.page(&format!("/orders/view/{order_id}"))?.contains(note))
}

/// A SKU's rows on a form: (the row's number, the qty that row takes; None = the form sets no limit).
pub type Rows = Vec<(String, Option<i64>)>;
/// A form POST as sent: (path, fields).
pub type Post = (String, Vec<(String, String)>);

/// One input of a return form.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub name: String,
    pub kind: Option<String>,
    pub value: Option<String>,
    pub max: Option<String>,
}

/// A return form as read from the page: what filling it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct ReturnForm {
    pub action: String,
    pub inputs: Vec<Input>,
    /// (name, the value of its selected option: None when no option is selected or it has no value)
    pub selects: Vec<(String, Option<String>)>,
    /// the form's text, spaces folded
    pub text: String,
}

impl ReturnForm {
    fn of(form: ElementRef<'_>) -> Self {
        let inputs = select(form, "input")
            .into_iter()
            .map(|i| Input {
                name: attr(i, "name").unwrap_or_default().to_string(),
                kind: attr(i, "type").map(String::from),
                value: attr(i, "value").map(String::from),
                max: attr(i, "max").map(String::from),
            })
            .collect();
        let selects = select(form, "select")
            .into_iter()
            .filter_map(|s| {
                let name = attr(s, "name").filter(|n| !n.is_empty())?;
                let chosen = select_one(s, "option[selected]").map(|o| attr(o, "value").map(String::from));
                Some((name.to_string(), chosen.flatten()))
            })
            .collect();
        Self {
            action: attr(form, "action").unwrap_or_default().to_string(),
            inputs,
            selects,
            text: SPACES.replace_all(&text(form), " ").into_owned(),
        }
    }

    /// The forms (id ReturnForm...) of a Quick Returns answer.
    pub fn all_of(html: &str) -> Vec<Self> {
        let doc = Html::parse_document(html);
        select(root(&doc), "form")
            .into_iter()
            .filter(|f| attr(*f, "id").unwrap_or("").starts_with("ReturnForm"))
            .map(Self::of)
            .collect()
    }

    /// {SKU in capitals: [(its row on the form, the qty that row takes; None = the form sets no limit)]}, SKUs in the
    /// order the form lists them.
    pub fn rows(&self) -> Vec<(String, Rows)> {
        let mut rows: Vec<(String, Rows)> = vec![];
        for i in &self.inputs {
            let Some(m) = SKU_ROW.captures(&i.name) else { continue };
            let n = m[1].to_string();
            let good = format!("data[SkuQty][{n}][good]");
            let top = self
                .inputs
                .iter()
                .find(|x| x.name == good)
                .and_then(|g| g.max.clone())
                .unwrap_or_default()
                .trim()
                .to_string();
            let room = (!top.is_empty() && top.chars().all(|c| c.is_ascii_digit()))
                .then(|| top.parse().ok())
                .flatten();
            let sku = i.value.clone().unwrap_or_default().trim().to_uppercase();
            match rows.iter_mut().find(|(s, _)| *s == sku) {
                Some(slot) => slot.1.push((n, room)),
                None => rows.push((sku, vec![(n, room)])),
            }
        }
        rows
    }
}

fn set(body: &mut Vec<(String, String)>, name: &str, value: String) {
    match body.iter_mut().find(|(k, _)| k == name) {
        Some(slot) => slot.1 = value,
        None => body.push((name.to_string(), value)),
    }
}

fn want(wanted: &[(String, i64)], sku: &str) -> i64 {
    wanted.iter().find(|(s, _)| s == sku).map_or(0, |(_, n)| *n)
}

/// The fields to post for these SKU quantities, spread over the SKU's rows, or Err(why).
pub fn fill(
    form: &ReturnForm,
    wanted: &[(String, i64)],
    warehouses: &[(String, String)],
    erp_type: Option<&str>,
) -> std::result::Result<Vec<(String, String)>, String> {
    let mut body: Vec<(String, String)> = vec![];
    for i in &form.inputs {
        let skip = matches!(
            i.kind.as_deref(),
            Some("radio" | "checkbox" | "file" | "submit" | "button")
        );
        if !i.name.is_empty() && !skip {
            set(&mut body, &i.name, i.value.clone().unwrap_or_default());
        }
    }
    for (name, chosen) in &form.selects {
        set(&mut body, name, chosen.clone().unwrap_or_default());
    }
    let rows = form.rows();
    if wanted.iter().any(|(s, _)| !rows.iter().any(|(r, _)| r == s)) {
        return Err("SKU not on the form".into());
    }
    for (sku, on_form) in &rows {
        let mut left = want(wanted, sku);
        for (n, room) in on_form {
            let take = room.map_or(left, |r| left.min(r));
            set(&mut body, &format!("data[SkuQty][{n}][good]"), take.to_string());
            set(&mut body, &format!("data[SkuQty][{n}][bad]"), "0".into());
            left -= take;
        }
        if left != 0 {
            return Err("Qty above sent".into());
        }
    }
    let dispatch = DISPATCH.captures(&form.text).map(|c| c[1].to_string());
    let warehouse = warehouses
        .iter()
        .find(|(_, v)| dispatch.as_deref() == Some(v.as_str()))
        .map(|(k, _)| k.clone())
        .unwrap_or_default();
    if warehouse.is_empty() {
        return Err("No dispatch warehouse on the form".into());
    }
    set(&mut body, "data[Invoice][return_warehouse_id]", warehouse);
    // an order OMSGuru has no return on yet (Ready to ship, Delivered ...) asks the type: as the ERP booked it
    if form
        .selects
        .iter()
        .any(|(n, _)| n == "data[Invoice][confirm_return_type]")
    {
        let Some(kind) = erp_type.filter(|t| !t.is_empty()) else {
            return Err("Return type needed".into());
        };
        let v = if kind.to_lowercase().contains("customer") {
            "customer"
        } else {
            "courier"
        };
        set(&mut body, "data[Invoice][confirm_return_type]", v.into());
    }
    Ok(body)
}

/// Why OMSGuru refused a posted form; "" when it did not.
pub fn refusal(status: u16, body: &str) -> String {
    if status != 200 {
        return format!("HTTP {status}");
    }
    if !body.replace(' ', "").contains(r#""result":"Fail""#) {
        return String::new();
    }
    REASON
        .captures(body)
        .map(|c| cut(&c[1], 80))
        .unwrap_or_else(|| "OMSGuru answered Fail".into())
}

/// One form's part of the AWB.
pub type Part = Vec<(String, i64)>;

/// Each SKU's qty on the forms that have it, up to what each takes: ([(form index, part)], qty left, the SKUs on no
/// form). An AWB can open several forms (an order split in parts).
pub fn split_on_forms(forms: &[ReturnForm], wanted: &[(String, i64)]) -> (Vec<(usize, Part)>, Part, BTreeSet<String>) {
    let mut left: Part = wanted.to_vec();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut plan = vec![];
    for (fi, form) in forms.iter().enumerate() {
        let mut part: Part = vec![];
        for (sku, on_form) in form.rows() {
            seen.insert(sku.clone());
            let Some(slot) = left.iter_mut().find(|(s, _)| *s == sku) else {
                continue;
            };
            if slot.1 == 0 {
                continue;
            }
            let take = if on_form.iter().any(|(_, r)| r.is_none()) {
                slot.1
            } else {
                slot.1.min(on_form.iter().filter_map(|(_, r)| *r).sum())
            };
            if take != 0 {
                part.push((sku.clone(), take));
                slot.1 -= take;
            }
        }
        if !part.is_empty() {
            plan.push((fi, part));
        }
    }
    let unknown = wanted
        .iter()
        .map(|(s, _)| s.clone())
        .filter(|s| !seen.contains(s))
        .collect();
    (plan, left.into_iter().filter(|(_, n)| *n != 0).collect(), unknown)
}

/// The return forms Quick Returns opens for an AWB, in manual mode, Good: searching accepts nothing.
pub fn open_form(p: &dyn Portal, awb: &str) -> Result<Vec<ReturnForm>> {
    let page = p.page("/orders/quickReturns")?;
    let data = {
        let doc = Html::parse_document(&page);
        let Some(form) = select(root(&doc), "form")
            .into_iter()
            .find(|f| attr(*f, "action").unwrap_or("").contains("quickReturns"))
        else {
            return fail("Quick Returns has no search form - layout changed?");
        };
        let mut data: Vec<(String, String)> = vec![];
        for i in select(form, "input") {
            let name = attr(i, "name").unwrap_or_default();
            if !name.is_empty() && attr(i, "type") == Some("hidden") {
                set(&mut data, name, attr(i, "value").unwrap_or_default().to_string());
            }
        }
        data
    };
    let mut data = data;
    for (k, v) in [
        ("data[Invoice][search_value]", awb),
        ("data[Invoice][is_manual]", "1"),
        ("data[Invoice][batch_process]", "0"),
        ("data[Invoice][batch_return_type]", "good"),
    ] {
        set(&mut data, k, v.to_string());
    }
    let (_, body) = p.post("/orders/quickReturns", data)?;
    Ok(ReturnForm::all_of(&body))
}

fn joined(set: &BTreeSet<String>, n: usize) -> String {
    cut(&set.iter().cloned().collect::<Vec<_>>().join(", "), n)
}

/// Accept one AWB's SKUs as Good (`wanted`: SKU in capitals -> qty).
///
/// Accepted means OMSGuru refused no form and, read back from the order page, an item's status moved to a received
/// one. An AWB can belong to several orders: all of them are read, and each one that moved gets the note. Already
/// accepted only when every item is fully received; an item only partly received is not accepted again on a guess
/// (Partly received in OMS). `dry_run`: nothing posted, not even a note ("Would accept").
pub fn accept(
    p: &dyn Portal,
    awb: &str,
    wanted: &[(String, i64)],
    note: &str,
    warehouses: &[(String, String)],
    dry_run: bool,
    erp_type: Option<&str>,
) -> Result<Outcome> {
    let mut res = Outcome {
        awb: awb.into(),
        outcome: "Failed".into(),
        skus: wanted.to_vec(),
        ..Outcome::default()
    };
    let ids = p.search(awb, "AWB")?;
    if ids.is_empty() {
        res.outcome = "Not found in OMS".into();
        return Ok(res);
    }
    res.order = ids[0].clone();
    let mut before: BTreeMap<String, (String, Vec<String>, String)> = BTreeMap::new();
    for i in &ids {
        if !before.contains_key(i) {
            before.insert(i.clone(), read_order(p, i)?);
        }
    }
    let (html, first, tracker) = &before[&ids[0]];
    res.return_awb = tracker.clone();
    details(&mut res, html);
    res.status = first.first().cloned().unwrap_or_default();
    let statuses: Vec<&String> = ids.iter().flat_map(|i| before[i].1.iter()).collect();
    if !statuses.is_empty() && statuses.iter().all(|s| RECEIVED.contains(&s.as_str())) {
        if !dry_run {
            let mut all = true;
            for i in &ids {
                all &= add_note(p, i, &before[i].0, note)?;
            }
            res.note = all;
        }
        res.outcome = "Already accepted".into();
        return Ok(res);
    }
    if !statuses.is_empty() && statuses.iter().all(|s| CANCELLED.contains(&s.as_str())) {
        res.outcome = "OMS shows cancelled".into();
        return Ok(res);
    }
    if statuses.iter().any(|s| PARTIAL.contains(&s.as_str())) {
        let part = partly_received(ids.iter().map(|i| before[i].0.as_str()))?;
        let mine = part.as_ref().is_some_and(|p| wanted.iter().any(|(s, _)| p.contains(s)));
        if part.is_none() || mine {
            res.outcome = "Partly received in OMS".into();
            res.detail = joined(
                &part.unwrap_or_else(|| BTreeSet::from(["item not read".to_string()])),
                80,
            );
            return Ok(res);
        }
    }
    let forms = open_form(p, awb)?;
    if forms.is_empty() {
        res.detail = "no return form".into();
        return Ok(res);
    }
    let (split, left, unknown) = split_on_forms(&forms, wanted);
    if !unknown.is_empty() {
        res.outcome = "SKU not on the form".into();
        res.detail = joined(&unknown, 80);
        return Ok(res);
    }
    if !left.is_empty() {
        res.outcome = "Qty above sent".into();
        res.detail = joined(&left.iter().map(|(s, _)| s.clone()).collect(), 80);
        return Ok(res);
    }
    let mut plan = vec![];
    for (fi, part) in split {
        match fill(&forms[fi], &part, warehouses, erp_type) {
            Ok(body) => plan.push((fi, body, part)),
            Err(why) => {
                res.detail = why;
                return Ok(res);
            }
        }
    }
    if dry_run {
        res.outcome = "Would accept".into();
        return Ok(res);
    }
    let (mut refused, mut went, mut stuck) = (vec![], BTreeSet::new(), BTreeSet::new());
    for (fi, body, part) in plan {
        let (status, text) = p.post(&forms[fi].action, body)?;
        let why = refusal(status, &text);
        let skus = part.into_iter().map(|(s, _)| s);
        if why.is_empty() {
            went.extend(skus);
        } else {
            refused.push(why);
            stuck.extend(skus);
        }
    }
    let mut after: BTreeMap<String, (String, Vec<String>, String)> = BTreeMap::new();
    for i in &ids {
        if !after.contains_key(i) {
            after.insert(i.clone(), read_order(p, i)?);
        }
    }
    let accepted = |s: &String| RECEIVED.contains(&s.as_str()) || PARTIAL.contains(&s.as_str());
    let mut moved: Vec<&String> = vec![];
    for i in &ids {
        if after[i].1 != before[i].1 && after[i].1.iter().any(accepted) && !moved.contains(&i) {
            moved.push(i);
        }
    }
    let shown = &after[moved.first().copied().unwrap_or(&ids[0])];
    res.status = shown.1.first().cloned().unwrap_or_default();
    if !shown.2.is_empty() {
        res.return_awb = shown.2.clone();
    }
    if !moved.is_empty() {
        let mut all = true;
        for i in &moved {
            all &= add_note(p, i, &after[*i].0, note)?;
        }
        res.note = all;
    }
    if !moved.is_empty() && refused.is_empty() {
        res.outcome = "Accepted".into();
        return Ok(res);
    }
    res.detail = if refused.is_empty() {
        format!("status after: {}", res.status)
    } else {
        refused.join("; ")
    };
    if !moved.is_empty() {
        res.done = went.difference(&stuck).cloned().collect();
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::*;

    /// Pages by path; POSTs recorded, each answered by the next answer queued for its path.
    struct Fake {
        hits: HashMap<String, Vec<String>>,
        pages: RefCell<HashMap<String, Vec<String>>>,
        answers: RefCell<HashMap<String, Vec<(u16, String)>>>,
        posts: RefCell<Vec<Post>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                hits: HashMap::new(),
                pages: RefCell::new(HashMap::new()),
                answers: RefCell::new(HashMap::new()),
                posts: RefCell::new(vec![]),
            }
        }
        fn page_seq(&self, path: &str, pages: &[&str]) {
            self.pages
                .borrow_mut()
                .insert(path.into(), pages.iter().map(|p| (*p).to_string()).collect());
        }
        fn answer(&self, path: &str, status: u16, body: &str) {
            self.answers
                .borrow_mut()
                .entry(path.into())
                .or_default()
                .push((status, body.into()));
        }
    }

    impl Portal for Fake {
        fn search(&self, term: &str, _kind: &str) -> Result<Vec<String>> {
            Ok(self.hits.get(term).cloned().unwrap_or_default())
        }
        fn page(&self, path: &str) -> Result<String> {
            let mut pages = self.pages.borrow_mut();
            let Some(seq) = pages.get_mut(path) else {
                return fail(format!("no page {path}"));
            };
            Ok(if seq.len() > 1 { seq.remove(0) } else { seq[0].clone() })
        }
        fn post(&self, path: &str, form: Vec<(String, String)>) -> Result<(u16, String)> {
            self.posts.borrow_mut().push((path.into(), form));
            let mut a = self.answers.borrow_mut();
            let q = a.get_mut(path).filter(|q| !q.is_empty());
            Ok(q.map_or((200, String::new()), |q| q.remove(0)))
        }
    }

    fn order_page(status: &str, tracker: &str) -> String {
        format!(
            r#"<html><head><meta name="csrf-token" content="tok1"></head><body><div id="tab-details"><dl>
            <dt>Order:</dt><dd> 112-ABC </dd><dt>Order Date</dt><dd>12 Dec 2026</dd>
            <dt>Channel</dt><dd>Bindal - Myntra PPMP</dd><dt>Return Tracking Id</dt><dd>{tracker}</dd></dl></div>
            <span class="label label-info status"> {status} </span></body></html>"#
        )
    }

    const QUICK: &str = r#"<form action="/orders/quickReturns" method="post"><input type="hidden" name="_method" value="POST">
        <input type="hidden" name="data[_Token][key]" value="k1"><input name="data[Invoice][search_value]"></form>"#;

    fn return_form(rows: &[(&str, Option<&str>)], with_type: bool) -> String {
        let mut inputs = String::new();
        for (n, (sku, max)) in rows.iter().enumerate() {
            inputs.push_str(&format!(
                r#"<input type="hidden" name="data[SkuQty][{n}][sku_code]" value=" {sku} ">
                <input type="number" name="data[SkuQty][{n}][good]" value="0" {}>
                <input type="number" name="data[SkuQty][{n}][bad]" value="0">"#,
                max.map(|m| format!(r#"max="{m}""#)).unwrap_or_default()
            ));
        }
        let kind = if with_type {
            r#"<select name="data[Invoice][confirm_return_type]"><option value="">-</option><option value="courier">Courier</option></select>"#
        } else {
            ""
        };
        format!(
            r#"<form id="ReturnForm1" action="/orders/acceptReturn/9"><input type="hidden" name="data[Invoice][id]" value="9">
            <input type="checkbox" name="data[x]" value="1"><select name="data[Invoice][reason]"><option value="r1" selected>R</option></select>
            {kind}<p>Dispatch Warehouse
              Warehouse 2</p>{inputs}<input type="submit" value="Accept"></form>"#
        )
    }

    fn warehouses() -> Vec<(String, String)> {
        vec![("11".into(), "Warehouse 1".into()), ("12".into(), "Warehouse 2".into())]
    }

    #[test]
    fn a_return_is_accepted_and_noted() {
        let mut f = Fake::new();
        f.hits.insert("AWB1".into(), vec!["9".into()]);
        f.page_seq(
            "/orders/view/9",
            &[
                &order_page("Delivered", ""),
                &order_page("Return Received", "RT77"),
                &(order_page("Return Received", "RT77") + "Return accepted in ERP 12-12-2026"),
            ],
        );
        f.page_seq("/orders/quickReturns", &[QUICK]);
        f.answer(
            "/orders/quickReturns",
            200,
            &return_form(&[("SKU-A", Some("2")), ("SKU-B", None)], true),
        );
        f.answer("/orders/acceptReturn/9", 200, r#"{"result":"Success"}"#);
        let wanted = vec![("SKU-A".to_string(), 2), ("SKU-B".to_string(), 1)];
        let res = accept(
            &f,
            "AWB1",
            &wanted,
            "Return accepted in ERP 12-12-2026",
            &warehouses(),
            false,
            Some("GRN Customer Return"),
        )
        .expect("accept");
        assert_eq!(res.outcome, "Accepted");
        assert!(res.note);
        assert_eq!(res.order_no, "112-ABC");
        assert_eq!(res.order_date, "12 Dec 2026");
        assert_eq!(res.channel, "Myntra PPMP");
        assert_eq!(res.status, "Return Received");
        assert_eq!(res.return_awb, "RT77");
        let posts = f.posts.borrow();
        assert_eq!(posts[0].0, "/orders/quickReturns");
        let search: HashMap<_, _> = posts[0].1.iter().cloned().collect();
        assert_eq!(search["data[Invoice][search_value]"], "AWB1");
        assert_eq!(search["data[_Token][key]"], "k1");
        assert_eq!(search["data[Invoice][batch_return_type]"], "good");
        let body: HashMap<_, _> = posts[1].1.iter().cloned().collect();
        assert_eq!(posts[1].0, "/orders/acceptReturn/9");
        assert_eq!(body["data[SkuQty][0][good]"], "2");
        assert_eq!(body["data[SkuQty][1][good]"], "1");
        assert_eq!(body["data[SkuQty][1][bad]"], "0");
        assert_eq!(body["data[Invoice][return_warehouse_id]"], "12");
        assert_eq!(body["data[Invoice][confirm_return_type]"], "customer");
        assert_eq!(body["data[Invoice][reason]"], "r1");
        assert!(!body.contains_key("data[x]"));
        assert_eq!(posts[2].0, "/orders/addInvoiceNote/9");
        let note: HashMap<_, _> = posts[2].1.iter().cloned().collect();
        assert_eq!(note["oms_token"], "tok1");
    }

    #[test]
    fn nothing_is_sent_when_the_form_does_not_fit() {
        let mut f = Fake::new();
        f.hits.insert("AWB2".into(), vec!["9".into()]);
        f.page_seq("/orders/view/9", &[&order_page("Delivered", "")]);
        f.page_seq("/orders/quickReturns", &[QUICK]);
        f.answer(
            "/orders/quickReturns",
            200,
            &return_form(&[("SKU-A", Some("1"))], false),
        );
        f.answer(
            "/orders/quickReturns",
            200,
            &return_form(&[("SKU-A", Some("1"))], false),
        );
        f.answer("/orders/quickReturns", 200, &return_form(&[("SKU-A", Some("1"))], true));
        let w = warehouses();
        let res = accept(&f, "AWB2", &[("SKU-A".into(), 2)], "n", &w, false, None).expect("accept");
        assert_eq!((res.outcome.as_str(), res.detail.as_str()), ("Qty above sent", "SKU-A"));
        let res = accept(&f, "AWB2", &[("SKU-Z".into(), 1)], "n", &w, false, None).expect("accept");
        assert_eq!(
            (res.outcome.as_str(), res.detail.as_str()),
            ("SKU not on the form", "SKU-Z")
        );
        let res = accept(&f, "AWB2", &[("SKU-A".into(), 1)], "n", &w, false, None).expect("accept");
        assert_eq!(
            (res.outcome.as_str(), res.detail.as_str()),
            ("Failed", "Return type needed")
        );
        // only the three Quick Returns searches went out
        assert!(f.posts.borrow().iter().all(|(p, _)| p == "/orders/quickReturns"));
    }

    #[test]
    fn received_cancelled_partly_and_missing() {
        let mut f = Fake::new();
        f.hits.insert("R".into(), vec!["1".into()]);
        f.hits.insert("C".into(), vec!["2".into()]);
        f.page_seq("/orders/view/1", &[&order_page("Return Received", "RT1")]);
        f.page_seq("/orders/view/2", &[&order_page("Cancelled", "")]);
        let w = warehouses();
        let res = accept(&f, "R", &[("A".into(), 1)], "note", &w, true, None).expect("accept");
        assert_eq!(res.outcome, "Already accepted");
        assert!(!res.note); // a test run writes no note
        let res = accept(&f, "C", &[("A".into(), 1)], "note", &w, false, None).expect("accept");
        assert_eq!(res.outcome, "OMS shows cancelled");
        let res = accept(&f, "X", &[("A".into(), 1)], "note", &w, false, None).expect("accept");
        assert_eq!(res.outcome, "Not found in OMS");
        assert!(f.posts.borrow().is_empty());
    }

    #[test]
    fn a_refused_form_and_the_split() {
        let one = return_form(&[("A", Some("1"))], false);
        let two = return_form(&[("A", Some("2")), ("B", Some("1"))], false);
        let forms = [ReturnForm::all_of(&one), ReturnForm::all_of(&two)].concat();
        let (plan, left, unknown) = split_on_forms(&forms, &[("A".into(), 3), ("B".into(), 1)]);
        assert_eq!(
            plan,
            vec![
                (0, vec![("A".to_string(), 1)]),
                (1, vec![("A".to_string(), 2), ("B".to_string(), 1)])
            ]
        );
        assert!(left.is_empty() && unknown.is_empty());
        assert_eq!(refusal(500, ""), "HTTP 500");
        assert_eq!(
            refusal(200, r#"{"result" : "Fail", "message":"Already done"}"#),
            "Already done"
        );
        assert_eq!(refusal(200, r#"{"result":"Fail"}"#), "OMSGuru answered Fail");
        assert_eq!(refusal(200, r#"{"result":"Success"}"#), "");
    }
}
