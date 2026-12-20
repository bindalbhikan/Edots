//! OMSGuru order list lines (Python `ultron/portals/omsguru_orders.py`): one row per sub-order line of the order
//! list pages with its order time, channel, order id, units, status, AWB, SKUs, value, SLA and pack time. The same
//! numbers as OMSGuru's order export; read from every warehouse, every channel.
//!
//! [`row`] and [`page`] read a saved page the way Python's `_row` / `_read_window` do (checked on the golden
//! `fixtures/golden/order_lines.json`); [`order_lines`] walks the days on a live [`Client`].

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use regex::Regex;
use scraper::{ElementRef, Html};

use super::client::{Client, OmsGuruError};
use super::html::{attr, children, root, select, select_one, text_of};
use super::{LIST_CAP, parse};

type Result<T> = std::result::Result<T, OmsGuruError>;

static ORDER_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Order Date\s+(\d{2}/\w{3}/\d{4} \d{2}:\d{2} [AP]M)").expect("order date"));
static SLA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([A-Z][a-z]+ \d{1,2}, \d{4} \d{1,2}:\d{2}:\d{2} [AP]M)").expect("sla"));
static BATCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Batch\s+\S+\s+(\d{4}-\d{2}-\d{2} \d{1,2}:\d{2}:\d{2} [AP]M)").expect("batch"));
static ORDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"OrderID\s+(\S+)").expect("order"));
static AWB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"AWB\s+(\S+)").expect("awb"));
static SKU_QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"SkuCode\s+(\S+).*?Qty\s+(\d+)").expect("sku qty"));
static QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Qty\s+(\d+)").expect("qty"));
static TOTAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Total\s+([\d,]+(?:\.\d+)?)").expect("total"));
static CHANNEL_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"edit/(\d+)").expect("channel id"));
static CHANNELS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""channel_company_id":\{"type":"preFilled".*?"dataOptions":(\{.*?\})"#).expect("channels")
});

/// One order list line.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub day: NaiveDate,
    pub ordered: NaiveDateTime,
    pub channel: String,
    pub order: String,
    pub qty: i64,
    pub status: String,
    pub awb: String,
    pub skus: Vec<(String, i64)>,
    pub value: f64,
    pub sla: Option<NaiveDateTime>,
    pub packed: Option<NaiveDateTime>,
}

/// What a table row is: not an order line (too few cells), a line with no order date (counted, not kept), a line.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Other,
    Undated,
    Line(Box<Line>),
}

fn layout(msg: String) -> OmsGuruError {
    OmsGuruError::Failed(msg)
}

fn time(text: &str, fmt: &str) -> Result<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, fmt)
        .map_err(|e| layout(format!("OMSGuru order list: {text:?} is no time ({e})")))
}

/// `channel_id`: the channel id of the line's channel link ("" with no link; a link without an id stops the read).
fn channel_id(link: Option<ElementRef<'_>>) -> Result<String> {
    let Some(a) = link else { return Ok(String::new()) };
    let href = attr(a, "href").unwrap_or("");
    match CHANNEL_ID.captures(href) {
        Some(m) => Ok(m[1].to_string()),
        None => Err(layout(format!(
            "OMSGuru order list: channel link {:?} has no channel id (page layout changed?)",
            href.chars().take(80).collect::<String>()
        ))),
    }
}

