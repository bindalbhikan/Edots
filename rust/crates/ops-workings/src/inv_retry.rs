//! OMSGuru failed listing retry (workings/inv_push/failed.py, `run.py inv-push --retry-failed`, bot `inv-retry`) as a
//! shadow: the walk over each warehouse's Failed tab, page by page. Which page is read next (a page read again after a
//! retry, the next page, a 404 when the pager outlives the queue: the queue done, new failures on page 1, one page
//! left, the pages walked again, or lost), which listings each retry posts with which form, whether OMSGuru confirmed
//! it, every stop and the count. Reading a page's HTML stays Python's: the run records what the walk reads on each
//! page (the "showing N records" phrases, the retry form, the listing checkboxes, the pager links) and each retry's
//! answer, in order, and the walk here asks that record for each page in turn. It never posts a retry.

use std::collections::HashSet;

use anyhow::{Context, Result};
use regex::Regex;
use serde_json::{Value, json};

use crate::shadow_kit::{Bundle, Report, as_text};

pub const BASE_URL: &str = "https://client.omsguru.com";
pub const FIELD: &str = "data[ChannelCompanySkusWarehouse][][id]";
pub const COMMAND: &str = "Retry Push Inventory for Selected Listings";
const CONFIRMED: &str = "marked to retry inventory push successfully";

fn page_url() -> String {
    format!("{BASE_URL}/channel_listings/failed")
}

fn action_url() -> String {
    format!("{BASE_URL}/channel_listings/process_failed_listings/1")
}

/// What the walk reads on one Failed tab page.
#[derive(Debug, Clone, Default)]
pub struct PageView {
    /// Every "showing N records out of M total" in the page's text, in order.
    pub showing: Vec<String>,
    /// The retry form: its method and its named inputs (name, value or "").
    pub form: Option<(String, Vec<(String, String)>)>,
    /// Every `input.channel_listings_cb_select`: its name and value (None when the attribute is missing).
    pub boxes: Vec<(Option<String>, Option<String>)>,
    /// The hrefs with "/failed/page:" in them.
    pub links: Vec<String>,
}

fn opt_text(v: &Value) -> Option<String> {
    if v.is_null() { None } else { Some(as_text(v)) }
}

impl PageView {
    pub fn from_json(v: &Value) -> Self {
        let list = |key: &str| v[key].as_array().cloned().unwrap_or_default();
        Self {
            showing: list("showing").iter().map(as_text).collect(),
            form: v["form"].as_object().map(|f| {
                let inputs = f
                    .get("inputs")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(|p| (as_text(&p[0]), as_text(&p[1]))).collect())
                    .unwrap_or_default();
                (f.get("method").map(as_text).unwrap_or_default(), inputs)
            }),
            boxes: list("boxes")
                .iter()
                .map(|b| (opt_text(&b[0]), opt_text(&b[1])))
                .collect(),
            links: list("links").iter().map(as_text).collect(),
        }
    }

    fn has_link_to(&self, page: usize) -> bool {
        let tail = format!("/failed/page:{page}");
        self.links.iter().any(|h| h.ends_with(&tail))
    }
}

/// The recorded answers, asked in the order the walk needs them.
struct Replay<'a> {
    steps: &'a [Value],
    at: usize,
    asked: Vec<Value>,
}

impl<'a> Replay<'a> {
    /// The next step if it is the one the walk asks for (kind and url); None stops the walk. Past the last step
    /// nothing is listed as asked: the Python run stopped there (its error says why; the outcome compares).
    fn ask(&mut self, kind: &str, url: &str) -> Option<&'a Value> {
        let step = self.steps.get(self.at)?;
        self.asked.push(json!([kind, url]));
        if as_text(&step["kind"]) != kind || step_url(step) != url {
            return None;
        }
        self.at += 1;
        Some(step)
    }
}

fn step_url(step: &Value) -> String {
    match as_text(&step["kind"]).as_str() {
        "warehouses" => String::new(),
        "warehouse" => as_text(&step["id"]),
        _ => as_text(&step["url"]),
    }
}

