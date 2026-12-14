//! The master sheet's SKU rules (master_sheet/legacy.py, the owner's OMSGuru mapping tool, and pipeline.py's
//! `plain_style`): a seller SKU cleaned and split into MY SKU and size, brand prefixes and colour words dropped, the
//! family and parent of a listing, the AJIO style code, and the brand from a product title or SKU prefix.
//!
//! Only the rules: reading the portal files and OMSGuru's export and writing the workbook stay Python's. Tested
//! against the Python rules on made-up seller SKUs (no run of its own yet).
//!
//! One known gap: Python folds text with Unicode NFKC; this port folds only full-width ASCII and the odd spaces
//! (U+00A0, U+3000), which is what seller SKUs carry in practice.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// The tool's brand prefixes plus the ones the owner approved (pipeline.py APPROVED_PREFIXES, added on import).
pub const APPROVED_PREFIXES: [&str; 3] = ["FYR1", "MUR2", "FSH2"];
const PREFIXES: [&str; 35] = [
    "AAT", "AAY", "ANN", "BSD", "DB", "DBCC", "FAH", "FASH", "FH", "FSH", "FSHCC", "FWD", "FYR", "GTZ", "HN", "LA",
    "LEA", "LEIA", "LIA", "LIEA", "MF", "MR", "MTR", "MU", "MUR", "MURCC", "NEW", "NYK", "SER", "SERN", "SR", "FSH1",
    "FYR1", "MUR2", "FSH2",
];
pub const CONDITIONAL_PREFIXES: [&str; 2] = ["FS", "SY"];
const LETTER_SIZES: [&str; 19] = [
    "XXS", "XS", "S", "M", "L", "XL", "XXL", "XXXL", "2XS", "3XS", "2XL", "3XL", "4XL", "5XL", "6XL", "7XL", "8XL",
    "9XL", "10XL",
];
const COLOURS: [&str; 47] = [
    "AQUA",
    "BEIGE",
    "BLACK",
    "BLUE",
    "BRONZE",
    "BROWN",
    "BURGUNDY",
    "CHARCOAL",
    "CLEAR",
    "COFFEE",
    "CORAL",
    "CREAM",
    "FUCHSIA",
    "GOLD",
    "GREEN",
    "GREY",
    "INDIGO",
    "KHAKI",
    "LAVENDER",
    "LIME",
    "MAGENTA",
    "MAROON",
    "MAUVE",
    "MULTI",
    "MUSTARD",
    "NAVY",
    "NUDE",
    "OFF",
    "OFFWHITE",
    "OLIVE",
    "ORANGE",
    "PEACH",
    "PINK",
    "PURPLE",
    "RED",
    "ROYAL",
    "RUST",
    "SEA",
    "SILVER",
    "TAN",
    "TAUPE",
    "TEAL",
    "TURQUOISE",
    "VIOLET",
    "WHITE",
    "WINE",
    "YELLOW",
];
const INVALID_CORE: [&str; 5] = ["PARENT", "SKU", "OOS", "OUT", "STOCK"];
const TITLE_BRANDS: [(&str, &str); 16] = [
    ("routes by all about you", "Routes by All About You"),
    ("twenty dresses by nykaa fashion", "Twenty Dresses by Nykaa Fashion"),
    ("dressberry x fwd", "DressBerry X fwd"),
    ("masalli fashion", "Masalli Fashion"),
    ("all about you", "all about you"),
    ("here&now", "HERE&NOW"),
    ("metronaut", "METRONAUT"),
    ("dressberry", "DressBerry"),
    ("ann springs", "Ann Springs"),
    ("murcia", "Murcia"),
    ("baesd", "BAESD"),
    ("glitchez", "glitchez"),
    ("fashfun clothing", "Fashfun"),
    ("fashfun", "Fashfun"),
    ("serein", "Serein"),
    ("leia", "LEIA"),
];
const BRAND_ALIASES: [(&str, &str); 17] = [
    ("fashfun", "Fashfun"),
    ("fashfun clothing", "Fashfun"),
    ("serein", "Serein"),
    ("dressberry", "DressBerry"),
    ("dressberry x fwd", "DressBerry X fwd"),
    ("all about you", "all about you"),
    ("routes by all about you", "Routes by All About You"),
    ("murcia", "Murcia"),
    ("baesd", "BAESD"),
    ("glitchez", "glitchez"),
    ("here&now", "HERE&NOW"),
    ("metronaut", "METRONAUT"),
    ("masalli fashion", "Masalli Fashion"),
    ("leia", "LEIA"),
    ("ann springs", "Ann Springs"),
    ("shopsy", "Shopsy"),
    ("twenty dresses by nykaa fashion", "Twenty Dresses by Nykaa Fashion"),
];
/// pipeline.py SAME_STYLE: seller SKUs of one style written differently, approved by the owner.
const SAME_STYLE: [(&str, &str); 7] = [
    ("BT-2-LACE", "BT-2"),
    ("A-COORD-PA-1", "COORD-PA-1"),
    ("DRESS-WH-B", "DRESS-WH-B3"),
    ("LF-1", "FS-1"),
    ("AY-SS25-W-SH-SW5703-03B", "TOP-BA-A58"),
    ("AY-SS25-W-TO-5804-02-01B", "SHIRT-AA-A59"),
    ("SS24-W-TO-TQ4289-A", "TOP-BB-A57"),
];