/// Python `_row`: one table row of the order list.
pub fn row(tr: ElementRef<'_>, sla_col: usize) -> Result<Row> {
    let tds = children(tr, &["td"]);
    if tds.len() <= sla_col.max(6) {
        return Ok(Row::Other);
    }
    let cell = |i: usize| text_of(Some(tds[i]));
    let dated = cell(2);
    let Some(m) = ORDER_DATE.captures(&dated) else {
        return Ok(Row::Undated);
    };
    let ordered = time(&m[1], "%d/%b/%Y %I:%M %p")?;
    let channel = channel_id(select_one(tr, r#"a[href*="channel_companies/edit/"]"#))?;
    let items = cell(3);
    let skus: Vec<(String, i64)> = SKU_QTY
        .captures_iter(&items)
        .map(|c| (c[1].to_uppercase(), c[2].parse().unwrap_or(0)))
        .collect();
    let units: i64 = QTY
        .captures_iter(&items)
        .map(|c| c[1].parse::<i64>().unwrap_or(0))
        .sum();
    let sla = match SLA.captures(&cell(sla_col)) {
        Some(c) => Some(time(&c[1], "%B %d, %Y %I:%M:%S %p")?),
        None => None,
    };
    let packed = match BATCH.captures(&items) {
        Some(c) => Some(time(&c[1], "%Y-%m-%d %I:%M:%S %p")?),
        None => None,
    };
    Ok(Row::Line(Box::new(Line {
        day: ordered.date(),
        ordered,
        channel,
        order: ORDER.captures(&cell(1)).map(|c| c[1].to_string()).unwrap_or_default(),
        qty: if units == 0 { 1 } else { units },
        status: cell(4),
        awb: AWB.captures(&cell(5)).map(|c| c[1].to_uppercase()).unwrap_or_default(),
        skus,
        value: TOTAL
            .captures(&dated)
            .and_then(|c| c[1].replace(',', "").parse().ok())
            .unwrap_or(0.0),
        sla,
        packed,
    })))
}

/// One list page: (the dated lines, the rows that are order lines, whether page `page + 1` is linked).
pub fn page(html: &str, page: u32) -> Result<(Vec<Line>, usize, bool)> {
    let d = Html::parse_document(html);
    let top = root(&d);
    let Some(table) = select_one(top, "#order-table") else {
        return Err(layout("Orders table not found on the order list page".into()));
    };
    let trs = select(table, "tbody > tr");
    let sla_col = if trs.is_empty() {
        0
    } else {
        let heads: Vec<String> = select(table, "thead th")
            .into_iter()
            .map(|th| text_of(Some(th)))
            .collect();
        heads
            .iter()
            .position(|h| h == "SLA Date")
            .ok_or_else(|| layout("No SLA Date column on the order list - layout changed?".into()))?
    };
    let (mut lines, mut added) = (Vec::new(), 0);
    for tr in trs {
        match row(tr, sla_col)? {
            Row::Other => {}
            Row::Undated => added += 1,
            Row::Line(l) => {
                added += 1;
                lines.push(*l);
            }
        }
    }
    let next = select_one(top, &format!(r#"a[href*="page:{}"]"#, page + 1)).is_some();
    Ok((lines, added, next))
}

/// `channel_names`: OMSGuru's {channel id: name} from the orders page's filter options.
pub fn channel_names_of(html: &str) -> Result<BTreeMap<String, String>> {
    let m = CHANNELS
        .captures(html)
        .ok_or_else(|| layout("OMSGuru channel list not found on the orders page".into()))?;
    let v: serde_json::Value =
        serde_json::from_str(&m[1]).map_err(|e| layout(format!("OMSGuru channel list unreadable: {e}")))?;
    Ok(v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()),
                    )
                })
                .collect()
        })
        .unwrap_or_default())
}

type Key = (String, NaiveDateTime, String, String, Vec<(String, i64)>);

fn key(l: &Line) -> Key {
    (
        l.order.clone(),
        l.ordered,
        l.status.clone(),
        l.awb.clone(),
        l.skus.clone(),
    )
}

impl Client {
    /// The channel names of the orders page.
    pub fn channel_names(&self) -> Result<BTreeMap<String, String>> {
        let html = self.get(&format!("{}/orders", self.base), &[], false)?.text();
        channel_names_of(&html)
    }

    /// `_read_window`: the dated lines of one order date window (every channel unless named) and the rows read.
    pub fn read_window(
        &self,
        start: NaiveDateTime,
        end: NaiveDateTime,
        max_pages: u32,
        channel_ids: &[String],
    ) -> Result<(Vec<Line>, usize)> {
        let flt = parse::order_filter(start, end, channel_ids);
        let (mut out, mut rows) = (Vec::new(), 0);
        for n in 1..=max_pages {
            let url = parse::list_page_url(&self.base, &flt, n);
            let html = self.get(&url, &[], false)?.text();
            let (lines, added, next) = page(&html, n).map_err(|e| match e {
                OmsGuruError::Failed(m) if m.starts_with("Orders table not found") => {
                    layout(format!("Orders table not found on {url}"))
                }
                other => other,
            })?;
            out.extend(lines);
            rows += added;
            if added == 0 || !next {
                break;
            }
            std::thread::sleep(self.delay);
        }
        Ok((out, rows))
    }