/// How the walk ended.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Every warehouse walked: listings retried (or counted on a dry run).
    Done(usize),
    /// Stopped by the walk's own rule: the error as Python names it ("OmsGuruError: ...").
    Stop(String),
    /// Stopped outside the rules (a page or retry that did not answer, an HTTP error): no recorded answer to go on.
    Outside(String),
}

/// One retry the walk posts: the page it came from and the form data.
type Post = (String, Vec<(String, Value)>);

/// Python's `str.isdigit` for the ids OMSGuru gives: "" is not; ASCII digits are, and so are other scripts' digits
/// (Rust's `is_numeric` also takes fractions such as ½, which Python's does not: no listing id holds one).
fn is_digits(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric()))
}

/// The form's data as `{i["name"]: i.attr("value", "")}`: a repeated name keeps its first place and its last value.
fn form_data(inputs: &[(String, String)]) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = Vec::new();
    for (k, v) in inputs {
        match out.iter_mut().find(|(n, _)| n == k) {
            Some(slot) => slot.1 = json!(v),
            None => out.push((k.clone(), json!(v))),
        }
    }
    out
}

struct Walk<'a> {
    replay: Replay<'a>,
    dry: bool,
    posts: Vec<Post>,
    count_re: Regex,
    zero_re: Regex,
}

impl<'a> Walk<'a> {
    fn page_view(step: &Value) -> PageView {
        PageView::from_json(&step["page"])
    }

    /// One warehouse's walk; Ok(()) when it is done, Err with the outcome when the run stops.
    fn warehouse(&mut self, processed: &mut usize) -> Result<(), Outcome> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut walked_at: i64 = -1;
        let mut page: usize = 1;
        loop {
            let url = if page == 1 {
                page_url()
            } else {
                format!("{}/page:{page}", page_url())
            };
            let Some(step) = self.replay.ask("page", &url) else {
                return Err(Outcome::Outside(format!("no answer for {url}")));
            };
            let status = step["status"].as_i64().unwrap_or(200);
            if page > 1 && status == 404 {
                let Some(fresh) = self.replay.ask("fresh", &page_url()) else {
                    return Err(Outcome::Outside("no answer for page 1 after a 404".into()));
                };
                let fresh = Self::page_view(fresh);
                if fresh.showing.iter().any(|s| self.zero_re.is_match(s)) {
                    break;
                }
                let mut unseen = false;
                for (_, value) in &fresh.boxes {
                    match value {
                        None => return Err(Outcome::Stop("KeyError: 'value'".into())),
                        Some(v) if !seen.contains(v) => {
                            unseen = true;
                            break;
                        }
                        Some(_) => {}
                    }
                }
                if unseen {
                    page = 1;
                    continue;
                }
                if !fresh.has_link_to(2) {
                    break;
                }
                if *processed as i64 > walked_at {
                    walked_at = *processed as i64;
                    page = 1;
                    continue;
                }
                return Err(Outcome::Stop(
                    "OmsGuruError: Failed queue pagination unavailable before completion".into(),
                ));
            }
            if !(200..300).contains(&status) {
                return Err(Outcome::Outside(format!("HTTP {status} on {url}")));
            }
            let view = Self::page_view(step);
            let count = view
                .showing
                .first()
                .and_then(|s| self.count_re.captures(s))
                .map(|c| c[1].to_string());
            let form = view.form.as_ref().filter(|(method, _)| method.to_lowercase() == "post");
            let (Some(count), Some((_, inputs))) = (count, form) else {
                return Err(Outcome::Stop(
                    "OmsGuruError: Failed listing count or retry form unavailable".into(),
                ));
            };
            let mut rows = Vec::new();
            for (name, value) in &view.boxes {
                if name.as_deref() == Some(FIELD) {
                    match value {
                        Some(v) => rows.push(v.clone()),
                        None => return Err(Outcome::Stop("KeyError: 'value'".into())),
                    }
                }
            }
            if rows.is_empty() {
                let digits = count.replace(',', "");
                if digits.is_empty() {
                    return Err(Outcome::Stop(
                        "ValueError: invalid literal for int() with base 10: ''".into(),
                    ));
                }
                if digits.chars().any(|c| c != '0') {
                    return Err(Outcome::Stop("OmsGuruError: Failed listings could not be read".into()));
                }
            }
            let ids: Vec<String> = rows.into_iter().filter(|v| !seen.contains(v)).collect();
            if !ids.is_empty() && !self.dry {
                let mut data = form_data(inputs);
                let command = data
                    .iter()
                    .find(|(k, _)| k == "data[Click][command]")
                    .map(|(_, v)| as_text(v));
                if command.as_deref() != Some(COMMAND) || !ids.iter().all(|x| is_digits(x)) {
                    return Err(Outcome::Stop("OmsGuruError: Failed listing retry form changed".into()));
                }
                match data.iter_mut().find(|(k, _)| k == FIELD) {
                    Some(slot) => slot.1 = json!(ids),
                    None => data.push((FIELD.into(), json!(ids))),
                }
                self.posts.push((url.clone(), data));
                let Some(answer) = self.replay.ask("post", &action_url()) else {
                    return Err(Outcome::Outside("no answer to a retry".into()));
                };
                let ok = answer["status"].as_i64() == Some(200)
                    && answer["notices"]
                        .as_array()
                        .is_some_and(|n| n.iter().any(|t| as_text(t).contains(CONFIRMED)));
                if !ok {
                    return Err(Outcome::Stop(format!(
                        "OmsGuruError: Retry unconfirmed after {processed} accepted listings"
                    )));
                }
            }
            *processed += ids.len();
            let posted = !ids.is_empty() && !self.dry;
            seen.extend(ids);
            if posted {
                continue;
            }
            if !view.has_link_to(page + 1) {
                break;
            }
            page += 1;
        }
        Ok(())
    }
}

