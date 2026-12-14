//! The master sheet tool's mapping (`master_sheet/legacy.py`): a portal file row as a portal record (Myntra,
//! Amazon and Nykaa listings), the brand evidence those rows give (build_brand_indexes), and the run over
//! OMSGuru's listings: map_input (the seller SKU itself, else a unique portal record), postprocess_results
//! (reference only, parent family, OOS) and map_result_brands (exact key, SKU family, prefix, cross-match).
//!
//! Only the rules: finding and reading the files (csv, xls, xlsx) and writing the workbook stay Python's; the
//! Flipkart, Meesho, AJIO and Snapdeal loaders are not ported. Tested against the Python run on made-up portal
//! files (no run of its own yet).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::master_sku::{
    Parsed, canonical_brand, input_portal, is_size, normalize_text, parent_family_base, parse_and_clean,
    parse_variant_before_parent, prefix_brand, raw_family, title_or_prefix_brand,
};

/// A row of a portal file, its headers as the loader reads them.
pub type FileRow = HashMap<String, String>;
/// legacy.py's Counter of brands, in the order first seen.
pub type Counter = Vec<(String, usize)>;
pub type Stats = BTreeMap<String, usize>;

fn bump(c: &mut Counter, k: &str, n: usize) {
    match c.iter_mut().find(|(b, _)| b == k) {
        Some(e) => e.1 += n,
        None => c.push((k.to_string(), n)),
    }
}

fn stat(s: &mut Stats, k: String) {
    *s.entry(k).or_default() += 1;
}

#[derive(Clone, Debug, Default)]
pub struct Record {
    pub portal: String,
    pub listing_id: String,
    pub channel_sku: String,
    pub seller_sku: String,
    pub source_file: String,
    pub source_row: usize,
    pub candidate_raw: String,
    pub candidate_source: String,
    pub my_sku: String,
    pub size_sku: String,
    pub status: String,
    pub keys: Vec<(String, String)>,
}

fn first_candidate(options: &[(String, String)]) -> (String, String, Option<Parsed>) {
    options
        .iter()
        .find_map(|(source, raw)| parse_and_clean(raw).map(|p| (raw.clone(), source.clone(), Some(p))))
        .unwrap_or_default()
}

fn unique_keys(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (kind, raw) in pairs {
        let key = normalize_text(raw);
        if is_size(&key) || ["FREE-SIZE", "PARENT", "SKU"].contains(&key.as_str()) || key.is_empty() {
            continue;
        }
        let pair = (kind.clone(), key);
        if !out.contains(&pair) {
            out.push(pair);
        }
    }
    out
}

pub fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

/// `make_record`: the portal record of one file row.
pub fn make_record(
    portal: &str,
    file: &str,
    source_row: usize,
    candidates: &[(String, String)],
    key_pairs: &[(String, String)],
) -> Record {
    let (raw, source, parsed) = first_candidate(candidates);
    let mut all = key_pairs.to_vec();
    if let Some(p) = &parsed {
        all.push(("CLEAN_SIZE_SKU".into(), p.normalized.clone()));
    }
    Record {
        portal: portal.into(),
        source_file: file.into(),
        source_row,
        candidate_raw: raw.trim().to_string(),
        candidate_source: source,
        my_sku: parsed.as_ref().map(|p| p.my_sku.clone()).unwrap_or_default(),
        size_sku: parsed.as_ref().map(|p| p.normalized.clone()).unwrap_or_default(),
        status: if parsed.is_some() { "USABLE" } else { "NO_USABLE_SKU" }.into(),
        keys: unique_keys(&all),
        ..Record::default()
    }
}

/// The record with the row's listing id, channel SKU and seller SKU (make_record's own fields).
pub fn with_ids(mut r: Record, listing: &str, channel: &str, seller: &str) -> Record {
    (r.listing_id, r.channel_sku, r.seller_sku) = (listing.trim().into(), channel.trim().into(), seller.trim().into());
    r
}

pub fn get<'a>(row: &'a FileRow, k: &str) -> &'a str {
    row.get(k).map_or("", |s| s.as_str())
}

