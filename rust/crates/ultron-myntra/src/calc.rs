//! Myntra calculator (Python `src/ultron/workings/myntra_calc/pipeline.py`): the bot's own rules before the owner's
//! V2 scripts run. The live styles of the account's brands from the portal's style list, one style per Brand x
//! Category for the styles file, and the TP TO SP rows: a row for every live style the table lacks (an empty row first,
//! else copied down from the last row), gender, Return % and TP = COST x 1.22 (NA without a cost), SKU = the
//! MasterSheet's MASTER STYLE CODE. The portal scan, the rate card export, the owner's V2 scripts (run unchanged in
//! Python), the rate history and Drive stay in Python.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::bundle::{self, Bundle};
use crate::compare::Report;

const MARKUP: f64 = 1.22;
const NA: &str = "NA";
const BRANDS: [&str; 4] = ["Fashfun", "Murcia", "DressBerry", "all about you"];
const ALL_BRANDS: [&str; 1] = ["EXIM"];
const RETURNS: f64 = 0.30;

// The TP TO SP cells the shadow checks, in Python's SHADOW_COLS order.
const SID: usize = 0;
const BRAND: usize = 1;
const CATEGORY: usize = 2;
const GENDER: usize = 3;
const SKU: usize = 4;
const TP: usize = 5;
const RETURN: usize = 6;

/// A (style id, brand, category).
pub type Style = (i64, String, String);

/// Python's `float(text)` (whitespace around, `_` between digits, "inf" / "nan").
fn py_float(s: &str) -> Option<f64> {
    let s = s.trim();
    let b = s.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'_' && !(i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            return None;
        }
    }
    s.replace('_', "").parse().ok()
}

/// The pipeline's `num(x)`: `float(str(x).replace(",", "").strip())`, None when it is not a number.
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => py_float(&s.replace(',', "")),
        _ => None,
    }
}

/// Python's truth of a cell value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A truthy number (Python's `if sid := num(...)`): NaN counts, 0 does not.
fn some(x: Option<f64>) -> Option<f64> {
    x.filter(|x| *x != 0.0)
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// `style_list`: STYLE ID, BRAND, ARTICLE TYPE of the portal's list, in its order, the first of each style id.
pub fn style_list(portal: &[Vec<Value>]) -> Vec<Style> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in portal {
        let cell = |i: usize| r.get(i).unwrap_or(&Value::Null);
        let Some(sid) = some(num(cell(0))) else { continue };
        let sid = sid as i64;
        if seen.insert(sid) {
            let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
            out.push((sid, text(cell(1)), text(cell(2))));
        }
    }
    out
}

/// `pick_styles`: the live styles (the account's brands; EXIM every brand) and one style per Brand x Category, a live
/// one first, else a calculator row, sorted by Brand, Category.
pub fn pick_styles(account: &str, portal: &[Vec<Value>], rows: &[Style]) -> (Vec<Style>, Vec<Value>) {
    let mine = ALL_BRANDS.contains(&account);
    let ours: HashSet<String> = BRANDS.iter().map(|b| b.to_lowercase()).collect();
    let live: Vec<Style> = style_list(portal)
        .into_iter()
        .filter(|(_, b, _)| mine || ours.contains(&b.to_lowercase()))
        .collect();
    let mut pick: BTreeMap<(String, String), i64> = BTreeMap::new();
    for (sid, b, c) in live
        .iter()
        .chain(rows.iter().filter(|x| mine || ours.contains(&x.1.to_lowercase())))
    {
        pick.entry((b.clone(), c.clone())).or_insert(*sid);
    }
    let styles = pick
        .into_iter()
        .map(|((b, c), sid)| json!({"brand": b, "category": c, "styleId": sid}))
        .collect();
    (live, styles)
}

/// The costs `tp_of` reads: the MasterSheet's (code, COST) by style id and the cost sheet's COST by code (None: the
/// cost sheet was not read, the MasterSheet's COST is used).
pub struct Costs {
    pub master: HashMap<i64, (String, Value)>,
    pub sheet: Option<HashMap<String, Value>>,
}

impl Costs {
    /// `tp_of(style id, SKU)` -> (SKU, TP).
    pub fn tp_of(&self, sid: i64, sku: &Value) -> (String, Value) {
        let (code, ms_cost) = self
            .master
            .get(&sid)
            .map_or(("", &Value::Null), |(c, v)| (c.as_str(), v));
        let code = if !code.is_empty() {
            code.to_string()
        } else if truthy(sku) {
            bundle::text(sku).unwrap_or_default().trim().to_string()
        } else {
            String::new()
        };
        let cost = match &self.sheet {
            Some(sheet) => sheet.get(&code).unwrap_or(&Value::Null),
            None => ms_cost,
        };
        let tp = match num(cost) {
            Some(c) if truthy(cost) => json!(crate::pyfmt::round(c * MARKUP, 2)),
            _ => json!(NA),
        };
        (code, tp)
    }
}

