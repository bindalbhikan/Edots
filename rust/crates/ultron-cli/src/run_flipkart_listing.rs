//! `ultron run flipkart-listing-file` (workings/flipkart_price/listing_file.py, 11 AM daily): every listing of every
//! state (active, inactive, blocked by Flipkart, ready for activation, archived) with its price, settlement and
//! stock, from Seller Hub's listing table and stock call; the rows (the shadow's rules, `ultron_sales::flipkart_listing`:
//! status names, the discount, stock sums, shipping days, the first package's size, the reasons, the product link,
//! the sort) written as "FLIPKART LISTING FILE <dd-Mon-yy>.xlsx", put on Drive AGENT WORK > FLIPKART > LISTING FILE >
//! <Mon-YY>, and the Telegram message with its link. Reads Seller Hub only.
//!
//! A rehearsal reads Seller Hub again (read only) and compares the states read short, the columns, every row and the
//! message (with the Python run's time and link) with what the Python run recorded under `listing_file`; nothing is
//! uploaded or sent. Live stock and prices move between the two reads, so a row can differ by that.
//!
//! Not in Rust (exit 2, Python runs it): `--no-telegram` (Python still uploads the file with it).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{Local, NaiveDateTime};
use serde_json::{Map, Value, json};
use ultron_core::drive::{Drive, XLSX, agent_folder};
use ultron_core::xlsx::rust_xlsxwriter::{Format, Url, Workbook};
use ultron_portals::flipkart::{FlipkartClient, STATES};
use ultron_sales::flipkart_listing::{HEADERS, message, row_of, sort_rows};
use ultron_workings::shadow_kit::py_str;

use crate::run::{Ctx, python_bundle};

const FOLDER: [&str; 2] = ["FLIPKART", "LISTING FILE"];
const PRODUCT_URL: &str = "Product URL";
/// xlsxwriter's (Excel's) most links in one sheet; the rest stay text.
const URL_LIMIT: usize = 65_530;

/// The file's columns, in Python's order.
fn headers() -> Vec<String> {
    HEADERS.iter().copied().chain([PRODUCT_URL]).map(String::from).collect()
}

/// The file's name for the run's time.
fn file_name(now: NaiveDateTime) -> String {
    format!("FLIPKART LISTING FILE {}", now.format("%d-%b-%y")).to_uppercase() + ".xlsx"
}

/// A listing as the rules read it: the listing with its first package (in the answer's order) under "package".
fn with_package(x: &Value, first: &HashMap<String, String>) -> Value {
    let mut x = x.clone();
    let id = x.get("listing_id").map(py_str).unwrap_or_default();
    let packs = x.get("packages").and_then(Value::as_object);
    let pk = packs
        .and_then(|p| first.get(&id).and_then(|k| p.get(k)).or_else(|| p.values().next()))
        .filter(|p| !p.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));
    if let Value::Object(o) = &mut x {
        o.insert("package".into(), pk);
    }
    x
}

/// core/xlsx.py `write_sheets` as listing_file.py calls it: bold header, autofilter, panes at B2, links, the first
/// four columns 22 wide and the rest 13.
fn write_file(path: &Path, cols: &[String], rows: &[Map<String, Value>]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut wb = Workbook::new();
    let head = Format::new().set_bold();
    let ws = wb.add_worksheet();
    ws.set_name("Listings")?;
    for (c, h) in cols.iter().enumerate() {
        ws.write_string_with_format(0, u16::try_from(c)?, h, &head)?;
    }
    let (mut links, mut last) = (0usize, 0u32);
    for (r, row) in rows.iter().enumerate() {
        let r = u32::try_from(r + 1)?;
        last = r;
        for (c, h) in cols.iter().enumerate() {
            let c = u16::try_from(c)?;
            match row.get(h).unwrap_or(&Value::Null) {
                Value::Null => {}
                Value::Bool(b) => {
                    ws.write_boolean(r, c, *b)?;
                }
                Value::Number(n) => {
                    if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
                        ws.write_number(r, c, f)?;
                    }
                }
                Value::String(s)
                    if (s.starts_with("http://") || s.starts_with("https://"))
                        && links < URL_LIMIT
                        && s.chars().count() <= 2079 =>
                {
                    ws.write_url(r, c, Url::new(s.as_str()))?;
                    links += 1;
                }
                Value::String(s) => {
                    ws.write_string(r, c, s)?;
                }
                other => {
                    ws.write_string(r, c, other.to_string())?;
                }
            }
        }
    }
    ws.set_freeze_panes(1, 1)?;
    if !cols.is_empty() {
        ws.autofilter(0, 0, last, u16::try_from(cols.len() - 1)?)?;
    }
    for c in 0..=3u16 {
        ws.set_column_width(c, 22)?;
    }
    let end = u16::try_from((cols.len().max(1) - 1).max(4))?;
    for c in 4..=end {
        ws.set_column_width(c, 13)?;
    }
    wb.save(path)?;
    Ok(())
}

