//! Myntra colour grouping (Python `src/ultron/workings/myntra_grouping/engine.py`): each group of the GROUPING
//! SHEET split per brand and article type, every listed style's remark (DONE, NOT DONE, NOT LIVE, ONLY 1 LISTED,
//! DUPLICATE, EXTRA IN PORTAL ...) from the portal's colour groups, and the styles each pending group would upload.
//! Reading the sheets and reports, asking myntra.com, the upload jobs and their record stay in Python.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::Result;
use serde_json::{Value, json};

use crate::bundle::{self, Bundle, Table};
use crate::compare::Report;

const GROUP_TYPE: &str = "Color";
const HIGH_SALES_MIN: i64 = 20;
const DONE: &str = "DONE";
const NOT_DONE: &str = "NOT DONE";
const EXTRA: &str = "DONE - EXTRA IN PORTAL";
const NOT_LIVE: &str = "NOT LIVE ON PORTAL";
const NO_ANSWER: &str = "NO ANSWER FROM MYNTRA";
const NOT_LISTED: &str = "NOT LISTED";
const DUPLICATE: &str = "DUPLICATE - NOT IN GROUP";
const SINGLE: &str = "ONLY 1 LISTED";
const TEMPLATE_SKIP: [&str; 4] = [NOT_LISTED, EXTRA, NOT_LIVE, NO_ANSWER];

pub const COLUMNS: [&str; 18] = [
    "Unique ID",
    "Group Type",
    "Category",
    "Article Type",
    "Style ID",
    "SKU",
    "FINAL SKU",
    "Brand",
    "GROUPING REMARK",
    "STATUS",
    "REMARK",
    "INV",
    "SALE",
    "REMARK2",
    "ACTION",
    "PORTAL COLOR",
    "MISSING IN PORTAL",
    "PORTAL GROUP",
];

/// One listed style of an account.
#[derive(Debug, Clone)]
pub struct Style {
    pub account: String,
    pub style_id: String,
    pub brand: String,
    pub article: String,
    pub my_sku: String,
    pub status: String,
}

/// A style's portal answer.
#[derive(Debug, Clone, Default)]
pub struct Portal {
    pub live: bool,
    pub color: Value,
    pub colours: Vec<String>,
}

/// The inputs of build_account_rows.
pub struct Inputs {
    pub groups: Vec<(String, Vec<String>)>,
    pub styles: Vec<Style>,
    pub final_sku: HashMap<String, Value>,
    pub style_sku: HashMap<String, Value>,
    pub sales: HashMap<(String, String), Value>,
    pub inventory: Option<HashMap<String, Value>>,
    pub cache: HashMap<String, Portal>,
}

/// One report row: its cells (COLUMNS) and the style's portal component.
#[derive(Debug, Clone)]
pub struct Row {
    pub cells: Vec<Value>,
    pub group: BTreeSet<String>,
}

impl Row {
    fn get(&self, c: &str) -> &Value {
        &self.cells[COLUMNS.iter().position(|x| *x == c).unwrap_or(0)]
    }

    fn set(&mut self, c: &str, v: Value) {
        let i = COLUMNS.iter().position(|x| *x == c).unwrap_or(0);
        self.cells[i] = v;
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Python `portal_components`: the colour groups joined by any product link.
pub fn portal_components(cache: &HashMap<String, Portal>) -> HashMap<String, BTreeSet<String>> {
    let mut parent: HashMap<String, String> = HashMap::new();
    fn root(parent: &mut HashMap<String, String>, sid: &str) -> String {
        parent.entry(sid.to_string()).or_insert_with(|| sid.to_string());
        let mut s = sid.to_string();
        while parent[&s] != s {
            let up = parent[&parent[&s]].clone();
            parent.insert(s.clone(), up.clone());
            s = up;
        }
        s
    }
    let mut ids: Vec<&String> = cache.keys().collect();
    ids.sort();
    for sid in ids {
        let rec = &cache[sid];
        if !rec.live {
            continue;
        }
        root(&mut parent, sid);
        for other in rec.colours.iter().filter(|o| digits(o)) {
            let a = root(&mut parent, other);
            let b = root(&mut parent, sid);
            parent.insert(a, b);
        }
    }
    let keys: Vec<String> = parent.keys().cloned().collect();
    let mut members: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut root_of: HashMap<String, String> = HashMap::new();
    for k in keys {
        let r = root(&mut parent, &k);
        members.entry(r.clone()).or_default().insert(k.clone());
        root_of.insert(k, r);
    }
    root_of.into_iter().map(|(k, r)| (k, members[&r].clone())).collect()
}

type Part<'a> = (String, Vec<(String, Vec<&'a Style>)>);

