//! The master sheet tool's steps after the mapping (`master_sheet/legacy.py` and `pipeline.py update`): colours and
//! portal ids from the portal files, the combined portal table, the master rows learnt and built, the MASTER SKU,
//! FABRIC CODE and LAUNCH DATE sheets applied, the SKU rules, and `update` itself, step for step.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Result, bail};
use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;
use serde_json::{Value, json};

use crate::master_files::{
    AJIO_SHEET, Book, Grid, Loader, Mode, ajio_rows, build_brand_indexes, dict_rows, dt_of, dt_value,
    find_meesho_exports, flipkart_rows, fold_row, header_row, load_oms_rows, load_portal_records, meesho_export_sheet,
    portal_files, sheet_row, sheet_rows, snapdeal_rows,
};
use crate::master_map::{
    FileRow, Input, MasterResult, Record, build_index, get, map_input, map_result_brands, postprocess_results,
};
use crate::master_rows::{
    Listing, Row, channel_label, drop_approved_prefixes, fill_from_omsguru, new_prefixes, remarks_of, same_design,
    same_style,
};
use crate::master_sku::{
    ajio_style_code, canonical_brand, input_portal, is_colour, normalize_text, parse_and_clean, text, without_colour,
};

pub const WIDTH: usize = 21;
const SELLER: usize = 0;
const LISTING: usize = 1;
const CHANNEL: usize = 2;
const BRAND: usize = 3;
const PRODUCT: usize = 4;
const MY: usize = 5;
const SIZE: usize = 6;
const FINAL: usize = 7;
const FINAL_MY: usize = 8;
const DESIGN: usize = 9;
const LAUNCH: usize = 10;
const PORTAL_DATE: usize = 11;
const IDS: usize = 12;
const COLOR: usize = 20;
/// AJIO JIOCODE and MYNTRA SKU CODE: rewritten from the portal files whenever they give one.
const AUTHORITATIVE: [usize; 2] = [7, 1];
const AJIO_STYLE_DIGITS: usize = 9;

pub const BASE_COLUMNS: [&str; 11] = [
    "Channel Listing SKU Code",
    "Channel Listing Id",
    "Channel Name",
    "Brand",
    "Product SkuCode (Reference Only)",
    "MY SKU",
    "SIZE SKU",
    "FINAL SKU",
    "FINAL MY SKU",
    "DESIGN-NO",
    "LAUNCH DATE",
];
pub const MASTER_COLUMNS: [&str; WIDTH] = [
    "Channel Listing SKU Code",
    "Channel Listing Id",
    "Channel Name",
    "Brand",
    "Product SkuCode (Reference Only)",
    "MY SKU",
    "SIZE SKU",
    "FINAL SKU",
    "FINAL MY SKU",
    "DESIGN-NO",
    "LAUNCH DATE",
    "PORTAL LISTING DATE",
    "MYNTRA STYLE ID",
    "MYNTRA SKU CODE",
    "FLIPKART FSN",
    "MEESHO PRODUCT ID",
    "MEESHO CATALOG ID",
    "MEESHO PRODUCT IDENTIFIER",
    "AMAZON ASIN",
    "AJIO JIOCODE",
    "COLOR",
];

fn cell(row: &Row, at: usize) -> String {
    row.get(at).map(text).unwrap_or_default()
}

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

fn or_none(v: &str) -> Value {
    if v.is_empty() { Value::Null } else { s(v) }
}

fn label(v: &str) -> String {
    channel_label(&s(v))
}

/// `row_key`: (channel label, listing id text).
pub fn row_key(channel: &Value, listing: &Value) -> (String, String) {
    (channel_label(channel), text(listing))
}

/// Distinct values in the order first seen (a Python set that the tool only asks "exactly one?").
#[derive(Clone, Default, Debug)]
struct Seen(Vec<String>);

impl Seen {
    fn add(&mut self, v: &str) {
        if !self.0.iter().any(|x| x == v) {
            self.0.push(v.to_string());
        }
    }
    fn only(&self) -> String {
        if self.0.len() == 1 {
            self.0[0].clone()
        } else {
            String::new()
        }
    }
}

/// A Python Counter's `most_common(1)` key: the largest count, the first seen among equals.
fn most_common<K: Clone + PartialEq>(c: &[(K, usize)]) -> Option<K> {
    let mut best: Option<&(K, usize)> = None;
    for e in c {
        if best.is_none_or(|b| e.1 > b.1) {
            best = Some(e);
        }
    }
    best.map(|b| b.0.clone())
}