/// The loader's form of a row: headers folded to lower case, values trimmed.
pub fn folded(row: &FileRow) -> FileRow {
    row.iter()
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .collect()
}

/// `load_myntra_csv`'s record of one (folded) row.
pub fn myntra_record(row: &FileRow, file: &str, source_row: usize) -> Record {
    let (seller, size, van) = (get(row, "seller sku code"), get(row, "size"), get(row, "van"));
    let van_size = if !van.is_empty() && !size.is_empty() {
        format!("{van}-{size}")
    } else {
        String::new()
    };
    let van_key = if parse_and_clean(van).is_some() { van } else { "" };
    let r = make_record(
        "MYNTRA",
        file,
        source_row,
        &pairs(&[("seller sku code", seller), ("van", van), ("van + size", &van_size)]),
        &pairs(&[
            ("SELLER_SKU", seller),
            ("SKU_ID", get(row, "sku id")),
            ("SKU_CODE", get(row, "sku code")),
            ("VAN", van_key),
        ]),
    );
    with_ids(r, get(row, "sku id"), get(row, "sku code"), seller)
}

static PARENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^()]*)\)").expect("regex"));

/// `load_amazon_txt`'s record of one (folded) row: the seller SKU, else a code in the title's brackets.
pub fn amazon_record(row: &FileRow, file: &str, source_row: usize) -> Record {
    let (seller, title) = (get(row, "seller-sku"), get(row, "item-name"));
    let mut candidates = pairs(&[("seller-sku", seller)]);
    for (i, c) in PARENS.captures_iter(title).enumerate() {
        candidates.push((format!("item-name parentheses {}", i + 1), c[1].to_string()));
    }
    let asin = if get(row, "asin1").is_empty() {
        get(row, "product-id")
    } else {
        get(row, "asin1")
    };
    let r = make_record(
        "AMAZON",
        file,
        source_row,
        &candidates,
        &pairs(&[
            ("LISTING_ID", get(row, "listing-id")),
            ("SELLER_SKU", seller),
            ("ASIN", get(row, "asin1")),
            ("PRODUCT_ID", get(row, "product-id")),
        ]),
    );
    with_ids(r, get(row, "listing-id"), asin, seller)
}

/// `load_nykaa_csv`'s record of one (folded) row.
pub fn nykaa_record(row: &FileRow, file: &str, source_row: usize) -> Record {
    let (listing, seller) = (get(row, "nykaa sku code"), get(row, "vendor sku code"));
    let r = make_record(
        "NYKAA",
        file,
        source_row,
        &pairs(&[("Vendor SKU Code", seller)]),
        &pairs(&[("LISTING_ID", listing), ("SELLER_SKU", seller)]),
    );
    with_ids(r, listing, listing, seller)
}

/// `build_brand_indexes`: brands by (portal, key), by (portal, SKU family), and the files that said so.
#[derive(Default)]
pub struct BrandIndex {
    pub exact: HashMap<(String, String), Counter>,
    pub family: HashMap<(String, String), Counter>,
    pub sources: HashMap<(String, String, String), BTreeSet<String>>,
}

impl BrandIndex {
    pub fn add(&mut self, portal: &str, brand: &str, keys: &[&str], raw: &[&str], source: &str) {
        let brand = canonical_brand(brand);
        if brand.is_empty() {
            return;
        }
        for v in keys {
            let key = normalize_text(v);
            if !key.is_empty() && !is_size(&key) && !["PARENT", "SKU", "OOS", "OUT-OF-STOCK"].contains(&key.as_str()) {
                bump(self.exact.entry((portal.into(), key.clone())).or_default(), &brand, 1);
                self.sources
                    .entry((portal.into(), key, brand.clone()))
                    .or_default()
                    .insert(source.into());
            }
        }
        for v in raw {
            let key = raw_family(v);
            if !key.is_empty() {
                bump(self.family.entry((portal.into(), key)).or_default(), &brand, 1);
            }
        }
    }