fn re(p: &str) -> Regex {
    Regex::new(p).expect("master sheet pattern")
}

static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
static DASHES: LazyLock<Regex> = LazyLock::new(|| re(r"-+"));
static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[^a-z0-9&]+"));
static NEW_END: LazyLock<Regex> = LazyLock::new(|| re(r"-?NEW$"));
static SIZE_END: LazyLock<Regex> = LazyLock::new(|| re(r"-(?:XS|S|M|L|XL|XXL|[2-9]XL)$"));
static JUMP: LazyLock<Regex> = LazyLock::new(|| re(r"^JUMP-"));

pub fn is_prefix(t: &str) -> bool {
    PREFIXES.contains(&t)
}

fn is_numeric_size(t: &str) -> bool {
    t.parse::<u32>().is_ok_and(|n| (20..=60).contains(&n)) && t.len() == 2
}

pub fn is_size(t: &str) -> bool {
    LETTER_SIZES.contains(&t) || is_numeric_size(t)
}

pub fn is_colour(t: &str) -> bool {
    COLOURS.contains(&t)
}

/// Python's `str.isdigit` on the ASCII text these SKUs are made of.
fn digits(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

fn has_letter(t: &str) -> bool {
    t.chars().any(|c| c.is_ascii_uppercase())
}

/// legacy.py `text`: a cell as text (a whole float without ".0", None as "").
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => i.to_string(),
            (None, Some(f)) if f.fract() == 0.0 && f.abs() < 1e16 => format!("{}", f as i64),
            (None, Some(f)) => crate::shadow_kit::py_float(f),
            _ => n.to_string(),
        },
        Value::String(s) => s.trim().to_string(),
        // a day or time read from a workbook (master_files.rs): Python's str() of the datetime
        Value::Object(m) if m.contains_key("dt") => m["dt"].as_str().unwrap_or_default().to_string(),
        other => other.to_string(),
    }
}

/// The part of NFKC that seller SKUs meet: full-width ASCII and the odd spaces.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            0x00A0 | 0x3000 => ' ',
            _ => c,
        })
        .collect()
}

/// legacy.py `normalize_text`.
pub fn normalize_text(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return String::new();
    }
    let value = fold(value).to_uppercase().replace(['–', '—', '−', '_'], "-");
    let value = SPACES.replace_all(&value, "-").replace(['*', '$', '(', ')'], "");
    let value = value.trim_matches(|c| " .,:;|/\\".contains(c));
    DASHES.replace_all(value, "-").trim_matches('-').to_string()
}