fn push<'a>(parts: &mut Vec<Part<'a>>, article: String, item: (String, Vec<&'a Style>)) {
    match parts.iter_mut().find(|p| p.0 == article) {
        Some(p) => p.1.push(item),
        None => parts.push((article, vec![item])),
    }
}

/// Python `build_account_rows`.
pub fn build_account_rows(account: &str, inp: &Inputs, connected: &HashMap<String, BTreeSet<String>>) -> Vec<Row> {
    let acc: Vec<&Style> = inp.styles.iter().filter(|s| s.account == account).collect();
    let mut by_brand_sku: HashMap<(&str, &str), Vec<&Style>> = HashMap::new();
    for r in &acc {
        by_brand_sku
            .entry((r.brand.as_str(), r.my_sku.as_str()))
            .or_default()
            .push(r);
    }
    let style_info: HashMap<&str, &Style> = acc.iter().map(|r| (r.style_id.as_str(), *r)).collect();
    let mut brands: Vec<&str> = acc
        .iter()
        .map(|r| r.brand.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    brands.sort_by_key(|b| b.to_lowercase());
    // the most common article type of each SKU over all accounts (equal counts: the first seen)
    let mut counts: Vec<((&str, &str), usize, usize)> = vec![];
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, s) in inp.styles.iter().enumerate().filter(|(_, s)| !s.article.is_empty()) {
        let k = (s.my_sku.as_str(), s.article.as_str());
        match at.get(&k) {
            Some(j) => counts[*j].1 += 1,
            None => {
                at.insert(k, counts.len());
                counts.push((k, 1, i));
            }
        }
    }
    let mut any_article: HashMap<&str, (usize, usize, &str)> = HashMap::new();
    for ((sku, article), n, i) in &counts {
        let better = any_article
            .get(sku)
            .is_none_or(|(bn, bi, _)| (*n, std::cmp::Reverse(*i)) > (*bn, std::cmp::Reverse(*bi)));
        if better {
            any_article.insert(sku, (*n, *i, article));
        }
    }
    let split = |skus: &[String], brand: &str| -> Vec<Part<'_>> {
        let mut parts: Vec<Part<'_>> = vec![];
        for sku in skus {
            let listed = by_brand_sku.get(&(brand, sku.as_str())).cloned().unwrap_or_default();
            if listed.is_empty() {
                let a = any_article.get(sku.as_str()).map_or("", |x| x.2).to_string();
                push(&mut parts, a, (sku.clone(), vec![]));
                continue;
            }
            let mut by_article: Vec<(String, Vec<&Style>)> = vec![];
            for r in listed {
                match by_article.iter_mut().find(|b| b.0 == r.article) {
                    Some(b) => b.1.push(r),
                    None => by_article.push((r.article.clone(), vec![r])),
                }
            }
            for (article, rs) in by_article {
                push(&mut parts, article, (sku.clone(), rs));
            }
        }
        if parts.len() > 1
            && let Some(i) = parts.iter().position(|p| p.0.is_empty())
        {
            let unknown = parts.remove(i).1;
            let most = parts.iter().map(|p| p.1.len()).max().unwrap_or(0);
            if let Some(p) = parts.iter_mut().find(|p| p.1.len() == most) {
                p.1.extend(unknown);
            }
        }
        parts
    };
    let portal = |sid: &str| inp.cache.get(sid);
    let live = |sid: &str| portal(sid).is_some_and(|p| p.live);
    let empty: BTreeSet<String> = BTreeSet::new();
    let comp = |sid: &str| connected.get(sid).unwrap_or(&empty);

    let mut rows: Vec<Row> = vec![];
    let mut uid = 0;
    for (category, group_skus) in &inp.groups {
        for brand in &brands {
            for (article, members) in split(group_skus, brand) {
                if !members.iter().any(|(_, l)| !l.is_empty()) {
                    continue;
                }
                uid += 1;
                let skus: Vec<&String> = members.iter().map(|(s, _)| s).collect();
                let expected: BTreeSet<&str> = members
                    .iter()
                    .flat_map(|(_, l)| l.iter().map(|r| r.style_id.as_str()))
                    .collect();
                let live_expected: BTreeSet<&str> = expected.iter().copied().filter(|s| live(s)).collect();
                let mut portal_union: BTreeSet<String> = BTreeSet::new();
                for sid in &live_expected {
                    portal_union.insert(sid.to_string());
                    portal_union.extend(portal(sid).map(|p| p.colours.clone()).unwrap_or_default());
                }
                let make_row =
                    |sid: &str, sku: &str, remark: &str, action: &str, missing: String, status: Option<&str>| {
                        let fin = if sku.is_empty() {
                            json!("")
                        } else {
                            inp.final_sku.get(sku).cloned().unwrap_or_else(|| json!(sku))
                        };
                        let sale = if sid.is_empty() {
                            json!("")
                        } else {
                            inp.sales
                                .get(&(account.to_string(), sid.to_string()))
                                .cloned()
                                .unwrap_or(json!(0))
                        };
                        let p = if sid.is_empty() { None } else { portal(sid) };
                        let group_ids: Vec<String> = match p {
                            Some(p) if p.live => {
                                let mut g: BTreeSet<String> = p.colours.iter().cloned().collect();
                                g.insert(sid.to_string());
                                g.into_iter().collect()
                            }
                            _ => vec![],
                        };
                        let info = style_info.get(sid);
                        let inv = match &inp.inventory {
                            Some(inv) if truthy(&fin) => inv
                                .get(&bundle::text(&fin).unwrap_or_default())
                                .cloned()
                                .unwrap_or(json!(0)),
                            _ => json!(""),
                        };
                        let high = sale.is_i64() && sale.as_i64().is_some_and(|n| n >= HIGH_SALES_MIN);
                        Row {
                            cells: vec![
                                json!(format!("{uid:03}")),
                                json!(GROUP_TYPE),
                                json!(category),
                                json!(info.map_or(article.as_str(), |i| i.article.as_str())),
                                if digits(sid) {
                                    sid.parse::<i64>().map_or(json!(sid), |n| json!(n))
                                } else {
                                    json!(sid)
                                },
                                json!(sku),
                                fin,
                                json!(brand),
                                json!(remark),
                                json!(status.map_or_else(|| info.map_or("", |i| i.status.as_str()), |s| s)),
                                json!(""),
                                inv,
                                sale,
                                json!(if high { "HIGH SALES" } else { "" }),
                                json!(action),
                                p.map_or(json!(""), |p| p.color.clone()),
                                json!(missing),
                                json!(group_ids.join(", ")),
                            ],
                            group: comp(sid).clone(),
                        }
                    };
                let mut live_by_sku: HashMap<&str, Vec<&str>> = HashMap::new();
                for (sku, listed) in &members {
                    live_by_sku.insert(
                        sku.as_str(),
                        listed
                            .iter()
                            .map(|r| r.style_id.as_str())
                            .filter(|s| live_expected.contains(s))
                            .collect(),
                    );
                }
                let live_skus: Vec<&str> = skus
                    .iter()
                    .map(|s| s.as_str())
                    .filter(|s| live_by_sku.get(s).is_some_and(|v| !v.is_empty()))
                    .collect();
                let grouped: HashSet<&str> = live_expected.iter().copied().filter(|s| comp(s).len() > 1).collect();
                let covered = |sid: &str| -> BTreeSet<&str> {
                    let own: BTreeSet<String>;
                    let group = match connected.get(sid) {
                        Some(g) => g,
                        None => {
                            own = BTreeSet::from([sid.to_string()]);
                            &own
                        }
                    };
                    live_skus
                        .iter()
                        .copied()
                        .filter(|s| live_by_sku[s].iter().any(|x| group.contains(*x)))
                        .collect()
                };
                let mut main_sid: Option<&str> = None;
                let mut best = 0;
                for sid in live_expected.iter().copied().filter(|s| comp(s).len() > 1) {
                    let n = covered(sid).len();
                    if main_sid.is_none() || n > best {
                        main_sid = Some(sid);
                        best = n;
                    }
                }
                let main_cover = main_sid.map(&covered).unwrap_or_default();
                let main_group = main_sid.map_or(&empty, comp);
                for (sku, listed) in &members {
                    if listed.is_empty() {
                        rows.push(make_row("", sku, NOT_LISTED, "", String::new(), Some("")));
                        continue;
                    }
                    for r in listed {
                        let sid = r.style_id.as_str();
                        let p = portal(sid);
                        if !p.is_some_and(|p| p.live) {
                            let (remark, action) = if portal_union.contains(sid) {
                                (DONE, "ADD")
                            } else if inp.cache.contains_key(sid) {
                                (NOT_LIVE, "ADD")
                            } else {
                                (NO_ANSWER, "CHECK")
                            };
                            rows.push(make_row(sid, sku, remark, action, String::new(), None));
                            continue;
                        }
                        if live_skus.len() < 2 {
                            rows.push(make_row(sid, sku, SINGLE, "", String::new(), None));
                            continue;
                        }
                        let siblings: Vec<&str> = live_by_sku[sku.as_str()]
                            .iter()
                            .copied()
                            .filter(|s| *s != sid)
                            .collect();
                        if !grouped.contains(sid) && siblings.iter().any(|s| grouped.contains(s)) {
                            rows.push(make_row(sid, sku, DUPLICATE, "CHECK", String::new(), None));
                            continue;
                        }
                        let colours = p.map(|p| p.colours.clone()).unwrap_or_default();
                        let mut own: HashSet<&str> = colours.iter().map(String::as_str).collect();
                        own.insert(sid);
                        let missing: Vec<&str> = live_skus
                            .iter()
                            .copied()
                            .filter(|s| *s != sku.as_str() && !live_by_sku[s].iter().any(|x| own.contains(x)))
                            .collect();
                        let remark = if (main_cover.len() >= 2 && main_group.contains(sid))
                            || covered(sid).len() == live_skus.len()
                        {
                            DONE
                        } else {
                            NOT_DONE
                        };
                        let text: Vec<String> = missing
                            .iter()
                            .map(|s| format!("{s} ({})", live_by_sku[s].join("/")))
                            .collect();
                        rows.push(make_row(sid, sku, remark, "ADD", text.join(", "), None));
                    }
                }
                let expected_s: BTreeSet<String> = expected.iter().map(|s| s.to_string()).collect();
                for sid in portal_union.difference(&expected_s) {
                    let sku = match style_info.get(sid.as_str()) {
                        Some(i) if !i.my_sku.is_empty() => i.my_sku.clone(),
                        _ => inp.style_sku.get(sid).and_then(bundle::text).unwrap_or_default(),
                    };
                    rows.push(make_row(sid, &sku, EXTRA, "REMOVE", String::new(), None));
                }
            }
        }
    }
    rows
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Python `pending_group_styles`: {unique id: (brand, article, style ids to upload)} in report order; a style an
/// upload cannot move gets REMARK "IN ANOTHER GROUP: UNGROUP FIRST".
pub fn pending_group_styles(rows: &mut [Row]) -> Vec<(String, Value, Value, Vec<Value>)> {
    let mut uids: Vec<(String, Vec<usize>)> = vec![];
    for (i, r) in rows.iter().enumerate() {
        let u = bundle::text(r.get("Unique ID")).unwrap_or_default();
        match uids.iter_mut().find(|x| x.0 == u) {
            Some(x) => x.1.push(i),
            None => uids.push((u, vec![i])),
        }
    }
    let mut out = vec![];
    for (uid, idx) in uids {
        if !idx
            .iter()
            .any(|i| rows[*i].get("GROUPING REMARK").as_str() == Some(NOT_DONE))
        {
            continue;
        }
        // sku -> ((not duplicate, active, sale), style id)
        let mut best: Vec<(String, (bool, bool, i64), Value)> = vec![];
        for i in &idx {
            let r = &rows[*i];
            let remark = r.get("GROUPING REMARK").as_str().unwrap_or_default();
            if TEMPLATE_SKIP.contains(&remark) || !truthy(r.get("Style ID")) {
                continue;
            }
            let sale = r.get("SALE");
            let score = (
                remark != DUPLICATE,
                r.get("STATUS").as_str() == Some("Active"),
                if sale.is_i64() { sale.as_i64().unwrap_or(0) } else { 0 },
            );
            let sku = bundle::text(r.get("SKU")).unwrap_or_default();
            match best.iter_mut().find(|b| b.0 == sku) {
                Some(b) if score > b.1 => {
                    b.1 = score;
                    b.2 = r.get("Style ID").clone();
                }
                Some(_) => {}
                None => best.push((sku, score, r.get("Style ID").clone())),
            }
        }
        let mut style_ids: Vec<Value> = best.into_iter().map(|b| b.2).collect();
        let mut by_sid: HashMap<String, usize> = HashMap::new();
        for i in &idx {
            by_sid.insert(rows[*i].get("Style ID").to_string(), *i);
        }
        let ids_of = |rows: &[Row], sid: &Value| -> BTreeSet<String> {
            let r = &rows[by_sid[&sid.to_string()]];
            if !r.group.is_empty() {
                return r.group.clone();
            }
            bundle::or_empty(r.get("PORTAL GROUP"))
                .split(", ")
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        };
        let grouped: Vec<Value> = style_ids
            .iter()
            .filter(|s| ids_of(rows, s).len() > 1)
            .cloned()
            .collect();
        if grouped.len() > 1 {
            let mut anchor = &grouped[0];
            for s in &grouped {
                if ids_of(rows, s).len() > ids_of(rows, anchor).len() {
                    anchor = s;
                }
            }
            let anchor_ids = ids_of(rows, anchor);
            for s in &grouped {
                if s != anchor && !anchor_ids.contains(&bundle::text(s).unwrap_or_default()) {
                    let i = by_sid[&s.to_string()];
                    rows[i].set("REMARK", json!("IN ANOTHER GROUP: UNGROUP FIRST"));
                }
            }
            let anchor = anchor.clone();
            style_ids.retain(|s| *s == anchor || !grouped.contains(s));
        }
        if style_ids.len() >= 2 {
            let first = &rows[idx[0]];
            out.push((
                uid,
                first.get("Brand").clone(),
                first.get("Article Type").clone(),
                style_ids,
            ));
        }
    }
    out
}