/// The whole walk on the recorded steps: how it ended, the steps it asked for and the retries it posted.
pub fn walk(steps: &[Value], dry: bool) -> Result<(Outcome, Vec<Value>, Vec<Post>)> {
    let mut w = Walk {
        replay: Replay {
            steps,
            at: 0,
            asked: Vec::new(),
        },
        dry,
        posts: Vec::new(),
        count_re: Regex::new(r"(?i)showing [0-9,]+ records out of ([0-9,]+) total")?,
        zero_re: Regex::new(r"(?i)showing 0 records out of 0 total")?,
    };
    let outcome = (|| {
        let Some(list) = w.replay.ask("warehouses", "") else {
            return Outcome::Outside("no warehouse list".into());
        };
        let ids: Vec<String> = list["ids"]
            .as_array()
            .map(|a| a.iter().map(as_text).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return Outcome::Stop("OmsGuruError: Cannot identify warehouses for the Failed tab".into());
        }
        let mut processed = 0;
        for id in &ids {
            if w.replay.ask("warehouse", id).is_none() {
                return Outcome::Outside(format!("warehouse {id} not opened"));
            }
            if let Err(stop) = w.warehouse(&mut processed) {
                return stop;
            }
        }
        Outcome::Done(processed)
    })();
    Ok((outcome, w.replay.asked, w.posts))
}