fn normalize_size_suffix(mut tokens: Vec<String>) -> Vec<String> {
    let n = tokens.len();
    if n == 0 {
        return tokens;
    }
    let last2 = |t: &[String]| -> (String, String) {
        if t.len() >= 2 {
            (t[t.len() - 2].clone(), t[t.len() - 1].clone())
        } else {
            (String::new(), String::new())
        }
    };
    let alias = match tokens[n - 1].as_str() {
        "SMALL" => Some("S"),
        "MEDIUM" => Some("M"),
        "LARGE" => Some("L"),
        "XSMALL" => Some("XS"),
        "XLARGE" => Some("XL"),
        "XXLARGE" => Some("XXL"),
        _ => None,
    };
    let (a, b) = last2(&tokens);
    if let Some(s) = alias {
        tokens[n - 1] = s.into();
    } else if n >= 2 && (a == "X" || a == "EXTRA") && b == "SMALL" {
        tokens.truncate(n - 2);
        tokens.push("XS".into());
    } else if n >= 2 && (a == "X" || a == "EXTRA") && b == "LARGE" {
        tokens.truncate(n - 2);
        tokens.push("XL".into());
    } else if n >= 2 && a == "XX" && b == "LARGE" {
        tokens.truncate(n - 2);
        tokens.push("XXL".into());
    } else if tokens[n - 1] == "FREESIZE" {
        tokens.truncate(n - 1);
        tokens.push("FREE".into());
        tokens.push("SIZE".into());
    }
    let (a, b) = last2(&tokens);
    if tokens.len() >= 3 && !is_size(&b) && !(a == "FREE" && b == "SIZE") {
        let mut sizes = LETTER_SIZES.to_vec();
        sizes.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for size in sizes {
            if b.ends_with(size) && b.len() > size.len() {
                let stem = &b[..b.len() - size.len()];
                if has_letter(stem) && stem.chars().any(|c| c.is_ascii_digit()) {
                    let stem = stem.to_string();
                    tokens.pop();
                    tokens.push(stem);
                    tokens.push(size.into());
                    break;
                }
            }
        }
    }
    tokens
}

fn collapse(tokens: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tokens {
        if out.last().is_some_and(|l| l == t) && !digits(t) {
            continue;
        }
        out.push(t.clone());
    }
    out
}

/// legacy.py `ParsedSku`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub normalized: String,
    pub my_sku: String,
    pub size: String,
    pub removed: Vec<String>,
}

fn parse_tokens(tokens: &[String]) -> Option<Parsed> {
    let mut tokens = tokens.to_vec();
    let n = tokens.len();
    let (size, count) = if n >= 2 && tokens[n - 2] == "FREE" && tokens[n - 1] == "SIZE" {
        ("FREE-SIZE".to_string(), 2)
    } else if n >= 1 && is_size(&tokens[n - 1]) {
        (tokens[n - 1].clone(), 1)
    } else {
        return None;
    };
    let core = &tokens[..n - count];
    if n < 3 || core.is_empty() {
        return None;
    }
    if core.iter().any(|w| INVALID_CORE.contains(&w.as_str())) {
        return None;
    }
    if core.iter().all(|t| digits(t)) || !core.iter().any(|t| has_letter(t)) {
        return None;
    }
    let mut removed = Vec::new();
    if tokens.len() >= count + 2 && tokens[0] == "M" && is_prefix(&tokens[1]) {
        removed.push(tokens.remove(0));
    }
    while tokens.len() > count + 1 {
        let first = tokens[0].clone();
        if is_prefix(&first) {
            if tokens.len() > 1 && digits(&tokens[1]) {
                break;
            }
            removed.push(tokens.remove(0));
            continue;
        }
        if CONDITIONAL_PREFIXES.contains(&first.as_str()) && tokens.len() > 1 && tokens[1] != "1" {
            removed.push(tokens.remove(0));
            continue;
        }
        break;
    }
    let core = &tokens[..tokens.len() - count];
    if core.is_empty() || core.iter().all(|t| digits(t)) {
        return None;
    }
    if is_numeric_size(&size) && !core.iter().any(|t| t == "PANT") {
        return None;
    }
    Some(Parsed {
        normalized: tokens.join("-"),
        my_sku: core.join("-"),
        size,
        removed,
    })
}