fn pairs(b: &Bundle, key: &str) -> HashMap<String, Value> {
    b.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((bundle::text(p.get(0)?)?, p.get(1)?.clone())))
                .collect()
        })
        .unwrap_or_default()
}

/// The recorded inputs.
pub fn inputs(b: &Bundle) -> Result<Inputs> {
    let groups = b
        .get("groups")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|g| {
                    let cat = g.get(0).and_then(bundle::text).unwrap_or_default();
                    let skus = g
                        .get(1)
                        .and_then(Value::as_array)
                        .map(|s| s.iter().map(|x| bundle::text(x).unwrap_or_default()).collect())
                        .unwrap_or_default();
                    (cat, skus)
                })
                .collect()
        })
        .unwrap_or_default();
    let t: Table = b.table("styles")?;
    let c = |r: &[Value], k: &str| bundle::text(t.cell(r, k)).unwrap_or_default();
    let styles = t
        .rows
        .iter()
        .map(|r| Style {
            account: c(r, "account"),
            style_id: c(r, "style_id"),
            brand: c(r, "brand"),
            article: c(r, "article"),
            my_sku: c(r, "my_sku"),
            status: c(r, "status"),
        })
        .collect();
    let sales = b
        .get("sales")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some(((bundle::text(p.get(0)?)?, bundle::text(p.get(1)?)?), p.get(2)?.clone())))
                .collect()
        })
        .unwrap_or_default();
    let inventory = b
        .get("inventory")
        .filter(|v| !v.is_null())
        .map(|_| pairs(b, "inventory"));
    let cache = b
        .get("cache")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let colours = p
                        .get(3)?
                        .as_array()?
                        .iter()
                        .map(|x| bundle::text(x).unwrap_or_else(|| "None".into()))
                        .collect();
                    Some((
                        bundle::text(p.get(0)?)?,
                        Portal {
                            live: p.get(1)?.as_bool()?,
                            color: p.get(2)?.clone(),
                            colours,
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Inputs {
        groups,
        styles,
        final_sku: pairs(b, "final"),
        style_sku: pairs(b, "style"),
        sales,
        inventory,
        cache,
    })
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-grouping");
    let inp = inputs(b)?;
    let connected = portal_components(&inp.cache);
    let mut accounts: Vec<&str> = inp
        .styles
        .iter()
        .map(|s| s.account.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    accounts.sort();
    let py_rows: HashMap<String, Value> = pairs(b, "rows");
    let py_pending: HashMap<String, Value> = pairs(b, "pending");
    for a in accounts {
        let mut rows = build_account_rows(a, &inp, &connected);
        let pending = pending_group_styles(&mut rows);
        let mine: Vec<Value> = rows.iter().map(|r| Value::Array(r.cells.clone())).collect();
        rep.value(
            &format!("{a} rows"),
            &json!(mine),
            py_rows.get(a).unwrap_or(&Value::Null),
        );
        let mine_p: Vec<Value> = pending.iter().map(|(u, br, ar, ids)| json!([u, br, ar, ids])).collect();
        rep.value(
            &format!("{a} groups to submit"),
            &json!(mine_p),
            py_pending.get(a).unwrap_or(&Value::Null),
        );
    }
    Ok(rep)
}