fn bump<K: PartialEq + Clone>(c: &mut Vec<(K, usize)>, k: &K) {
    match c.iter_mut().find(|(x, _)| x == k) {
        Some(e) => e.1 += 1,
        None => c.push((k.clone(), 1)),
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `ColorIndex`: colours from the AJIO inventory views and the Myntra style reports.
#[derive(Default)]
pub struct ColorIndex {
    by_size_sku: HashMap<String, Seen>,
    by_family: HashMap<String, Seen>,
    by_myntra_style: HashMap<String, Seen>,
    by_jio_code: HashMap<String, String>,
}

impl ColorIndex {
    fn learn(&mut self, color: &str, raw: &str, fallback: &str) {
        if let Some(p) = parse_and_clean(raw).or_else(|| parse_and_clean(fallback)) {
            self.by_size_sku.entry(p.normalized).or_default().add(color);
            self.by_family.entry(p.my_sku).or_default().add(color);
        }
    }

    pub fn new(dir: &Path) -> Result<Self> {
        let mut me = Self::default();
        for path in crate::master_files::files_by_name(dir)? {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if ext == "xlsx" {
                let mut book = Book::open(&path)?;
                if !book.names.iter().any(|n| n == AJIO_SHEET) {
                    continue;
                }
                let grid = book.grid(AJIO_SHEET, Mode::Xlsx)?;
                for (_, row) in sheet_rows(&grid, 1, 2).1 {
                    let color = get(&row, "color");
                    if color.is_empty() {
                        continue;
                    }
                    if !get(&row, "jiocode").is_empty() {
                        me.by_jio_code.insert(get(&row, "jiocode").into(), color.into());
                    }
                    let fallback = format!("{}-{}", get(&row, "seller style code"), get(&row, "size"));
                    me.learn(color, get(&row, "seller sku"), &fallback);
                }
            } else if ext == "csv" {
                let h = crate::master_files::csv_headers(&path, ',');
                if !["color", "article no", "style id"].iter().all(|k| h.contains(*k)) {
                    continue;
                }
                for raw in dict_rows(&path, ',')? {
                    let row = fold_row(&raw);
                    let color = get(&row, "color");
                    if color.is_empty() {
                        continue;
                    }
                    if !get(&row, "style id").is_empty() {
                        me.by_myntra_style
                            .entry(get(&row, "style id").into())
                            .or_default()
                            .add(color);
                    }
                    me.learn(color, get(&row, "article no"), "");
                }
            }
        }
        Ok(me)
    }

    pub fn for_row(&self, size_sku: &str, my_sku: &str, myntra_style: &str, jio_code: &str) -> String {
        let only = |m: &HashMap<String, Seen>, k: &str| m.get(k).map(Seen::only).unwrap_or_default();
        [
            only(&self.by_size_sku, size_sku),
            self.by_jio_code.get(jio_code).cloned().unwrap_or_default(),
            only(&self.by_myntra_style, myntra_style),
            only(&self.by_family, my_sku),
        ]
        .into_iter()
        .find(|c| !c.is_empty())
        .unwrap_or_default()
    }
}

fn myntra_date(v: &str) -> Option<NaiveDateTime> {
    let v = v.trim();
    (v.len() == 8 && v.chars().all(|c| c.is_ascii_digit()))
        .then(|| NaiveDate::parse_from_str(v, "%Y%m%d").ok())
        .flatten()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// `PortalIds`: the identifier columns' lookups from the portal files.
#[derive(Default)]
pub struct PortalIds {
    myntra_style_by_sku_id: HashMap<String, String>,
    myntra_style_by_seller: HashMap<String, Seen>,
    myntra_sku_code_by_sku_id: HashMap<String, String>,
    pub myntra_listed_by_sku_id: HashMap<String, NaiveDateTime>,
    flipkart_fsn_by_listing: HashMap<String, String>,
    flipkart_fsn_by_seller: HashMap<String, Seen>,
    flipkart_fsn_by_size_sku: HashMap<String, Seen>,
    meesho_catalog_by_product: HashMap<String, String>,
    meesho_identifier_by_product: HashMap<String, String>,
    meesho_identifier_by_sku_id: HashMap<String, String>,
    amazon_asin_by_listing: HashMap<String, String>,
    amazon_asin_by_seller: HashMap<String, Seen>,
    ajio_code_by_jiocode: HashMap<String, String>,
    ajio_code_by_style: HashMap<String, Seen>,
}

impl PortalIds {
    pub fn new(dir: &Path) -> Result<Self> {
        let mut me = Self::default();
        for (path, loader) in portal_files(dir)? {
            match loader {
                Loader::Myntra => me.myntra(&path)?,
                Loader::Flipkart => me.flipkart(&path)?,
                Loader::Amazon => me.amazon(&path)?,
                Loader::Meesho => me.meesho(&path)?,
                Loader::Ajio => me.ajio(&path)?,
                _ => {}
            }
        }
        for path in find_meesho_exports(dir)? {
            me.meesho_export(&path)?;
        }
        Ok(me)
    }

    fn myntra(&mut self, path: &Path) -> Result<()> {
        for raw in dict_rows(path, ',')? {
            let row = fold_row(&raw);
            let style = get(&row, "style id");
            if style.is_empty() {
                continue;
            }
            let sku_id = get(&row, "sku id");
            if !sku_id.is_empty() {
                self.myntra_style_by_sku_id.insert(sku_id.into(), style.into());
                if !get(&row, "sku code").is_empty() {
                    self.myntra_sku_code_by_sku_id
                        .insert(sku_id.into(), get(&row, "sku code").into());
                }
                if let Some(listed) = myntra_date(get(&row, "style catalogued date")) {
                    let e = self.myntra_listed_by_sku_id.entry(sku_id.into()).or_insert(listed);
                    if listed < *e {
                        *e = listed;
                    }
                }
            }
            let seller = get(&row, "seller sku code");
            if !seller.is_empty() {
                self.myntra_style_by_seller.entry(seller.into()).or_default().add(style);
            }
        }
        Ok(())
    }

    fn flipkart(&mut self, path: &Path) -> Result<()> {
        let rows = flipkart_rows(path)?;
        let grid = Book::open(path)?.grid_at(0, Mode::Xls)?;
        let headers = grid.first().map(|r| header_row(r)).unwrap_or_default();
        for need in ["listing id", "flipkart serial number", "seller sku id"] {
            if !headers.iter().any(|h| h == need) {
                bail!("{}: no {need} column", name_of(path));
            }
        }
        for (_, row) in rows {
            let fsn = get(&row, "flipkart serial number");
            if fsn.is_empty() {
                continue;
            }
            let (listing, seller) = (get(&row, "listing id"), get(&row, "seller sku id"));
            if !listing.is_empty() {
                self.flipkart_fsn_by_listing.insert(listing.into(), fsn.into());
            }
            if !seller.is_empty() {
                self.flipkart_fsn_by_seller.entry(seller.into()).or_default().add(fsn);
                if let Some(p) = parse_and_clean(seller) {
                    self.flipkart_fsn_by_size_sku.entry(p.normalized).or_default().add(fsn);
                }
            }
        }
        Ok(())
    }

    fn amazon(&mut self, path: &Path) -> Result<()> {
        for raw in dict_rows(path, '\t')? {
            let row = fold_row(&raw);
            let asin = if get(&row, "asin1").is_empty() {
                get(&row, "product-id")
            } else {
                get(&row, "asin1")
            };
            if asin.is_empty() {
                continue;
            }
            let (listing, seller) = (get(&row, "listing-id"), get(&row, "seller-sku"));
            if !listing.is_empty() {
                self.amazon_asin_by_listing.insert(listing.into(), asin.into());
            }
            if !seller.is_empty() {
                self.amazon_asin_by_seller.entry(seller.into()).or_default().add(asin);
            }
        }
        Ok(())
    }

    fn meesho(&mut self, path: &Path) -> Result<()> {
        for (_, row) in crate::master_files::meesho_rows(path)? {
            let (product, catalog) = (get(&row, "product id"), get(&row, "catalog id"));
            if !product.is_empty() && !catalog.is_empty() {
                self.meesho_catalog_by_product.insert(product.into(), catalog.into());
            }
        }
        Ok(())
    }

    fn meesho_export(&mut self, path: &Path) -> Result<()> {
        let rows: Vec<FileRow> = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
            dict_rows(path, ',')?.iter().map(fold_row).collect()
        } else {
            let Some(name) = meesho_export_sheet(path) else {
                return Ok(());
            };
            let grid = Book::open(path)?.grid(&name, Mode::Xlsx)?;
            sheet_rows(&grid, 0, 1).1.into_iter().map(|(_, r)| r).collect()
        };
        for row in rows {
            let identifier = get(&row, "product_identifier");
            if identifier.is_empty() {
                continue;
            }
            if !get(&row, "product_id").is_empty() {
                self.meesho_identifier_by_product
                    .insert(get(&row, "product_id").into(), identifier.into());
            }
            if !get(&row, "sku_id").is_empty() {
                self.meesho_identifier_by_sku_id
                    .insert(get(&row, "sku_id").into(), identifier.into());
            }
        }
        Ok(())
    }

    fn ajio(&mut self, path: &Path) -> Result<()> {
        let grid = Book::open(path)?.grid(AJIO_SHEET, Mode::Xlsx)?;
        let headers = grid.get(1).map(|r| header_row(r)).unwrap_or_default();
        if !headers.iter().any(|h| h == "jiocode") || !headers.iter().any(|h| h == "color") {
            bail!("{}: {AJIO_SHEET} has no JioCode/Color columns", name_of(path));
        }
        for values in grid.iter().skip(2) {
            let row = sheet_row(&headers, values);
            let jiocode = get(&row, "jiocode");
            let code = ajio_style_code(jiocode, get(&row, "color"));
            if code.is_empty() {
                continue;
            }
            self.ajio_code_by_jiocode.insert(jiocode.into(), code.clone());
            let style: String = jiocode.chars().take(AJIO_STYLE_DIGITS).collect();
            self.ajio_code_by_style.entry(style).or_default().add(&code);
        }
        Ok(())
    }

    /// `for_row`: the eight identifier values of one master row.
    pub fn for_row(&self, channel: &str, sku_code: &str, listing: &str, size_sku: &str) -> [String; 8] {
        let mut out: [String; 8] = Default::default();
        let only = |m: &HashMap<String, Seen>, k: &str| m.get(k).map(Seen::only).unwrap_or_default();
        let got = |m: &HashMap<String, String>, k: &str| m.get(k).cloned().unwrap_or_default();
        if channel.starts_with("MYNTRA") {
            out[0] = got(&self.myntra_style_by_sku_id, listing);
            if out[0].is_empty() {
                out[0] = only(&self.myntra_style_by_seller, sku_code);
            }
            out[1] = got(&self.myntra_sku_code_by_sku_id, listing);
        } else if channel == "FLIPKART" {
            out[2] = got(&self.flipkart_fsn_by_listing, listing);
            if out[2].is_empty() {
                out[2] = only(&self.flipkart_fsn_by_seller, sku_code);
            }
            if out[2].is_empty() && !size_sku.is_empty() {
                out[2] = only(&self.flipkart_fsn_by_size_sku, size_sku);
            }
        } else if channel == "MEESHO" {
            let product = listing.split('_').next().unwrap_or("");
            out[3] = if !product.is_empty() && product.chars().all(|c| c.is_ascii_digit()) {
                product.to_string()
            } else {
                String::new()
            };
            out[4] = got(&self.meesho_catalog_by_product, &out[3]);
            out[5] = got(&self.meesho_identifier_by_product, &out[3]);
            if out[5].is_empty() {
                out[5] = got(&self.meesho_identifier_by_sku_id, listing);
            }
        } else if channel.starts_with("AMAZON") {
            out[6] = got(&self.amazon_asin_by_listing, listing);
            if out[6].is_empty() && listing.to_uppercase().starts_with("B0") && listing.chars().count() == 10 {
                out[6] = listing.to_uppercase();
            }
            if out[6].is_empty() {
                out[6] = only(&self.amazon_asin_by_seller, sku_code);
            }
        } else if channel.starts_with("AJIO") {
            out[7] = got(&self.ajio_code_by_jiocode, listing);
            if out[7].is_empty() && !listing.is_empty() && listing.chars().all(|c| c.is_ascii_digit()) {
                let style: String = listing.chars().take(AJIO_STYLE_DIGITS).collect();
                out[7] = only(&self.ajio_code_by_style, &style);
            }
        }
        out
    }
}

/// `combined_portal_rows`: every portal file's listings in one table (legacy.py COMBINED_COLUMNS).
pub fn combined_portal_rows(dir: &Path, colors: &ColorIndex) -> Result<Vec<Row>> {
    let mut rows = vec![];
    #[allow(clippy::too_many_arguments)]
    fn emit(
        portal: &str,
        file: &str,
        brand: &str,
        listing: &str,
        style: &str,
        seller: &str,
        size: &str,
        title: &str,
        status: &str,
        color: &str,
        colors: &ColorIndex,
    ) -> Row {
        let fallback = if !style.is_empty() && !size.is_empty() {
            format!("{style}-{size}")
        } else {
            String::new()
        };
        let parsed = parse_and_clean(seller).or_else(|| parse_and_clean(&fallback));
        let mut color = color.to_string();
        if color.is_empty()
            && let Some(p) = &parsed
        {
            color = colors.for_row(&p.normalized, &p.my_sku, style, listing);
        }
        vec![
            s(portal),
            s(file),
            or_none(brand),
            or_none(listing),
            or_none(style),
            or_none(seller),
            or_none(size),
            or_none(&color),
            parsed.as_ref().map_or(Value::Null, |p| s(&p.my_sku)),
            parsed.as_ref().map_or(Value::Null, |p| s(&p.normalized)),
            or_none(title),
            or_none(status),
        ]
    }
    for (path, loader) in portal_files(dir)? {
        let f = name_of(&path);
        let f = f.as_str();
        let c = colors;
        match loader {
            Loader::Myntra => {
                for raw in dict_rows(&path, ',')? {
                    let r = fold_row(&raw);
                    let g = |k| get(&r, k);
                    rows.push(emit(
                        "MYNTRA",
                        f,
                        g("brand"),
                        g("sku id"),
                        g("style id"),
                        g("seller sku code"),
                        g("size"),
                        g("style name"),
                        g("listing status description"),
                        "",
                        c,
                    ));
                }
            }
            Loader::Amazon => {
                for raw in dict_rows(&path, '\t')? {
                    let r = fold_row(&raw);
                    let g = |k| get(&r, k);
                    let asin = if g("asin1").is_empty() {
                        g("product-id")
                    } else {
                        g("asin1")
                    };
                    rows.push(emit(
                        "AMAZON",
                        f,
                        "",
                        g("listing-id"),
                        asin,
                        g("seller-sku"),
                        "",
                        g("item-name"),
                        g("status"),
                        "",
                        c,
                    ));
                }
            }
            Loader::Flipkart => {
                for (_, r) in flipkart_rows(&path)? {
                    let g = |k| get(&r, k);
                    rows.push(emit(
                        "FLIPKART",
                        f,
                        "",
                        g("listing id"),
                        g("flipkart serial number"),
                        g("seller sku id"),
                        "",
                        g("product title"),
                        g("listing status"),
                        "",
                        c,
                    ));
                }
            }
            Loader::Meesho => {
                for (_, r) in crate::master_files::meesho_rows(&path)? {
                    let g = |k| get(&r, k);
                    rows.push(emit(
                        "MEESHO",
                        f,
                        "",
                        g("product id"),
                        g("catalog id"),
                        g("style id"),
                        g("variation"),
                        g("product name"),
                        g("stock"),
                        "",
                        c,
                    ));
                }
            }
            Loader::Ajio => {
                for (_, r) in ajio_rows(&path)? {
                    let g = |k| get(&r, k);
                    rows.push(emit(
                        "AJIO",
                        f,
                        "",
                        g("jiocode"),
                        g("seller style code"),
                        g("seller sku"),
                        g("size"),
                        "",
                        "",
                        g("color"),
                        c,
                    ));
                }
            }
            Loader::Nykaa => {
                for raw in dict_rows(&path, ',')? {
                    let r = fold_row(&raw);
                    let g = |k| get(&r, k);
                    rows.push(emit(
                        "NYKAA",
                        f,
                        g("brand name"),
                        g("nykaa sku code"),
                        "",
                        g("vendor sku code"),
                        "",
                        "",
                        g("inventory"),
                        "",
                        c,
                    ));
                }
            }
            Loader::Snapdeal => {
                for (_, r) in snapdeal_rows(&path)? {
                    let g = |k| get(&r, k);
                    if g("supc").is_empty() {
                        continue;
                    }
                    rows.push(emit(
                        "SNAPDEAL",
                        f,
                        "",
                        g("supc"),
                        "",
                        g("sku code"),
                        "",
                        g("product name"),
                        g("enabled by seller"),
                        "",
                        c,
                    ));
                }
            }
        }
    }
    Ok(rows)
}

type Learnt = Vec<(String, usize)>;

/// `learn_mappings`: FINAL MY SKU by MY SKU, DESIGN-NO and LAUNCH DATE by FINAL MY SKU, as the master has them most.
pub fn learn_mappings(rows: &[Row]) -> (HashMap<String, String>, HashMap<String, String>, HashMap<String, Value>) {
    let (mut fm, mut dn) = (Vec::<(String, Learnt)>::new(), Vec::<(String, Learnt)>::new());
    let mut ld: Vec<(String, Vec<(Value, usize)>)> = vec![];
    fn slot<'a, V>(v: &'a mut Vec<(String, V)>, k: &str) -> &'a mut V
    where
        V: Default,
    {
        if let Some(i) = v.iter().position(|(x, _)| x == k) {
            return &mut v[i].1;
        }
        v.push((k.to_string(), V::default()));
        &mut v.last_mut().expect("pushed").1
    }
    for row in rows {
        let (my, fin) = (cell(row, MY), cell(row, FINAL_MY));
        if !my.is_empty() && !fin.is_empty() {
            bump(slot(&mut fm, &my), &fin);
        }
        if !fin.is_empty() {
            let d = cell(row, DESIGN);
            if !d.is_empty() {
                bump(slot(&mut dn, &fin), &d);
            }
            if let Some(v) = row.get(LAUNCH).filter(|v| !v.is_null()) {
                bump(slot(&mut ld, &fin), v);
            }
        }
    }
    let collapse = |v: Vec<(String, Learnt)>| -> HashMap<String, String> {
        v.into_iter()
            .filter_map(|(k, c)| most_common(&c).map(|b| (k, b)))
            .collect()
    };
    let launch = ld
        .into_iter()
        .filter_map(|(k, c)| most_common(&c).map(|b| (k, b)))
        .collect();
    (collapse(fm), collapse(dn), launch)
}

/// `FinalSkus`: FINAL SKU / FINAL MY SKU from `Final Sku Sheet.xlsx`.
#[derive(Default, Debug)]
pub struct FinalSkus {
    pub by_size: HashMap<String, (String, String)>,
    pub by_family: HashMap<String, String>,
}

impl FinalSkus {
    pub fn new(path: &Path) -> Result<Self> {
        let mut me = Self::default();
        if !path.is_file() {
            return Ok(me);
        }
        let grid = Book::open(path)?.grid_at(0, Mode::Xlsx)?;
        let headers: Vec<String> = grid
            .first()
            .map(|r| r.iter().map(|v| text(v).to_uppercase()).collect())
            .unwrap_or_default();
        let at = |n: &str| headers.iter().position(|h| h == n);
        let mut missing: Vec<&str> = ["FINAL MY SKU", "FINAL SIZE SKU", "MY SKU", "SIZE SKU"]
            .into_iter()
            .filter(|n| at(n).is_none())
            .collect();
        missing.sort_unstable();
        if !missing.is_empty() {
            bail!("{} is missing column(s): {}", name_of(path), missing.join(", "));
        }
        let col = |values: &[Value], n: &str| at(n).and_then(|i| values.get(i)).map(text).unwrap_or_default();
        for values in grid.iter().skip(1) {
            let (size, my) = (col(values, "SIZE SKU"), col(values, "MY SKU"));
            let (fin, fin_my) = (col(values, "FINAL SIZE SKU"), col(values, "FINAL MY SKU"));
            if !size.is_empty() && !fin.is_empty() {
                me.by_size.insert(size.to_uppercase(), (fin, fin_my.clone()));
            }
            if !my.is_empty() && !fin_my.is_empty() {
                me.by_family.insert(my.to_uppercase(), fin_my);
            }
        }
        Ok(me)
    }

    /// `lookup`: (FINAL SKU, FINAL MY SKU) of a row, if the sheet lists it.
    pub fn lookup(&self, my: &str, size: &str) -> Option<(String, String)> {
        if let Some(e) = self.by_size.get(&size.to_uppercase()) {
            return Some(e.clone());
        }
        let fin_my = self.by_family.get(&my.to_uppercase())?;
        if !size.is_empty() && size.to_uppercase().starts_with(&my.to_uppercase()) {
            let rest: String = size.chars().skip(my.chars().count()).collect();
            return Some((format!("{fin_my}{rest}"), fin_my.clone()));
        }
        None
    }
}

/// `apply_final_skus`: FINAL SKU and FINAL MY SKU as the MASTER SKU sheet has them.
pub fn apply_final_skus(rows: &mut [Row], finals: &FinalSkus) {
    for row in rows.iter_mut() {
        let Some((fin, fin_my)) = finals.lookup(&cell(row, MY), &cell(row, SIZE)) else {
            continue;
        };
        if cell(row, FINAL) == fin && cell(row, FINAL_MY) == fin_my {
            continue;
        }
        row[FINAL] = s(&fin);
        row[FINAL_MY] = or_none(&fin_my);
    }
}

/// `read_sku_sheet`: SKU -> value of a two-column sheet (its first sheet; a merged value counts for every cell).
pub fn read_sku_sheet(path: &Path, value_headers: &[&str]) -> Result<HashMap<String, Value>> {
    if !path.is_file() {
        return Ok(HashMap::new());
    }
    let mut book = Book::open(path)?;
    let name = book.names.first().cloned().unwrap_or_default();
    let mut grid: Grid = book.grid(&name, Mode::Xlsx)?;
    let merges = book.merges(&name);
    let original = grid.clone();
    for (r0, c0, r1, c1) in merges {
        let top = original.get(r0).and_then(|r| r.get(c0)).cloned().unwrap_or(Value::Null);
        for r in r0..=r1 {
            for c in c0..=c1 {
                if let Some(v) = grid.get_mut(r).and_then(|row| row.get_mut(c)) {
                    *v = top.clone();
                }
            }
        }
    }
    let headers: Vec<String> = grid
        .first()
        .map(|r| r.iter().map(|v| text(v).to_uppercase()).collect())
        .unwrap_or_default();
    let value_at = value_headers.iter().find_map(|n| headers.iter().position(|h| h == n));
    let sku_at = headers.iter().position(|h| h == "SKU");
    let (Some(sku_at), Some(value_at)) = (sku_at, value_at) else {
        bail!(
            "{} needs a SKU column and one of: {}",
            name_of(path),
            value_headers.join(", ")
        );
    };
    let mut found = HashMap::new();
    for values in grid.iter().skip(1) {
        let sku = values.get(sku_at).map(|v| text(v).to_uppercase()).unwrap_or_default();
        let value = values.get(value_at).cloned().unwrap_or(Value::Null);
        if sku.is_empty() || text(&value).is_empty() {
            continue;
        }
        found.insert(sku, value);
    }
    Ok(found)
}

/// `as_date`: a launch date as a datetime, stored as one or as text.
pub fn as_date(v: &Value) -> Option<NaiveDateTime> {
    if let Some(t) = dt_of(v) {
        return Some(t);
    }
    let t = text(v);
    ["%Y-%m-%d", "%d-%m-%Y", "%d/%m/%Y", "%d.%m.%Y"]
        .iter()
        .find_map(|p| NaiveDate::parse_from_str(&t, p).ok())
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// `apply_supporting_sheets`: DESIGN-NO from Fabric Code.xlsx (filled or corrected), a blank LAUNCH DATE from
/// Launch Dates.xlsx; both by FINAL MY SKU, else MY SKU.
pub fn apply_supporting_sheets(rows: &mut [Row], fabric_path: &Path, launch_path: &Path) -> Result<()> {
    let fabric = read_sku_sheet(fabric_path, &["FABRIC CODE", "FABRCI CODE", "DESIGN-NO"])?;
    let launch = read_sku_sheet(launch_path, &["DATE", "LAUNCH DATE"])?;
    let lookup = |table: &HashMap<String, Value>, row: &Row| -> Option<Value> {
        [FINAL_MY, MY].iter().find_map(|&at| {
            let key = cell(row, at).to_uppercase();
            (!key.is_empty()).then(|| table.get(&key).cloned()).flatten()
        })
    };
    for row in rows.iter_mut() {
        let code = lookup(&fabric, row).map(|v| text(&v)).unwrap_or_default();
        if !code.is_empty() && cell(row, DESIGN) != code {
            row[DESIGN] = s(&code);
        }
        let blank = matches!(&row[LAUNCH], Value::Null) || row[LAUNCH] == s("");
        if blank
            && let Some(raw) = lookup(&launch, row)
            && let Some(d) = as_date(&raw)
        {
            row[LAUNCH] = dt_value(&d);
        }
    }
    Ok(())
}

/// `derive_final`: (FINAL SKU, FINAL MY SKU) from what the master has learnt.
pub fn derive_final(my: &str, size: &str, final_my_map: &HashMap<String, String>) -> (String, String) {
    let fin_my = final_my_map.get(my).cloned().unwrap_or_else(|| my.to_string());
    if !size.is_empty() && !my.is_empty() && size.starts_with(my) {
        return (format!("{fin_my}{}", &size[my.len()..]), fin_my);
    }
    (size.to_string(), fin_my)
}

/// `listing_only_results`: master rows for the listings of the portal files that OMSGuru's export lacks.
pub fn listing_only_results(inputs: &[Input], records: &[Record]) -> Vec<MasterResult> {
    let mut channel_by_key: HashMap<(String, String), String> = HashMap::new();
    for (_, a, b, channel, _) in inputs {
        let portal = input_portal(channel);
        if portal.is_empty() {
            continue;
        }
        for key in [normalize_text(a), normalize_text(b)] {
            if !key.is_empty() {
                channel_by_key
                    .entry((portal.to_string(), key))
                    .or_insert_with(|| channel.clone());
            }
        }
    }
    let mut file_channels: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    let mut unmatched = vec![];
    for r in records {
        let known: Vec<&String> = r
            .keys
            .iter()
            .filter_map(|(_, k)| channel_by_key.get(&(r.portal.clone(), k.clone())))
            .collect();
        if known.is_empty() {
            unmatched.push(r);
        } else {
            let c = file_channels.entry(r.source_file.clone()).or_default();
            for k in known {
                bump(c, k);
            }
        }
    }
    let (mut out, mut seen) = (vec![], HashSet::new());
    for r in unmatched {
        if r.status != "USABLE" || r.listing_id.is_empty() {
            continue;
        }
        let channel = file_channels
            .get(&r.source_file)
            .and_then(|c| most_common(c))
            .unwrap_or_else(|| r.portal.clone());
        if !seen.insert((label(&channel), r.listing_id.clone())) {
            continue;
        }
        out.push(MasterResult {
            original_row: 0,
            channel_sku: if r.seller_sku.is_empty() {
                r.channel_sku.clone()
            } else {
                r.seller_sku.clone()
            },
            listing_id: r.listing_id.clone(),
            channel,
            my_sku: r.my_sku.clone(),
            size_sku: r.size_sku.clone(),
            mapping_source: "Listing file only (not in OMS mapping)".into(),
            portal: r.portal.clone(),
            reference_files: r.source_file.clone(),
            match_field: r.candidate_source.clone(),
            status: "MAPPED".into(),
            reference_check: "NO OMS MAPPING".into(),
            ..MasterResult::default()
        });
    }
    out
}

/// `is_parent_or_no_size`: a parent or family listing without one valid size.
pub fn is_parent_or_no_size(r: &MasterResult) -> bool {
    let tokens = normalize_text(&r.channel_sku);
    let listing = normalize_text(&r.listing_id);
    if tokens.split('-').chain(listing.split('-')).any(|t| t == "PARENT") {
        return true;
    }
    if r.status == "PARENT FAMILY (NO SINGLE SIZE)" {
        return true;
    }
    if !r.size_sku.is_empty() && parse_and_clean(&r.size_sku).is_none() {
        return true;
    }
    !r.my_sku.is_empty() && r.size_sku.is_empty()
}

/// `resolve_listings`: the listings for the master (mapped and branded, parents left out) and OMSGuru's rows.
pub fn resolve_listings(dir: &Path) -> Result<(Vec<MasterResult>, Vec<Input>)> {
    let inputs = load_oms_rows(dir)?;
    let records = load_portal_records(dir)?;
    if records.is_empty() {
        bail!("No portal records could be loaded from {}", dir.display());
    }
    let (usable, every) = build_index(&records);
    let (mut results, ..) = map_input(&inputs, &records, &usable, &every);
    postprocess_results(&mut results);
    results.extend(listing_only_results(&inputs, &records));
    map_result_brands(&mut results, &build_brand_indexes(dir)?);
    Ok((
        results.into_iter().filter(|r| !is_parent_or_no_size(r)).collect(),
        inputs,
    ))
}

/// `build_master_rows`: (new rows, new rows without a sized SKU) for the listings the master lacks.
pub fn build_master_rows(mapped: &[MasterResult], existing: &[Row], finals: &FinalSkus) -> (Vec<Row>, Vec<Row>) {
    let (mut final_my_map, design_map, launch_map) = learn_mappings(existing);
    final_my_map.extend(finals.by_family.iter().map(|(k, v)| (k.clone(), v.clone())));
    let known: HashSet<(String, String)> = existing.iter().map(|r| row_key(&r[CHANNEL], &r[LISTING])).collect();
    let (mut new_rows, mut parked, mut seen) = (vec![], vec![], HashSet::new());
    for r in mapped {
        let key = (label(&r.channel), r.listing_id.trim().to_string());
        if known.contains(&key) || !seen.insert(key.clone()) {
            continue;
        }
        let head = vec![
            s(r.channel_sku.trim()),
            s(r.listing_id.trim()),
            s(&key.0),
            or_none(r.brand.trim()),
            or_none(r.product_reference.trim()),
        ];
        let (my, size) = (r.my_sku.trim(), r.size_sku.trim());
        if size.is_empty() {
            parked.push(head);
            continue;
        }
        let (fin, fin_my) = finals
            .lookup(my, size)
            .unwrap_or_else(|| derive_final(my, size, &final_my_map));
        let mut row = head;
        row.extend([
            or_none(my),
            or_none(size),
            or_none(&fin),
            or_none(&fin_my),
            design_map.get(&fin_my).map_or(Value::Null, |d| or_none(d)),
            launch_map.get(&fin_my).cloned().unwrap_or(Value::Null),
        ]);
        row.resize(WIDTH, Value::Null);
        new_rows.push(row);
    }
    (new_rows, parked)
}

/// `sync_product_reference`: Product SkuCode as OMSGuru's export has it, by listing id, else by a single SKU code.
pub fn sync_product_reference(rows: &mut [Row], inputs: &[Input]) {
    let mut by_id: HashMap<(String, String), String> = HashMap::new();
    let mut by_code: HashMap<(String, String), Seen> = HashMap::new();
    for (_, sku, listing, channel, product) in inputs {
        let l = label(channel);
        by_id.insert((label(&l), listing.trim().to_string()), product.trim().to_string());
        if !sku.trim().is_empty() {
            by_code
                .entry((l, sku.trim().to_uppercase()))
                .or_default()
                .add(product.trim());
        }
    }
    for row in rows.iter_mut() {
        let key = row_key(&row[CHANNEL], &row[LISTING]);
        let value = if let Some(v) = by_id.get(&key) {
            v.clone()
        } else {
            match by_code.get(&(key.0.clone(), cell(row, SELLER).to_uppercase())) {
                Some(seen) if seen.0.len() == 1 => seen.0[0].clone(),
                _ => continue,
            }
        };
        if cell(row, PRODUCT) != value {
            row[PRODUCT] = or_none(&value);
        }
    }
}

/// `refresh_mapped_columns`: SIZE SKU of rows already in the master, from the fresh listings (a blank never clears).
pub fn refresh_mapped_columns(existing: &mut [Row], mapped: &[MasterResult]) {
    let fresh: HashMap<(String, String), String> = mapped
        .iter()
        .map(|r| {
            (
                (label(&r.channel), r.listing_id.trim().to_string()),
                r.size_sku.trim().to_string(),
            )
        })
        .collect();
    for row in existing.iter_mut() {
        if let Some(v) = fresh.get(&row_key(&row[CHANNEL], &row[LISTING]))
            && !v.is_empty()
            && cell(row, SIZE) != *v
        {
            row[SIZE] = s(v);
        }
    }
}

fn title_case(t: &str) -> String {
    let mut out = String::new();
    let mut prev_letter = false;
    for c in t.chars() {
        if c.is_alphabetic() {
            if prev_letter {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev_letter = true;
        } else {
            out.push(c);
            prev_letter = false;
        }
    }
    out
}

/// `enforce_sku_rules`: no colour in any SKU column (moved to COLOR when blank), MY SKU the family of SIZE SKU.
pub fn enforce_sku_rules(rows: &mut [Row]) {
    for row in rows.iter_mut() {
        let mut dropped: Vec<String> = vec![];
        for at in [SIZE, FINAL, MY, FINAL_MY] {
            let value = cell(row, at);
            let colourless = without_colour(&value);
            if value.is_empty() || colourless == value {
                continue;
            }
            let usable = if at == SIZE || at == FINAL {
                parse_and_clean(&colourless).is_some()
            } else {
                colourless.chars().any(char::is_alphabetic)
            };
            if !usable {
                continue;
            }
            dropped.extend(value.split('-').filter(|t| is_colour(t)).map(str::to_string));
            row[at] = s(&colourless);
        }
        if !dropped.is_empty() && cell(row, COLOR).is_empty() {
            let mut seen = Seen::default();
            dropped.iter().for_each(|d| seen.add(d));
            row[COLOR] = s(&seen.0.iter().map(|t| title_case(t)).collect::<Vec<_>>().join(" "));
        }
        let size = cell(row, SIZE);
        if size.is_empty() {
            continue;
        }
        if let Some(p) = parse_and_clean(&size)
            && cell(row, MY) != p.my_sku
        {
            row[MY] = s(&p.my_sku);
        }
    }
}

/// `fill_portal_listing_date`: the day each FINAL SKU (else FINAL MY SKU) first went live on Myntra, on every row.
pub fn fill_portal_listing_date(rows: &mut [Row], ids: &PortalIds) {
    let (mut by_final, mut by_family): (HashMap<String, NaiveDateTime>, HashMap<String, NaiveDateTime>) =
        Default::default();
    let keep = |t: &mut HashMap<String, NaiveDateTime>, k: String, d: NaiveDateTime| {
        if !k.is_empty() {
            let e = t.entry(k).or_insert(d);
            if d < *e {
                *e = d;
            }
        }
    };
    for row in rows.iter() {
        if !channel_label(&row[CHANNEL]).starts_with("MYNTRA") {
            continue;
        }
        if let Some(d) = ids.myntra_listed_by_sku_id.get(&cell(row, LISTING)) {
            keep(&mut by_final, cell(row, FINAL).to_uppercase(), *d);
            keep(&mut by_family, cell(row, FINAL_MY).to_uppercase(), *d);
        }
    }
    for row in rows.iter_mut() {
        let d = by_final
            .get(&cell(row, FINAL).to_uppercase())
            .or_else(|| by_family.get(&cell(row, FINAL_MY).to_uppercase()));
        if let Some(d) = d {
            row[PORTAL_DATE] = dt_value(d);
        }
    }
}

/// `fill_derived_columns`: the portal id columns and COLOR where blank (AJIO JIOCODE and MYNTRA SKU CODE always
/// from the files when they give one).
pub fn fill_derived_columns(rows: &mut [Row], dir: &Path, colors: &ColorIndex) -> Result<()> {
    let ids = PortalIds::new(dir)?;
    fill_portal_listing_date(rows, &ids);
    for row in rows.iter_mut() {
        let channel = channel_label(&row[CHANNEL]);
        let mut values: Option<[String; 8]> = None;
        for off in 0..8 {
            let current = cell(row, IDS + off);
            if !current.is_empty() && !AUTHORITATIVE.contains(&off) {
                continue;
            }
            let v = values.get_or_insert_with(|| {
                ids.for_row(&channel, &cell(row, SELLER), &cell(row, LISTING), &cell(row, SIZE))
            });
            if !v[off].is_empty() {
                row[IDS + off] = s(&v[off]);
            }
        }
        if cell(row, COLOR).is_empty() {
            let jio = if channel.starts_with("AJIO") {
                cell(row, LISTING)
            } else {
                String::new()
            };
            let color = colors.for_row(&cell(row, SIZE), &cell(row, MY), &cell(row, IDS), &jio);
            if !color.is_empty() {
                row[COLOR] = s(&color);
            }
        }
    }
    Ok(())
}

/// `listing_id_value`: an all-digit listing id as a number (up to 15 digits, no leading zero), else its text.
pub fn listing_id_value(v: &Value) -> Value {
    let raw = text(v);
    if raw.is_empty() {
        return Value::Null;
    }
    let digits = raw.chars().all(|c| c.is_ascii_digit());
    if digits && raw.len() <= 15 && !(raw.len() > 1 && raw.starts_with('0')) {
        return raw.parse::<i64>().map_or(s(&raw), |i| json!(i));
    }
    s(&raw)
}

/// portal_files.py `brand_name`: a brand as MASTER DATA spells it.
pub fn brand_name(v: &str) -> String {
    let raw = v.trim().replace('-', " ");
    let low = canonical_brand(&raw.to_lowercase());
    if low == canonical_brand(&raw.to_uppercase()) {
        low
    } else {
        title_case(&raw)
    }
}

/// portal_files.py `ajio_brands`: JioCode -> brand of the AJIO-INV-/AJIO-LISTING- file that has it (one brand only).
pub fn ajio_brands(dir: &Path) -> Result<HashMap<String, String>> {
    let mut found: HashMap<String, Seen> = HashMap::new();
    for path in crate::master_files::files_by_name(dir)? {
        let name = name_of(&path);
        if !name.starts_with("AJIO-") || !name.ends_with(".xlsx") {
            continue;
        }
        let up = name.to_uppercase();
        let Some(prefix) = ["AJIO-INV-", "AJIO-LISTING-"].into_iter().find(|p| up.starts_with(p)) else {
            continue;
        };
        let stem = &name[..name.len() - ".xlsx".len()];
        let brand = brand_name(&stem[prefix.len()..]);
        let mut book = Book::open(&path)?;
        if !book.names.iter().any(|n| n == AJIO_SHEET) {
            continue;
        }
        for row in book.grid(AJIO_SHEET, Mode::Xlsx)?.iter().skip(2) {
            let code = row.first().map(text).unwrap_or_default();
            if !code.is_empty() {
                found.entry(code).or_default().add(&brand);
            }
        }
    }
    Ok(found
        .into_iter()
        .filter(|(_, b)| b.0.len() == 1)
        .map(|(k, b)| (k, b.0[0].clone()))
        .collect())
}

/// portal_files.py `set_ajio_brands`: Brand of every AJIO row from its brand file; how many changed.
pub fn set_ajio_brands(rows: &mut [Row], brands: &HashMap<String, String>) -> usize {
    let mut changed = 0;
    for row in rows.iter_mut() {
        if !channel_label(&row[CHANNEL]).starts_with("AJIO") {
            continue;
        }
        if let Some(b) = brands.get(&cell(row, LISTING))
            && !b.is_empty()
            && row[BRAND] != s(b)
        {
            row[BRAND] = s(b);
            changed += 1;
        }
    }
    changed
}

/// What `update` made: the rows, their REMARKs, the combined portal table and the counts.
#[derive(Debug, Serialize)]
pub struct Update {
    pub rows: Vec<Row>,
    pub remarks: Vec<String>,
    pub combined: Vec<Row>,
    pub counts: Value,
}

fn listing_of(i: &Input) -> Listing {
    Listing {
        channel_sku: s(&i.1),
        listing_id: s(&i.2),
        channel: s(&i.3),
    }
}

/// pipeline.py `update`: the tool's run step for step, plus the owner's rules.
pub fn update(
    mut existing: Vec<Row>,
    inputs: &Path,
    supporting: &Path,
    disabled: &HashSet<String>,
    unmanaged: &[Input],
) -> Result<Update> {
    for r in existing.iter_mut() {
        r.resize(WIDTH, Value::Null);
    }
    drop_approved_prefixes(&mut existing);
    let finals = FinalSkus::new(&supporting.join("Final Sku Sheet.xlsx"))?;
    let (mapped, oms) = resolve_listings(inputs)?;
    let (new_rows, parked) = build_master_rows(&mapped, &existing, &finals);
    let found = new_rows.len() + parked.len();
    let keep = |rows: Vec<Row>| -> Vec<Row> {
        rows.into_iter()
            .filter(|r| !disabled.contains(&channel_label(&r[CHANNEL])))
            .collect()
    };
    let (new_rows, parked) = (keep(new_rows), keep(parked));
    let skipped = found - new_rows.len() - parked.len();
    let colors = ColorIndex::new(inputs)?;
    refresh_mapped_columns(&mut existing, &mapped);
    let existing_n = existing.len();
    let (new_n, parked_n) = (new_rows.len(), parked.len());
    let mut rows = existing;
    rows.extend(new_rows);
    rows.extend(parked.into_iter().map(|mut r| {
        r.resize(WIDTH, Value::Null);
        r
    }));
    sync_product_reference(&mut rows, &oms);
    let from_oms = fill_from_omsguru(&mut rows);
    enforce_sku_rules(&mut rows);
    let families: HashSet<String> = finals.by_family.keys().cloned().collect();
    same_style(&mut rows, &families);
    apply_final_skus(&mut rows, &finals);
    apply_supporting_sheets(
        &mut rows,
        &supporting.join("Fabric Code.xlsx"),
        &supporting.join("Launch Dates.xlsx"),
    )?;
    let (design_filled, two_designs) = same_design(&mut rows);
    fill_derived_columns(&mut rows, inputs, &colors)?;
    let ajio = set_ajio_brands(&mut rows, &ajio_brands(inputs)?);
    let combined = combined_portal_rows(inputs, &colors)?;
    let oms_listings: Vec<Listing> = oms.iter().map(listing_of).collect();
    let unmanaged_listings: Vec<Listing> = unmanaged.iter().map(listing_of).collect();
    let remarks: Vec<String> = remarks_of(&rows, &oms_listings, &combined, disabled, &unmanaged_listings)
        .into_iter()
        .map(str::to_string)
        .collect();
    for row in rows.iter_mut() {
        row[LISTING] = listing_id_value(&row[LISTING]);
    }
    let count = |w: &str| remarks.iter().filter(|r| *r == w).count();
    let prefixes: serde_json::Map<String, Value> = new_prefixes(&rows)
        .into_iter()
        .map(|(p, n, sku)| (p, json!([n, sku])))
        .collect();
    let counts = json!({
        "listings": rows.len(), "existing": existing_n, "new": new_n, "parked": parked_n,
        "unmapped": count("UNMAPPED"), "unmanaged": count("UNMANAGED"), "inactive": count("INACTIVE"),
        "skipped": skipped, "ajio_brands": ajio, "prefixes": prefixes, "from_oms": from_oms,
        "design_filled": design_filled, "two_designs": two_designs, "oms": oms.len(), "combined": combined.len(),
    });
    Ok(Update {
        rows,
        remarks,
        combined,
        counts,
    })
}