/// workings/flipkart_price/listing_file.py `run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let theirs = bundle.as_ref().and_then(|b| b.get("listing_file")).cloned();
    let now = theirs
        .as_ref()
        .and_then(|t| t.get("now"))
        .and_then(ultron_workings::ajio_tat::bundle::time)
        .unwrap_or_else(|| Local::now().naive_local());
    let mut client = FlipkartClient::live()?;
    let mut found: Vec<(String, Value)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut short: Vec<String> = Vec::new();
    for (state, _) in STATES {
        let got = client.listings(state, 100, false)?;
        let count = client.last_count.unwrap_or(0);
        let n = i64::try_from(got.len()).unwrap_or(i64::MAX);
        if n < count {
            short.push(format!(
                "{state} {} of {}",
                ultron_sales::py::commas(n),
                ultron_sales::py::commas(count)
            ));
        }
        // a listing that moved state while reading counts once, in its first place with its last value
        for x in got {
            let id = x.get("listing_id").map(py_str).unwrap_or_default();
            match at.get(&id) {
                Some(&i) => found[i].1 = x,
                None => {
                    at.insert(id.clone(), found.len());
                    found.push((id, x));
                }
            }
        }
    }
    let listings: Vec<Value> = found.into_iter().map(|(_, x)| x).collect();
    let stock = client.stock(&listings, 200)?;
    // the stock read as the Python run records it (the listings with a stock answer): private, counts only in the
    // public log
    ctx.fact_private(
        "/listing_file/stock",
        Value::Object(
            listings
                .iter()
                .filter_map(|x| {
                    let id = x.get("listing_id").map(py_str).unwrap_or_default();
                    stock
                        .get(&id)
                        .filter(|v| ultron_sales::flipkart_listing::truthy(v))
                        .map(|v| (id, v.clone()))
                })
                .collect(),
        ),
    );
    let first = client.first_package.lock().map(|m| m.clone()).unwrap_or_default();
    let states: Vec<(String, String)> = STATES
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let mut rows: Vec<Map<String, Value>> = listings
        .iter()
        .map(|x| {
            let id = x.get("listing_id").map(py_str).unwrap_or_default();
            row_of(&with_package(x, &first), stock.get(&id), &states)
        })
        .collect();
    sort_rows(&mut rows);
    let name = file_name(now);
    let out: PathBuf = if ctx.rehearse {
        ctx.dir.join("work").join(&name)
    } else {
        std::env::var("ULTRON_OUTPUT")
            .map_or_else(|_| PathBuf::from("output"), PathBuf::from)
            .join("flipkart-listing-file")
            .join(&name)
    };
    let cols = if rows.is_empty() { Vec::new() } else { headers() };
    write_file(&out, &cols, &rows)?;
    println!("Written {} ({} listings)", out.display(), rows.len());

    let mut link = String::new();
    if !ctx.no_upload {
        let month = now.format("%b-%y").to_string();
        let shown = format!("AGENT WORK/{}/{month}", FOLDER.join("/"));
        let drive = Drive::connect().context("Drive")?;
        let names = [FOLDER[0], FOLDER[1], month.as_str()];
        match agent_folder(&drive, &names, !ctx.holding())? {
            Some(folder) => {
                if let Some(id) = ctx.put_drive(&folder, &out, XLSX, &shown)? {
                    link = format!("https://drive.google.com/file/d/{id}/view");
                }
            }
            None => {
                println!("Not uploaded: {} (Drive: {shown})", out.display());
                ctx.hold(json!({"kind": "drive", "name": name, "folder": shown}));
            }
        }
    }
    // a rehearsal's message carries the Python run's link (its upload is the one on Drive)
    if let Some(l) = theirs.as_ref().and_then(|t| t["link"].as_str()) {
        link = l.to_string();
    }
    let text = message(&rows, &states, &short, now, &link);
    ctx.fact("/listing_file/short", json!(short));
    ctx.fact("/listing_file/headers", json!(cols));
    ctx.fact_private(
        "/listing_file/rows",
        json!(
            rows.iter()
                .map(|r| cols
                    .iter()
                    .map(|h| r.get(h).cloned().unwrap_or(Value::Null))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        ),
    );
    ctx.fact("/listing_file/text", json!(text));
    ctx.send(&text)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_named_like_python() {
        let now = NaiveDateTime::parse_from_str("2026-12-15 11:04:30", "%Y-%m-%d %H:%M:%S").expect("time");
        assert_eq!(file_name(now), "FLIPKART LISTING FILE 15-DEC-26.xlsx");
    }

    #[test]
    fn first_package_in_the_answers_order() {
        let x = json!({"listing_id": "L1", "packages": {"a": {"weight": 1.0}, "b": {"weight": 0.4}}});
        let first: HashMap<String, String> = [("L1".to_string(), "b".to_string())].into_iter().collect();
        assert_eq!(with_package(&x, &first)["package"], json!({"weight": 0.4}));
        assert_eq!(with_package(&x, &HashMap::new())["package"], json!({"weight": 1.0}));
        assert_eq!(with_package(&json!({"listing_id": "L2"}), &first)["package"], json!({}));
    }

    /// The golden run's listings make its rows and message, and the file holds them with the link as a link.
    #[test]
    fn rows_and_file_from_the_golden_run() {
        let b: Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/golden/flipkart_listing_file.json"),
            )
            .expect("golden"),
        )
        .expect("json");
        let v = &b["listing_file"];
        let out = ultron_sales::flipkart_listing::rebuild(v).expect("rebuild");
        assert_eq!(json!(headers()), v["headers"]);
        let dir = std::env::temp_dir().join(format!("ultron-fk-listing-{}", std::process::id()));
        let path = dir.join("f.xlsx");
        write_file(&path, &headers(), &out.rows).expect("write");
        let back = ultron_core::xlsx::read_rows(&path, Some("Listings")).expect("read");
        assert_eq!(back.len(), out.rows.len() + 1);
        for (i, r) in out.rows.iter().enumerate() {
            let want = r[PRODUCT_URL].as_str().map_or(ultron_core::xlsx::Cell::Empty, |u| {
                ultron_core::xlsx::Cell::Text(u.into())
            });
            assert_eq!(
                back[i + 1].get(28).cloned().unwrap_or(ultron_core::xlsx::Cell::Empty),
                want
            );
        }
        assert_eq!(out.text, v["text"].as_str().unwrap_or(""));
        std::fs::remove_dir_all(dir).ok();
    }
}
