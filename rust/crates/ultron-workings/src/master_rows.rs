//! The master sheet's row rules (`master_sheet/pipeline.py`): the owner's approved brand prefixes dropped from
//! saved SKUs, SKU columns filled from OMSGuru's mapping, one MY SKU per style, unknown prefixes found for the
//! owner, one DESIGN-NO per style, and each row's REMARK (blank, UNMANAGED, INACTIVE or UNMAPPED).
//!
//! Only the rules, on MASTER DATA rows in legacy.py's column order: reading the portal files and OMSGuru's export
//! and writing the workbook stay Python's. Tested against the Python rules on made-up rows (no run of its own yet).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::Value;

use crate::master_sku::{
    APPROVED_PREFIXES, CONDITIONAL_PREFIXES, is_prefix, normalize_text, parse_and_clean, plain_style, text,
};

/// legacy.py MASTER_COLUMNS positions the rules use.
const SELLER: usize = 0;
const LISTING: usize = 1;
const CHANNEL: usize = 2;
const PRODUCT: usize = 4;
const MY: usize = 5;
const SIZE: usize = 6;
const FINAL: usize = 7;
const FINAL_MY: usize = 8;
const DESIGN: usize = 9;

pub const UNMAPPED: &str = "UNMAPPED";
pub const INACTIVE: &str = "INACTIVE";
pub const UNMANAGED: &str = "UNMANAGED";
/// The portal files' Status of a listing that is not live (NO: Snapdeal).
const OFF: [&str; 6] = [
    "INACTIVE",
    "DEACTIVE",
    "NO",
    "BLOCKED",
    "ARCHIVED",
    "READY FOR ACTIVATION",
];
/// Seller SKUs of one style written differently, approved by the owner (pipeline.py SAME_STYLE keys).
const SAME_STYLE_KEYS: [&str; 7] = [
    "BT-2-LACE",
    "A-COORD-PA-1",
    "DRESS-WH-B",
    "LF-1",
    "AY-SS25-W-SH-SW5703-03B",
    "AY-SS25-W-TO-5804-02-01B",
    "SS24-W-TO-TQ4289-A",
];

const CHANNEL_LABELS: [(&str, &str); 19] = [
    ("ajio", "AJIO"),
    ("ajio api", "AJIO API"),
    ("amazon", "AMAZON"),
    ("amazon df", "AMAZON DF"),
    ("amazon direct fulfillment", "AMAZON DF"),
    ("amazon smart", "AMAZON SMART"),
    ("amazon smartconnect wi", "AMAZON SMART"),
    ("flipkart", "FLIPKART"),
    ("limeroad", "LIMEROAD"),
    ("meesho", "MEESHO"),
    ("myntra", "MYNTRA"),
    ("myntra dbcc", "MYNTRA DBCC"),
    ("myntra dressberry cc", "MYNTRA DBCC"),
    ("myntra fashfun murcia cc", "MYNTRA FMCC"),
    ("myntra fmcc", "MYNTRA FMCC"),
    ("myntra ppmp", "MYNTRA PPMP"),
    ("nykaa", "NYKAA"),
    ("nykaa fashion", "NYKAA"),
    ("snapdeal", "SNAPDEAL"),
];

pub type Row = Vec<Value>;

fn cell(row: &Row, at: usize) -> String {
    row.get(at).map(text).unwrap_or_default()
}

fn set(row: &mut Row, at: usize, v: &str) {
    if row.len() <= at {
        row.resize(at + 1, Value::Null);
    }
    row[at] = Value::String(v.to_string());
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_numeric())
}

/// legacy.py `channel_label`: MYNTRA FASHFUN MURCIA CC -> MYNTRA FMCC; an unknown channel in upper case.
pub fn channel_label(v: &Value) -> String {
    let raw = text(v);
    let folded = raw.to_lowercase();
    CHANNEL_LABELS
        .iter()
        .find(|(k, _)| *k == folded)
        .map_or_else(|| raw.to_uppercase(), |(_, l)| l.to_string())
}

/// The portal of a channel: MYNTRA PPMP -> MYNTRA.
fn portal(v: &Value) -> String {
    channel_label(v).split_whitespace().next().unwrap_or("").to_string()
}