    /// A Myntra listings row as read (headers as written).
    pub fn myntra(&mut self, row: &FileRow, file: &str) {
        let brand = canonical_brand(get(row, "brand"));
        let (seller, van, size) = (get(row, "seller sku code"), get(row, "van"), get(row, "size"));
        let van_size = format!("{van}-{size}");
        self.add(
            "MYNTRA",
            &brand,
            &[seller, get(row, "sku id"), get(row, "sku code"), van, &van_size],
            &[seller, &van_size],
            &format!("{file}: brand field"),
        );
    }

    /// An Amazon listings row as read: the brand from the title, else the SKU prefix.
    pub fn amazon(&mut self, row: &FileRow, file: &str) {
        let seller = get(row, "seller-sku");
        let (brand, kind) = title_or_prefix_brand(get(row, "item-name"), seller, "AMAZON");
        self.add(
            "AMAZON",
            brand,
            &[
                get(row, "listing-id"),
                seller,
                get(row, "asin1"),
                get(row, "product-id"),
            ],
            &[seller],
            &format!("{file}: {kind}"),
        );
    }

    /// A Nykaa inventory row as read (its own headers, case as written).
    pub fn nykaa(&mut self, row: &FileRow, file: &str) {
        let (listing, seller) = (get(row, "Nykaa SKU Code"), get(row, "Vendor SKU Code"));
        self.add(
            "NYKAA",
            prefix_brand(seller, "NYKAA"),
            &[listing, seller],
            &[seller],
            &format!("{file}: portal SKU prefix"),
        );
    }
}

type KeyIndex = HashMap<(String, String), Vec<usize>>;

/// `build_index`: record numbers by (portal, key), the usable ones and all.
pub fn build_index(records: &[Record]) -> (KeyIndex, KeyIndex) {
    let (mut usable, mut every) = (KeyIndex::new(), KeyIndex::new());
    for (i, r) in records.iter().enumerate() {
        for (_, key) in &r.keys {
            every.entry((r.portal.clone(), key.clone())).or_default().push(i);
            if r.status == "USABLE" {
                usable.entry((r.portal.clone(), key.clone())).or_default().push(i);
            }
        }
    }
    (usable, every)
}

fn reference_check(reference: &str, size_sku: &str) -> String {
    match parse_and_clean(reference) {
        None => "NO USABLE REFERENCE",
        Some(p) if p.normalized == size_sku => "MATCH",
        Some(_) => "DIFFERS",
    }
    .into()
}

fn source_priority(source: &str) -> u8 {
    let s = source.to_lowercase();
    if ["seller sku code", "seller sku", "seller-sku", "seller sku id"].contains(&s.as_str()) {
        0
    } else if s == "van" {
        1
    } else if s.contains("item-name") {
        2
    } else {
        3
    }
}

fn problem_reason(a: &str, b: &str, had_hit: bool) -> String {
    let combined = format!("{} {}", normalize_text(a), normalize_text(b));
    let ids = format!("{a}_{b}");
    let ids = ids.trim_matches('_');
    if combined.contains("PARENT") {
        "Parent/non-variant listing; no usable size SKU"
    } else if had_hit {
        "Portal record matched, but portal row has no usable product SKU"
    } else if !ids.is_empty()
        && ids
            .chars()
            .all(|c| c.is_numeric() || c.is_whitespace() || c == '_' || c == '-')
    {
        "Only numeric/listing identifiers found; no matching portal reference"
    } else {
        "No usable sized SKU in source columns and no unique portal reference match"
    }
    .into()
}

/// legacy.py MasterResult.
#[derive(Clone, Debug, Default, Serialize)]
pub struct MasterResult {
    pub original_row: usize,
    pub channel_sku: String,
    pub listing_id: String,
    pub channel: String,
    pub product_reference: String,
    pub brand: String,
    pub brand_source: String,
    pub brand_note: String,
    pub my_sku: String,
    pub size_sku: String,
    pub mapping_source: String,
    pub portal: String,
    pub reference_files: String,
    pub match_key: String,
    pub match_field: String,
    pub status: String,
    pub reference_check: String,
    pub problem_reason: String,
    pub conflict_candidates: String,
    pub available_size_skus: String,
}