fn posts_json(posts: &[Post]) -> Value {
    json!(
        posts
            .iter()
            .map(|(referer, data)| json!({
                "referer": referer,
                "data": data.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>()
    )
}

pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("inv-retry");
    if !b.has("dry") {
        r.add(
            "run",
            true,
            "stopped before the Failed tab (nothing recorded to walk)".into(),
            Value::Null,
        );
        return Ok(r);
    }
    let dry = b.get("dry")?.as_bool().context("dry")?;
    let empty = Vec::new();
    let steps = b.value("steps").as_array().unwrap_or(&empty);
    let (outcome, asked, posts) = walk(steps, dry)?;
    let recorded: Vec<Value> = steps
        .iter()
        .map(|s| json!([as_text(&s["kind"]), step_url(s)]))
        .collect();
    r.same_value("pages read and retries", &json!(recorded), &json!(asked));
    let py_posts: Vec<Value> = steps
        .iter()
        .filter(|s| s["kind"] == "post")
        .map(|s| json!({"referer": s["referer"], "data": s["data"]}))
        .collect();
    r.same_value("retries posted", &json!(py_posts), &posts_json(&posts));
    let python = json!({
        "processed": b.value("processed"),
        "error": b.value("error"),
    });
    let error = b.value("error").as_str().map(str::to_string);
    let rust = match &outcome {
        Outcome::Done(n) => json!({"processed": n, "error": null}),
        Outcome::Stop(e) => json!({"processed": null, "error": e}),
        // the error itself came from outside the rules: Python's text stands, as long as Python stopped too
        Outcome::Outside(what) => json!({
            "processed": null,
            "error": error.clone().unwrap_or_else(|| format!("(stopped: {what})")),
        }),
    };
    r.same_value("outcome", &python, &rust);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(rows: &[&str], total: usize, links: &[usize]) -> Value {
        json!({
            "showing": [format!("Showing {} records out of {total} total", rows.len())],
            "form": {"method": "post", "inputs": [["data[Click][command]", COMMAND], ["_method", "POST"]]},
            "boxes": rows.iter().map(|v| json!([FIELD, v])).collect::<Vec<_>>(),
            "links": links.iter().map(|p| format!("/channel_listings/failed/page:{p}")).collect::<Vec<_>>(),
        })
    }

    fn get(url: &str, view: Value) -> Value {
        json!({"kind": "page", "url": url, "status": 200, "page": view})
    }

    fn ok_post() -> Value {
        json!({"kind": "post", "url": action_url(), "status": 200,
               "notices": ["selected listings marked to retry inventory push successfully."]})
    }

    #[test]
    fn retries_then_reads_the_page_again() {
        let p1 = page_url();
        let steps = vec![
            json!({"kind": "warehouses", "ids": ["1"]}),
            json!({"kind": "warehouse", "id": "1"}),
            get(&p1, page(&["11", "12"], 2, &[])),
            ok_post(),
            get(&p1, page(&[], 0, &[])),
        ];
        let (outcome, asked, posts) = walk(&steps, false).unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(outcome, Outcome::Done(2));
        assert_eq!(asked.len(), 5);
        assert_eq!(posts[0].1[0], ("data[Click][command]".to_string(), json!(COMMAND)));
        assert_eq!(posts[0].1[2], (FIELD.to_string(), json!(["11", "12"])));
    }

    #[test]
    fn a_dry_run_only_counts_and_an_unconfirmed_retry_stops() {
        let p1 = page_url();
        let steps = vec![
            json!({"kind": "warehouses", "ids": ["1"]}),
            json!({"kind": "warehouse", "id": "1"}),
            get(&p1, page(&["11", "12"], 3, &[2])),
            get(&format!("{p1}/page:2"), page(&["13"], 3, &[1])),
        ];
        assert_eq!(walk(&steps, true).map(|w| w.0).ok(), Some(Outcome::Done(3)));
        let mut refused = steps[..3].to_vec();
        refused.push(json!({"kind": "post", "url": action_url(), "status": 200, "notices": []}));
        let stop = walk(&refused, false).map(|w| w.0).ok();
        assert_eq!(
            stop,
            Some(Outcome::Stop(
                "OmsGuruError: Retry unconfirmed after 0 accepted listings".into()
            ))
        );
    }

    #[test]
    fn digits_like_python() {
        assert!(is_digits("9100"));
        assert!(!is_digits("91O1"));
        assert!(!is_digits(""));
        assert!(is_digits("١٢"));
    }
}