fn parse_collapsed(tokens: &[String]) -> Option<Parsed> {
    let collapsed = collapse(tokens);
    if collapsed != tokens
        && let Some(p) = parse_tokens(&collapsed)
    {
        return Some(p);
    }
    parse_tokens(tokens)
}

fn split(normalized: &str) -> Vec<String> {
    normalized.split('-').map(str::to_string).collect()
}

/// legacy.py `parse_and_clean`: the colourless reading first, the full one as a fallback.
pub fn parse_and_clean(value: &str) -> Option<Parsed> {
    let normalized = normalize_text(value);
    if normalized.is_empty() {
        return None;
    }
    let tokens = normalize_size_suffix(split(&normalized));
    let colourless: Vec<String> = tokens.iter().filter(|t| !is_colour(t)).cloned().collect();
    if colourless != tokens
        && let Some(p) = parse_collapsed(&colourless)
    {
        return Some(p);
    }
    parse_collapsed(&tokens)
}

/// legacy.py `parse_variant_before_parent`: "X-M-PARENT" read as X-M.
pub fn parse_variant_before_parent(value: &str) -> Option<Parsed> {
    let normalized = normalize_text(value);
    if normalized.is_empty() {
        return None;
    }
    let mut tokens = split(&normalized);
    let all = tokens.len();
    while tokens.last().is_some_and(|t| t == "PARENT" || t == "SKU") {
        tokens.pop();
    }
    if tokens.is_empty() || tokens.len() == all {
        return None;
    }
    parse_and_clean(&tokens.join("-"))
}

/// legacy.py `parent_family_base`.
pub fn parent_family_base(value: &str) -> String {
    let normalized = normalize_text(value);
    if normalized.is_empty() {
        return String::new();
    }
    let mut tokens = split(&normalized);
    while tokens
        .last()
        .is_some_and(|t| ["PARENT", "SKU", "P"].contains(&t.as_str()))
    {
        tokens.pop();
    }
    if tokens.len() >= 2 && tokens[0] == "M" && is_prefix(&tokens[1]) {
        tokens.remove(0);
    }
    while tokens.len() > 1 && is_prefix(&tokens[0]) && !digits(&tokens[1]) {
        tokens.remove(0);
    }
    tokens.join("-")
}

/// legacy.py `raw_family`: the SKU without its size.
pub fn raw_family(value: &str) -> String {
    let normalized = normalize_text(value);
    if normalized.is_empty() {
        return String::new();
    }
    let mut tokens = split(&normalized);
    while tokens
        .last()
        .is_some_and(|t| ["PARENT", "SKU", "P"].contains(&t.as_str()))
    {
        tokens.pop();
    }
    let n = tokens.len();
    if n >= 2 && tokens[n - 2] == "FREE" && tokens[n - 1] == "SIZE" {
        tokens.truncate(n - 2);
    } else if tokens.last().is_some_and(|t| {
        is_size(t) || ["SMALL", "MEDIUM", "LARGE", "XSMALL", "XLARGE", "XXLARGE", "FREESIZE"].contains(&t.as_str())
    }) {
        tokens.pop();
    }
    tokens.join("-")
}

/// legacy.py `without_colour`.
pub fn without_colour(value: &str) -> String {
    value.split('-').filter(|t| !is_colour(t)).collect::<Vec<_>>().join("-")
}

/// legacy.py `ajio_style_code`: the JioCode's 9 style digits joined to the colour, "700637745_pink".
pub fn ajio_style_code(jiocode: &str, colour: &str) -> String {
    let code = jiocode.trim();
    let colour: String = colour.split_whitespace().collect::<String>().to_lowercase();
    if code.chars().count() < 9 || !digits(code) || colour.is_empty() {
        return String::new();
    }
    format!("{}_{colour}", &code[..9])
}