/// `drop_approved_prefixes`: FYR1-TOP-FK-A33-M -> TOP-FK-A33-M in the four SKU columns; how many rows.
pub fn drop_approved_prefixes(rows: &mut [Row]) -> usize {
    let mut changed = 0;
    for row in rows.iter_mut() {
        let mut hit = false;
        for at in [SIZE, FINAL, MY, FINAL_MY] {
            let t = cell(row, at);
            let (first, rest) = t.split_once('-').unwrap_or((t.as_str(), ""));
            if APPROVED_PREFIXES.contains(&first.to_uppercase().as_str())
                && !rest.is_empty()
                && !is_digits(rest.split('-').next().unwrap_or(""))
            {
                let rest = rest.to_string();
                set(row, at, &rest);
                hit = true;
            }
        }
        changed += usize::from(hit);
    }
    changed
}

/// `fill_from_omsguru`: a row whose seller SKU gives no SKU columns takes them from OMSGuru's SKU, when that is a
/// sized SKU of a style in use; how many rows.
pub fn fill_from_omsguru(rows: &mut [Row]) -> usize {
    let used: HashSet<String> = rows.iter().flat_map(|r| [cell(r, MY), cell(r, FINAL_MY)]).collect();
    let mut filled = 0;
    for row in rows.iter_mut() {
        if [MY, SIZE, FINAL, FINAL_MY].iter().any(|&i| !cell(row, i).is_empty()) {
            continue;
        }
        if let Some(p) = parse_and_clean(&cell(row, PRODUCT))
            && used.contains(&p.my_sku)
        {
            set(row, MY, &p.my_sku);
            set(row, FINAL_MY, &p.my_sku);
            set(row, SIZE, &p.normalized);
            set(row, FINAL, &p.normalized);
            filled += 1;
        }
    }
    filled
}

fn size_end(s: &str) -> bool {
    let Some((_, last)) = s.rsplit_once('-') else {
        return false;
    };
    matches!(last, "XS" | "S" | "M" | "L" | "XL" | "XXL")
        || (last.len() == 3 && last.ends_with("XL") && ('2'..='9').contains(&last.chars().next().unwrap_or(' ')))
}

/// `same_style`: one style, one MY SKU (BT-NEW-M -> BT-1-M, KU-1-XS-L -> KU-1-L, JUMP- -> JUMPSUIT-); how many rows.
/// `by_family` holds the styles the MASTER SKU sheet lists itself (upper case).
pub fn same_style(rows: &mut [Row], by_family: &HashSet<String>) -> usize {
    let used: HashSet<String> = rows.iter().flat_map(|r| [cell(r, MY), cell(r, FINAL_MY)]).collect();
    let mut changed = 0;
    for row in rows.iter_mut() {
        let (old, sized, master) = (cell(row, MY), cell(row, SIZE), cell(row, FINAL_MY));
        let base = plain_style(&old);
        if base == old
            || !sized.starts_with(&format!("{old}-"))
            || (by_family.contains(&old.to_uppercase()) && !SAME_STYLE_KEYS.contains(&old.as_str()))
        {
            continue;
        }
        if size_end(&old) && !size_end(&sized) {
            continue;
        }
        let style = if master == base || (old.ends_with("NEW") && !master.is_empty() && !master.ends_with("NEW")) {
            master.clone()
        } else if (master.is_empty() || master == old) && used.contains(&base) {
            base
        } else {
            continue;
        };
        let new_size = format!("{style}{}", &sized[old.len()..]);
        set(row, MY, &style);
        set(row, SIZE, &new_size);
        if master != style {
            set(row, FINAL_MY, &style);
            set(row, FINAL, &new_size);
        }
        changed += 1;
    }
    changed
}

/// `new_prefixes`: what looks like a brand prefix the tool does not know, in the order found: (prefix, rows, a
/// seller SKU), for the owner to approve.
pub fn new_prefixes(rows: &[Row]) -> Vec<(String, usize, String)> {
    let mut order: Vec<String> = vec![];
    let mut families: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let my = cell(row, MY);
        if !my.is_empty() {
            let key = my.to_uppercase();
            if !families.contains_key(&key) {
                order.push(key.clone());
            }
            families.entry(key).or_default().push(cell(row, SELLER));
        }
    }
    let mut found_order: Vec<String> = vec![];
    let mut found: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for sku in &order {
        let Some((first, rest)) = sku.split_once('-') else {
            continue;
        };
        if rest.is_empty() || is_prefix(first) || CONDITIONAL_PREFIXES.contains(&first) {
            continue;
        }
        if !found.contains_key(first) {
            found_order.push(first.to_string());
        }
        let known = families.contains_key(rest) && rest.chars().any(char::is_alphabetic);
        found.entry(first.to_string()).or_default().push((sku.clone(), known));
    }
    let mut out = vec![];
    for first in found_order {
        let skus = &found[&first];
        let sellers: Vec<&String> = skus.iter().flat_map(|(s, _)| &families[s]).collect();
        let used = skus.iter().filter(|(_, k)| *k).count();
        if used >= 2
            && used * 2 >= skus.len()
            && sellers
                .iter()
                .all(|s| normalize_text(s).starts_with(&format!("{first}-")))
        {
            out.push((first, sellers.len(), sellers[0].clone()));
        }
    }
    out
}