    /// `order_lines`: every order list line ordered on one of `days`, every warehouse, and {channel id: name}. Each
    /// day is its own window; a window near the list's limit is read again in two halves (a line read in an earlier
    /// window of the same warehouse is not counted twice; two equal lines inside one window are real).
    pub fn order_lines(&self, days: &[NaiveDate], max_pages: u32) -> Result<(Vec<Line>, BTreeMap<String, String>)> {
        let mut lines = Vec::new();
        let mut names = BTreeMap::new();
        let wanted: std::collections::BTreeSet<NaiveDate> = days.iter().copied().collect();
        let warehouses: Vec<Option<String>> = {
            let w: Vec<Option<String>> = self.warehouse_ids()?.into_iter().map(Some).collect();
            if w.is_empty() { vec![None] } else { w }
        };
        for wh in warehouses {
            if let Some(id) = &wh {
                self.set_warehouse(id)?;
            }
            if names.is_empty() {
                names = self.channel_names()?;
            }
            let mut todo: std::collections::VecDeque<(NaiveDateTime, NaiveDateTime)> = wanted
                .iter()
                .map(|d| {
                    let a = d.and_hms_opt(0, 0, 0).expect("midnight");
                    (a, a + TimeDelta::days(1))
                })
                .collect();
            let (mut rows, mut seen) = (0usize, HashSet::<Key>::new());
            while let Some((a, b)) = todo.pop_front() {
                let (got, n) = self.read_window(a, b, max_pages, &[])?;
                if n >= LIST_CAP && b - a > TimeDelta::hours(1) {
                    let mid = a + (b - a) / 2;
                    eprintln!("INFO {n} lines {a}..{b}, near the list limit: read in two halves");
                    todo.push_front((mid, b));
                    todo.push_front((a, mid));
                    continue;
                }
                let mine: Vec<(Line, Key)> = got
                    .into_iter()
                    .filter(|l| wanted.contains(&l.day))
                    .map(|l| {
                        let k = key(&l);
                        (l, k)
                    })
                    .collect();
                let new_keys: Vec<Key> = mine.iter().map(|(_, k)| k.clone()).collect();
                lines.extend(mine.into_iter().filter(|(_, k)| !seen.contains(k)).map(|(l, _)| l));
                seen.extend(new_keys);
                rows += n;
            }
            eprintln!(
                "INFO OMSGuru warehouse {}: {rows} order lines read",
                wh.as_deref().unwrap_or("current")
            );
        }
        Ok((lines, names))
    }

    /// `order_lines_range`: the order lines of some channels (every channel when none is named) ordered
    /// `first..=last`, every warehouse, in one window: far fewer requests than a day at a time. A window near the
    /// list's limit is read again in two halves (the halves share the minute they meet at: a line read in an earlier
    /// window of the same warehouse is not counted twice).
    pub fn order_lines_range(
        &self,
        first: NaiveDate,
        last: NaiveDate,
        channel_ids: &[String],
        max_pages: u32,
    ) -> Result<Vec<Line>> {
        let mut lines = Vec::new();
        let warehouses: Vec<Option<String>> = {
            let w: Vec<Option<String>> = self.warehouse_ids()?.into_iter().map(Some).collect();
            if w.is_empty() { vec![None] } else { w }
        };
        for wh in warehouses {
            if let Some(id) = &wh {
                self.set_warehouse(id)?;
            }
            let start = first.and_hms_opt(0, 0, 0).expect("midnight");
            let end = (last + TimeDelta::days(1)).and_hms_opt(0, 0, 0).expect("midnight");
            let mut todo = std::collections::VecDeque::from([(start, end)]);
            let mut seen = HashSet::<Key>::new();
            while let Some((a, b)) = todo.pop_front() {
                let (got, n) = self.read_window(a, b, max_pages, channel_ids)?;
                if n >= LIST_CAP && b - a > TimeDelta::hours(1) {
                    let mid = a + (b - a) / 2;
                    todo.push_front((mid, b));
                    todo.push_front((a, mid));
                    continue;
                }
                let mine: Vec<(Line, Key)> = got
                    .into_iter()
                    .filter(|l| first <= l.day && l.day <= last)
                    .map(|l| {
                        let k = key(&l);
                        (l, k)
                    })
                    .collect();
                let new_keys: Vec<Key> = mine.iter().map(|(_, k)| k.clone()).collect();
                lines.extend(mine.into_iter().filter(|(_, k)| !seen.contains(k)).map(|(l, _)| l));
                seen.extend(new_keys);
            }
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_names_from_the_filter_options() {
        let html = r#"x "channel_company_id":{"type":"preFilled","dataOptions":{"12":"Myntra MAIN","7":"AJIO"}} y"#;
        let names = channel_names_of(html).expect("names");
        assert_eq!(names["12"], "Myntra MAIN");
        assert_eq!(names["7"], "AJIO");
        assert!(channel_names_of("nothing").is_err());
    }
}