/// legacy.py `input_portal`.
pub fn input_portal(channel: &str) -> &'static str {
    let c = channel.trim().to_uppercase();
    ["AJIO", "AMAZON", "FLIPKART", "MEESHO", "MYNTRA", "NYKAA", "SNAPDEAL"]
        .into_iter()
        .find(|p| c.starts_with(p))
        .unwrap_or("")
}

/// legacy.py `canonical_brand`.
pub fn canonical_brand(value: &str) -> String {
    let raw = SPACES.replace_all(value.trim(), " ").trim().to_string();
    let key = raw.to_lowercase();
    BRAND_ALIASES
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(raw, |(_, v)| v.to_string())
}

fn words(s: &str) -> String {
    NOT_WORD.replace_all(&s.to_lowercase(), " ").trim().to_string()
}

/// legacy.py `title_brand`: the brand a product title starts with.
pub fn title_brand(title: &str) -> &'static str {
    let title = words(title.trim());
    TITLE_BRANDS
        .iter()
        .find(|(prefix, _)| title.starts_with(&words(prefix)))
        .map_or("", |(_, brand)| brand)
}

/// legacy.py `prefix_brand`: the brand a seller SKU's prefix stands for on that channel.
pub fn prefix_brand(value: &str, channel: &str) -> &'static str {
    let normalized = normalize_text(value);
    if normalized.is_empty() {
        return "";
    }
    let t = split(&normalized);
    let prefix = if t.len() >= 2 && t[0] == "M" && ["SER", "SERN", "SR"].contains(&t[1].as_str()) {
        t[1].as_str()
    } else if t.len() >= 2 && t[0] == "NEW" && t[1] == "DB" {
        "DB"
    } else {
        t[0].as_str()
    };
    let myntra = input_portal(channel) == "MYNTRA";
    match prefix {
        "FSH" | "FASH" | "FSHCC" | "FH" | "FS" | "FAH" | "NEW" => "Fashfun",
        "SER" | "SERN" | "SR" | "SY" if myntra => "Fashfun",
        "SY" => "Shopsy",
        "SER" | "SERN" | "SR" => "Serein",
        "MUR" | "MURCC" | "MU" | "MR" => "Murcia",
        "DB" | "DBCC" => "DressBerry",
        "AAY" | "AAT" => "all about you",
        "BSD" => "BAESD",
        "FWD" | "GTZ" => "glitchez",
        "HN" => "HERE&NOW",
        "MTR" => "METRONAUT",
        "MF" => "Masalli Fashion",
        "LEA" | "LA" | "LEIA" | "LIA" | "LIEA" => "LEIA",
        "ANN" => "Ann Springs",
        "NYK" => "Twenty Dresses by Nykaa Fashion",
        _ => "",
    }
}

/// legacy.py `title_or_prefix_brand`: (brand, where it came from).
pub fn title_or_prefix_brand(title: &str, raw_sku: &str, channel: &str) -> (&'static str, &'static str) {
    let from_title = title_brand(title);
    let from_prefix = prefix_brand(raw_sku, channel);
    let head: String = title.trim().chars().take(120).collect::<String>().to_lowercase();
    let lowered = from_prefix.to_lowercase();
    let first = lowered.split(" by ").next().unwrap_or("");
    if !from_prefix.is_empty() && head.contains(first) {
        return (from_prefix, "Portal product title + SKU prefix");
    }
    if !from_title.is_empty() {
        return (from_title, "Portal product title");
    }
    if !from_prefix.is_empty() {
        return (from_prefix, "Portal SKU prefix");
    }
    ("", "")
}

/// pipeline.py `plain_style`: MY SKU without NEW, a size or JUMP- for JUMPSUIT-.
pub fn plain_style(my_sku: &str) -> String {
    if let Some((_, v)) = SAME_STYLE.iter().find(|(k, _)| *k == my_sku) {
        return v.to_string();
    }
    let s = NEW_END.replace(my_sku, "");
    let s = SIZE_END.replace(&s, "");
    JUMP.replace(&s, "JUMPSUIT-").into_owned()
}