/// `same_design`: every size of a MASTER STYLE CODE carries the style's DESIGN-NO; (rows filled, styles with two
/// codes).
pub fn same_design(rows: &mut [Row]) -> (usize, Vec<String>) {
    let mut codes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in rows.iter() {
        let (s, d) = (cell(r, FINAL_MY), cell(r, DESIGN));
        if !s.is_empty() && !d.is_empty() {
            codes.entry(s.to_uppercase()).or_default().insert(d);
        }
    }
    let mut filled = 0;
    for r in rows.iter_mut() {
        if let Some(found) = codes.get(&cell(r, FINAL_MY).to_uppercase())
            && cell(r, DESIGN).is_empty()
            && found.len() == 1
        {
            let code = found.iter().next().cloned().unwrap_or_default();
            set(r, DESIGN, &code);
            filled += 1;
        }
    }
    (
        filled,
        codes.into_iter().filter(|(_, v)| v.len() > 1).map(|(k, _)| k).collect(),
    )
}

/// One of OMSGuru's listings: (channel SKU, listing id, channel).
pub struct Listing {
    pub channel_sku: Value,
    pub listing_id: Value,
    pub channel: Value,
}

type Found = (
    HashSet<(String, String)>,
    HashSet<(String, String)>,
    HashSet<(String, String)>,
);

fn index(listings: &[Listing], disabled: &HashSet<String>) -> Found {
    let (mut ids, mut codes, mut elsewhere) = (HashSet::new(), HashSet::new(), HashSet::new());
    for l in listings {
        let label = channel_label(&l.channel);
        ids.insert((label.clone(), text(&l.listing_id)));
        if !text(&l.channel_sku).is_empty() {
            codes.insert((label.clone(), text(&l.channel_sku).to_uppercase()));
        }
        if !text(&l.listing_id).is_empty() && !disabled.contains(&label) {
            let p = label.split_whitespace().next().unwrap_or("").to_string();
            elsewhere.insert((p, text(&l.listing_id)));
        }
    }
    (ids, codes, elsewhere)
}

fn has(found: &Found, row: &Row) -> bool {
    let (ids, codes, elsewhere) = found;
    let channel = row.get(CHANNEL).cloned().unwrap_or(Value::Null);
    let key = (channel_label(&channel), cell(row, LISTING));
    let seller = cell(row, SELLER);
    ids.contains(&key)
        || (!seller.is_empty() && codes.contains(&(key.0.clone(), seller.to_uppercase())))
        || elsewhere.contains(&(portal(&channel), key.1.clone()))
}

/// `remarks_of`: REMARK per row. Blank when OMSGuru's export carries the listing; UNMANAGED when its UnManaged tab
/// does; INACTIVE when the portal files have it only as not live, or none has it and its OMSGuru SKU says DELIST;
/// else UNMAPPED. `combined` rows are legacy.py COMBINED_COLUMNS (Portal, ..., Listing / SKU ID, ..., Status).
pub fn remarks_of(
    rows: &[Row],
    oms: &[Listing],
    combined: &[Row],
    disabled: &HashSet<String>,
    unmanaged: &[Listing],
) -> Vec<&'static str> {
    let (managed, not_managed) = (index(oms, disabled), index(unmanaged, disabled));
    let mut states: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for r in combined {
        let p = portal(r.first().unwrap_or(&Value::Null));
        states
            .entry((p, cell(r, 3)))
            .or_default()
            .insert(cell(r, 11).to_uppercase());
    }
    rows.iter()
        .map(|row| {
            if has(&managed, row) {
                ""
            } else if has(&not_managed, row) {
                UNMANAGED
            } else {
                let channel = row.get(CHANNEL).cloned().unwrap_or(Value::Null);
                let off = match states.get(&(portal(&channel), cell(row, LISTING))) {
                    Some(seen) => seen.iter().all(|s| OFF.contains(&s.as_str())),
                    None => cell(row, PRODUCT).to_uppercase().starts_with("DELIST"),
                };
                if off { INACTIVE } else { UNMAPPED }
            }
        })
        .collect()
}