/// `sync_rows` on the table's cells: header, rows before -> rows after, and the counts.
pub fn sync_rows(
    head: &[Value],
    before: &[Vec<Value>],
    live: &[Style],
    genders: &HashMap<(String, String), String>,
    costs: &Costs,
) -> (Vec<Vec<Value>>, Value) {
    let mut grid: Vec<Vec<Value>> = before.to_vec();
    let mut have = HashSet::new();
    let mut empty = std::collections::VecDeque::new();
    let mut returns: Vec<(f64, usize)> = Vec::new();
    for (i, row) in grid.iter().enumerate() {
        if let Some(sid) = some(num(&row[SID])) {
            have.insert(sid as i64);
            if let Some(x) = num(&row[RETURN]) {
                match returns.iter_mut().find(|(k, _)| *k == x) {
                    Some(e) => e.1 += 1,
                    None => returns.push((x, 1)),
                }
            }
        } else {
            empty.push_back(i);
        }
    }
    // Counter.most_common(1): the first key with the highest count
    let mut ret = RETURNS;
    let mut best = 0;
    for (k, n) in &returns {
        if *n > best {
            (ret, best) = (*k, *n);
        }
    }
    let new: Vec<&Style> = live.iter().filter(|x| !have.contains(&x.0)).collect();
    for (sid, brand, category) in &new {
        let r = match empty.pop_front() {
            Some(r) => r,
            None => {
                // copied down from the table's last row before the sync (its header when it had none)
                let src = before
                    .len()
                    .checked_sub(1)
                    .map_or_else(|| head.to_vec(), |i| grid[i].clone());
                grid.push(src);
                grid.len() - 1
            }
        };
        let gender = genders
            .get(&(brand.clone(), category.clone()))
            .filter(|g| !g.is_empty());
        let row = &mut grid[r];
        row[SID] = json!(sid);
        row[BRAND] = json!(brand);
        row[CATEGORY] = json!(category);
        row[GENDER] = json!(gender.map_or("Women", String::as_str));
        row[RETURN] = json!(ret);
    }
    let (mut rows, mut na) = (0, 0);
    for row in &mut grid {
        let Some(sid) = some(num(&row[SID])) else { continue };
        rows += 1;
        let (code, tp) = costs.tp_of(sid as i64, &row[SKU]);
        if !code.is_empty() {
            row[SKU] = json!(code);
        }
        na += usize::from(tp == json!(NA));
        row[TP] = tp;
    }
    (grid, json!({"rows": rows, "new": new.len(), "na": na}))
}

fn styles(v: &Value) -> Vec<Style> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((x.get(0)?.as_i64()?, s(x.get(1)?), s(x.get(2)?))))
                .collect()
        })
        .unwrap_or_default()
}

fn grid(v: &Value) -> Vec<Vec<Value>> {
    v.as_array()
        .map(|a| a.iter().map(|r| r.as_array().cloned().unwrap_or_default()).collect())
        .unwrap_or_default()
}

/// One account of the bundle, ported and compared.
fn account(rep: &mut Report, a: &Value) -> Result<()> {
    let name = a
        .get("account")
        .and_then(Value::as_str)
        .context("account without a name")?;
    let null = Value::Null;
    let get = |k: &str| a.get(k).unwrap_or(&null);
    let (live, picked) = pick_styles(name, &grid(get("portal")), &styles(get("rows")));
    let mine: Vec<Value> = live.iter().map(|(i, b, c)| json!([i, b, c])).collect();
    rep.value(&format!("{name} live styles"), &json!(mine), get("live"));
    rep.value(&format!("{name} styles file"), &json!(picked), get("styles"));

    let genders: HashMap<(String, String), String> = grid(get("genders"))
        .iter()
        .filter(|g| g.len() == 3)
        .map(|g| ((s(&g[0]), s(&g[1])), s(&g[2])))
        .collect();
    let master = grid(get("master"))
        .iter()
        .filter_map(|m| {
            Some((
                m.first()?.as_i64()?,
                (s(m.get(1)?), m.get(2).cloned().unwrap_or(Value::Null)),
            ))
        })
        .collect();
    let sheet = (!get("sheet").is_null()).then(|| {
        grid(get("sheet"))
            .iter()
            .filter_map(|c| Some((s(c.first()?), c.get(1).cloned().unwrap_or(Value::Null))))
            .collect()
    });
    let head = get("head").as_array().cloned().unwrap_or_else(|| vec![Value::Null; 7]);
    let (after, counts) = sync_rows(&head, &grid(get("before")), &live, &genders, &Costs { master, sheet });
    let after: Vec<Value> = after.into_iter().map(Value::Array).collect();
    rep.value(&format!("{name} TP TO SP rows"), &json!(after), get("after"));
    rep.value(&format!("{name} counts"), &counts, get("counts"));
    Ok(())
}

/// The calculator run's accounts, ported and compared with Python's.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-calc");
    for a in b.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default() {
        if let Err(e) = account(&mut rep, &a) {
            rep.error(format!("{e:#}"));
        }
    }
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_float() {
        assert_eq!(num(&json!(" 1,234.5 ")), Some(1234.5));
        assert_eq!(num(&json!("1_000")), Some(1000.0));
        assert_eq!(num(&json!("1__0")), None);
        assert_eq!(num(&json!("None")), None);
        assert_eq!(num(&json!(true)), None);
        assert_eq!(num(&Value::Null), None);
    }

    #[test]
    fn tp_from_cost() {
        let costs = Costs {
            master: HashMap::from([(1, ("A1".to_string(), json!(100.0))), (2, (String::new(), json!(50)))]),
            sheet: None,
        };
        assert_eq!(costs.tp_of(1, &json!("X")), ("A1".to_string(), json!(122.0)));
        assert_eq!(costs.tp_of(2, &json!(" X9 ")), ("X9".to_string(), json!(61.0)));
        assert_eq!(costs.tp_of(3, &Value::Null), (String::new(), json!(NA)));
    }
}