/// One of OMSGuru's listings: (row, channel SKU, listing id, channel, product reference).
pub type Input = (usize, String, String, String, String);

fn dedupe(v: &[usize]) -> Vec<usize> {
    let mut seen = HashSet::new();
    v.iter().copied().filter(|i| seen.insert(*i)).collect()
}

fn files(records: &[Record], ids: &[usize]) -> String {
    ids.iter()
        .map(|&i| records[i].source_file.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("; ")
}

/// `map_input`: (results, stats, recoveries by channel, row numbers of the conflicts).
pub fn map_input(
    inputs: &[Input],
    records: &[Record],
    usable: &KeyIndex,
    every: &KeyIndex,
) -> (Vec<MasterResult>, Stats, Stats, Vec<usize>) {
    let (mut results, mut stats, mut recoveries, mut conflicts) = (vec![], Stats::new(), Stats::new(), vec![]);
    for (row, a, b, channel, reference) in inputs {
        let mut r = MasterResult {
            original_row: *row,
            channel_sku: a.clone(),
            listing_id: b.clone(),
            channel: channel.clone(),
            product_reference: reference.clone(),
            ..Default::default()
        };
        let clean_a = parse_and_clean(a);
        let direct_a = clean_a.clone().or_else(|| parse_variant_before_parent(a));
        let clean_b = parse_and_clean(b);
        let direct_b = clean_b.clone().or_else(|| parse_variant_before_parent(b));
        if let Some(d) = direct_a.as_ref().or(direct_b.as_ref()) {
            r.my_sku = d.my_sku.clone();
            r.size_sku = d.normalized.clone();
            r.mapping_source = if direct_a.is_some() {
                if clean_a.is_none() {
                    "Channel Listing SKU Code (Parent suffix removed)"
                } else {
                    "Channel Listing SKU Code"
                }
            } else if clean_b.is_none() {
                "Channel Listing Id (Parent suffix removed)"
            } else {
                "Channel Listing Id"
            }
            .into();
            r.status = "MAPPED".into();
            r.reference_check = reference_check(reference, &d.normalized);
            stat(&mut stats, "direct_mapped".into());
            stat(&mut stats, format!("reference:{}", r.reference_check));
            results.push(r);
            continue;
        }
        let portal = input_portal(channel).to_string();
        r.portal = portal.clone();
        let keys = [normalize_text(a), normalize_text(b)];
        let (mut matched, mut all) = (vec![], vec![]);
        for key in &keys {
            if key.is_empty() || portal.is_empty() {
                continue;
            }
            let k = (portal.clone(), key.clone());
            matched.extend(usable.get(&k).cloned().unwrap_or_default());
            all.extend(every.get(&k).cloned().unwrap_or_default());
        }
        let mut matched = dedupe(&matched);
        let all = dedupe(&all);
        if let Some(best) = matched
            .iter()
            .map(|&i| source_priority(&records[i].candidate_source))
            .min()
        {
            matched.retain(|&i| source_priority(&records[i].candidate_source) == best);
        }
        let mut by_candidate: Vec<(String, Vec<usize>)> = vec![];
        for &i in &matched {
            let sku = &records[i].size_sku;
            match by_candidate.iter_mut().find(|(s, _)| s == sku) {
                Some(e) => e.1.push(i),
                None => by_candidate.push((sku.clone(), vec![i])),
            }
        }
        let match_key = |ids: &[usize]| -> String {
            keys.iter()
                .find(|k| {
                    !k.is_empty()
                        && usable
                            .get(&(portal.clone(), (*k).clone()))
                            .is_some_and(|hits| hits.iter().any(|h| ids.contains(h)))
                })
                .cloned()
                .unwrap_or_default()
        };
        if by_candidate.len() == 1 {
            let (size_sku, ids) = &by_candidate[0];
            let record = &records[ids[0]];
            r.my_sku = record.my_sku.clone();
            r.size_sku = size_sku.clone();
            r.mapping_source = "Portal Reference".into();
            r.reference_files = files(records, ids);
            r.match_key = match_key(ids);
            r.match_field = record.candidate_source.clone();
            r.status = "MAPPED".into();
            r.reference_check = reference_check(reference, size_sku);
            stat(&mut stats, "portal_mapped".into());
            stat(&mut stats, format!("portal_mapped:{portal}"));
            stat(&mut stats, format!("reference:{}", r.reference_check));
            stat(&mut recoveries, channel.clone());
        } else if by_candidate.len() > 1 {
            r.mapping_source = "Portal Reference".into();
            r.reference_files = files(records, &matched);
            r.match_key = match_key(&matched);
            r.status = "CONFLICT".into();
            r.problem_reason = "Portal key maps to multiple different size SKUs".into();
            let mut skus: Vec<&str> = by_candidate.iter().map(|(s, _)| s.as_str()).collect();
            skus.sort();
            r.conflict_candidates = skus.join("; ");
            stat(&mut stats, "conflict".into());
            conflicts.push(r.original_row);
        } else {
            r.status = "UNRESOLVED".into();
            r.problem_reason = problem_reason(a, b, !all.is_empty());
            r.reference_files = files(records, &all);
            stat(&mut stats, "unresolved".into());
            stat(
                &mut stats,
                format!(
                    "unresolved:{}",
                    if portal.is_empty() { "NO_PORTAL_FILE" } else { &portal }
                ),
            );
        }
        results.push(r);
    }
    (results, stats, recoveries, conflicts)
}

/// `postprocess_results`: what a row the tool could not map is (reference only, a parent family, OOS); (stats,
/// recoveries by channel).
pub fn postprocess_results(results: &mut [MasterResult]) -> (Stats, Stats) {
    let mut family_sizes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in results.iter() {
        if r.status == "MAPPED" && !r.size_sku.is_empty() {
            family_sizes
                .entry(r.my_sku.clone())
                .or_default()
                .insert(r.size_sku.clone());
        }
    }
    for r in results.iter_mut() {
        if r.status == "MAPPED" {
            continue;
        }
        if parse_and_clean(&r.product_reference).is_some() {
            r.status = "REFERENCE ONLY - NO SOURCE EVIDENCE".into();
            r.mapping_source = "Reference only (not used as output)".into();
            r.reference_check = "REFERENCE ONLY".into();
            r.problem_reason = "Valid reference exists, but no source/portal SKU evidence was found".into();
            r.conflict_candidates.clear();
            continue;
        }
        let combined = format!("{} {}", normalize_text(&r.channel_sku), normalize_text(&r.listing_id));
        if combined.contains("PARENT") {
            let mut base = parent_family_base(&r.channel_sku);
            if base.is_empty() {
                base = parent_family_base(&r.listing_id);
            }
            let mut variants: Vec<String> = family_sizes
                .get(&base)
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            if !base.is_empty() && variants.is_empty() {
                let prefix = format!("{base}-");
                let below: Vec<&String> = family_sizes.keys().filter(|f| f.starts_with(&prefix)).collect();
                if below.len() == 1 {
                    base = below[0].clone();
                    variants = family_sizes[&base].iter().cloned().collect();
                }
            }
            r.my_sku = base.clone();
            r.size_sku.clear();
            r.mapping_source = "Input Size Family".into();
            r.portal = "INPUT".into();
            r.reference_files = "Existing size variants in input".into();
            r.match_key = base;
            r.match_field = "Parent listing linked to source-derived size family".into();
            r.status = "PARENT FAMILY (NO SINGLE SIZE)".into();
            r.reference_check = "NO USABLE REFERENCE".into();
            r.available_size_skus = variants.join("; ");
            r.problem_reason.clear();
            r.conflict_candidates.clear();
            continue;
        }
        r.status = "OOS / NO SKU EVIDENCE".into();
        r.mapping_source = "Excluded OOS / source has no SKU".into();
        r.reference_check = "NO USABLE REFERENCE".into();
        r.problem_reason = "No sized SKU exists in allowed input/portal source fields".into();
        r.conflict_candidates.clear();
    }
    let (mut stats, mut recoveries) = (Stats::new(), Stats::new());
    for r in results.iter() {
        stat(&mut stats, format!("status:{}", r.status));
        stat(&mut stats, format!("source:{}", r.mapping_source));
        if !r.reference_check.is_empty() {
            stat(&mut stats, format!("reference:{}", r.reference_check));
        }
        if r.mapping_source.starts_with("Channel Listing") {
            stat(&mut stats, "direct_mapped".into());
        } else if r.mapping_source.starts_with("Portal Reference") && r.status == "MAPPED" {
            stat(&mut stats, "portal_mapped".into());
            stat(&mut recoveries, r.channel.clone());
        }
        if r.status == "MAPPED" {
            stat(&mut stats, "mapped_total".into());
        }
    }
    (stats, recoveries)
}

fn choose(c: &Counter, fallback: &str) -> (String, String) {
    if c.is_empty() {
        return (String::new(), String::new());
    }
    if c.len() == 1 {
        return (c[0].0.clone(), "UNIQUE".into());
    }
    if !fallback.is_empty() && c.iter().any(|(b, _)| b == fallback) {
        return (fallback.into(), "PREFIX_RESOLVED".into());
    }
    let mut most = c.clone();
    most.sort_by_key(|b| std::cmp::Reverse(b.1));
    if most[0].1 >= most[1].1 * 3 {
        return (most[0].0.clone(), "STRONG_MAJORITY".into());
    }
    let mut names: Vec<&str> = c.iter().map(|(b, _)| b.as_str()).collect();
    names.sort();
    (String::new(), names.join("; "))
}

fn unique_nonempty(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for k in keys {
        if !k.is_empty() && !out.contains(k) {
            out.push(k.clone());
        }
    }
    out
}

/// `map_result_brands`: each row's brand from the portal files' evidence, then from rows that agree; the stats.
pub fn map_result_brands(results: &mut [MasterResult], index: &BrandIndex) -> Stats {
    for r in results.iter_mut() {
        let portal = input_portal(&r.channel).to_string();
        let mut fallback = prefix_brand(&r.channel_sku, &r.channel);
        if fallback.is_empty() {
            fallback = prefix_brand(&r.listing_id, &r.channel);
        }
        let keys = unique_nonempty(&[
            normalize_text(&r.channel_sku),
            normalize_text(&r.listing_id),
            normalize_text(&r.match_key),
        ]);
        let mut exact = Counter::new();
        for k in &keys {
            for (b, n) in index.exact.get(&(portal.clone(), k.clone())).into_iter().flatten() {
                bump(&mut exact, b, *n);
            }
        }
        let (brand, decision) = choose(&exact, fallback);
        if !brand.is_empty() {
            let mut names = BTreeSet::new();
            for k in &keys {
                if let Some(s) = index.sources.get(&(portal.clone(), k.clone(), brand.clone())) {
                    names.extend(s.iter().cloned());
                }
            }
            r.brand = brand;
            r.brand_source = "Portal exact key".into();
            r.brand_note = names.into_iter().collect::<Vec<_>>().join("; ");
            if decision != "UNIQUE" {
                r.brand_note = if r.brand_note.is_empty() {
                    decision
                } else {
                    format!("{}; {decision}", r.brand_note)
                };
            }
            continue;
        }
        let mut family = Counter::new();
        for v in [&r.channel_sku, &r.listing_id] {
            let k = raw_family(v);
            if !k.is_empty() {
                for (b, n) in index.family.get(&(portal.clone(), k)).into_iter().flatten() {
                    bump(&mut family, b, *n);
                }
            }
        }
        let (family_brand, family_decision) = choose(&family, fallback);
        if !family_brand.is_empty() {
            r.brand = family_brand;
            r.brand_source = "Portal prefixed SKU family".into();
            r.brand_note = family_decision;
        } else if !fallback.is_empty() {
            r.brand = fallback.into();
            r.brand_source = "Channel SKU prefix rule".into();
            r.brand_note = "No exact portal brand key; used channel-aware prefix".into();
        } else if !exact.is_empty() || !family.is_empty() {
            r.brand.clear();
            r.brand_source = "AMBIGUOUS".into();
            let all: BTreeSet<&str> = exact.iter().chain(family.iter()).map(|(b, _)| b.as_str()).collect();
            r.brand_note = format!(
                "Multiple brand candidates: {}",
                all.into_iter().collect::<Vec<_>>().join("; ")
            );
        } else {
            r.brand.clear();
            r.brand_source = "NO BRAND EVIDENCE".into();
            r.brand_note = "No brand field/title/prefixed SKU evidence in allowed sources".into();
        }
    }
    type Brands = HashMap<(String, String), BTreeSet<String>>;
    let (mut ch_size, mut ch_family, mut po_size, mut po_family) =
        (Brands::new(), Brands::new(), Brands::new(), Brands::new());
    let group = |r: &MasterResult| {
        let channel = r.channel.trim().to_uppercase();
        let p = input_portal(&r.channel);
        (channel.clone(), if p.is_empty() { channel } else { p.to_string() })
    };
    for r in results.iter() {
        let (channel, portal) = group(r);
        if !r.brand.is_empty() && !r.size_sku.is_empty() {
            ch_size
                .entry((channel.clone(), r.size_sku.clone()))
                .or_default()
                .insert(r.brand.clone());
            po_size
                .entry((portal.clone(), r.size_sku.clone()))
                .or_default()
                .insert(r.brand.clone());
        }
        if !r.brand.is_empty() && !r.my_sku.is_empty() {
            ch_family
                .entry((channel, r.my_sku.clone()))
                .or_default()
                .insert(r.brand.clone());
            po_family
                .entry((portal, r.my_sku.clone()))
                .or_default()
                .insert(r.brand.clone());
        }
    }
    let one = |m: &Brands, k: (String, String)| -> Option<String> {
        m.get(&k)
            .filter(|s| s.len() == 1)
            .and_then(|s| s.iter().next().cloned())
    };
    for r in results.iter_mut() {
        if !r.brand.is_empty() {
            continue;
        }
        let (channel, portal) = group(r);
        let (size, my) = (r.size_sku.clone(), r.my_sku.clone());
        let pick = if let (false, Some(b)) = (size.is_empty(), one(&ch_size, (channel.clone(), size.clone()))) {
            Some((
                b,
                "Input channel SIZE SKU brand cross-match",
                "Unique brand on another source-derived row with the same channel and SIZE SKU",
            ))
        } else if let (false, Some(b)) = (my.is_empty(), one(&ch_family, (channel, my.clone()))) {
            Some((
                b,
                "Input channel MY SKU brand family",
                "Unique brand across source-derived variants in the same channel and MY SKU family",
            ))
        } else if let (false, Some(b)) = (size.is_empty(), one(&po_size, (portal.clone(), size))) {
            Some((
                b,
                "Portal group SIZE SKU brand cross-match",
                "Unique brand on another source-derived row in the same portal group and SIZE SKU",
            ))
        } else if let (false, Some(b)) = (my.is_empty(), one(&po_family, (portal, my))) {
            Some((
                b,
                "Portal group MY SKU brand family",
                "Unique brand across source-derived variants in the same portal group and MY SKU family",
            ))
        } else {
            None
        };
        if let Some((b, source, note)) = pick {
            r.brand = b;
            r.brand_source = source.into();
            r.brand_note = note.into();
        }
    }
    let mut stats = Stats::new();
    for r in results.iter() {
        let state = if r.brand.is_empty() {
            r.brand_source.clone()
        } else {
            "MAPPED".into()
        };
        stat(&mut stats, format!("status:{state}"));
        stat(
            &mut stats,
            format!("brand:{}", if r.brand.is_empty() { "(blank)" } else { &r.brand }),
        );
        stat(&mut stats, format!("source:{}", r.brand_source));
        stat(&mut stats, format!("channel:{}:{state}", r.channel));
    }
    stats
}
