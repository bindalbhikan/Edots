//! `ultron run flipkart-calc` (workings/flipkart_price/calculator.py): Flipkart's own settlement quotes at every
//! whole-rupee SP from 100 to 3,000 for each brand / category / package / fulfilment profile of the active listings,
//! the fee slabs and checks, every FSN of the Final TP file with Flipkart's reverse price, the workbook (Summary,
//! TP TO SP, SP TO TP, Parameter, Parameter1, Parameter Rate Card, _Calc_Config) put on Drive AGENT WORK > FLIPKART >
//! CALCULATOR as "Flipkart Calculator.xlsx", and the Telegram message.
//!
//! The rules are the shadow's (`ultron_sales::flipkart_calc`: the answers read into fee parameters, the groups, the
//! slabs, the checks, the tables and the message); the workbook is `ultron_sales::flipkart_calc_book`. This file reads
//! Seller Hub and Drive and sends.
//!
//! A rehearsal reads Seller Hub again and compares each part with what the Python run recorded under `calc` of its
//! bundle (the listings, the samples, the quotes, the targets, Flipkart's reverse prices, the slabs, the checks, the
//! profiles, both tables, the profiles left out and the message, with the Python run's day and link put in).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use chrono::Local;
use serde_json::{Map, Value, json};
use ultron_core::drive::{Drive, XLSX, agent_folder};
use ultron_core::xlsx::{Cell, read_rows};
use ultron_portals::flipkart::FlipkartClient;
use ultron_sales::flipkart_calc::{self, Point, group_key, point};
use ultron_sales::flipkart_calc_book::{self, Book};
use ultron_workings::shadow_kit::time_text;

use crate::run::{Ctx, python_bundle};

const LOW: i64 = 100;
const HIGH: i64 = 3000;
const FOLDER: [&str; 2] = ["FLIPKART", "CALCULATOR"];
const TARGET_FOLDER: [&str; 2] = ["FLIPKART", "PRICE UPDATE"];
pub const NAME: &str = "Flipkart Calculator.xlsx";
const LISTING: [&str; 9] = [
    "listing_id",
    "product_id",
    "sku_id",
    "brand",
    "vertical",
    "mrp",
    "ssp",
    "esp",
    "service_profile",
];
const PARAM_COLUMNS: [&str; 12] = [
    "Key",
    "Brand",
    "Category",
    "SP from",
    "SP to",
    "CLF",
    "Commission %",
    "Fixed fee",
    "Collection fee",
    "Shipping fee",
    "Product GST %",
    "Package (kg, cm)",
];
const TP_COLUMNS: [&str; 12] = [
    "Profile",
    "Package",
    "FSN",
    "SKU",
    "Brand",
    "Category",
    "MRP",
    "Final TP",
    "SP by Flipkart",
    "Flipkart status",
    "Current SP",
    "Current settlement",
];
const SP_COLUMNS: [&str; 9] = [
    "Profile",
    "Package",
    "FSN",
    "SKU",
    "Brand",
    "Category",
    "MRP",
    "Current SP",
    "Settlement by Flipkart",
];

/// `package`: (weight kg, length, breadth, height cm) of a listing's first package, in the answer's order.
fn package(x: &Value, first: &HashMap<String, String>) -> Vec<Value> {
    let packs = x.get("packages").and_then(Value::as_object);
    let id = x.get("listing_id").and_then(Value::as_str).unwrap_or_default();
    let pk = packs.and_then(|p| first.get(id).and_then(|k| p.get(k)).or_else(|| p.values().next()));
    ["weight", "length", "breadth", "height"]
        .iter()
        .map(|k| pk.and_then(|p| p.get(*k)).cloned().unwrap_or(Value::Null))
        .collect()
}

fn truthy(v: &Value) -> bool {
    ultron_sales::flipkart_listing::truthy(v)
}

/// A table as the Python run records it: {"columns", "rows"} with the columns in Python's order.
fn table(rows: &[Map<String, Value>], columns: &[&str]) -> Value {
    let cols: Vec<&str> = if rows.is_empty() { vec![] } else { columns.to_vec() };
    json!({"columns": cols, "rows": rows.iter().map(|r| cols.iter().map(|c| r.get(*c).cloned().unwrap_or(Value::Null)).collect::<Vec<_>>()).collect::<Vec<_>>()})
}

fn point_row(p: &Point) -> Value {
    json!([
        p.sp,
        p.clf,
        p.rate,
        p.fixed,
        p.collection,
        p.shipping,
        p.gst,
        p.settlement
    ])
}

/// pipeline.py `read_targets`: FSN -> Final TP (whole rupees, half up) from the first sheet; rows without a number
/// left out; an FSN listed twice with different TPs stops the run.
pub fn read_targets(path: &Path) -> Result<Vec<(String, i64)>> {
    let rows = read_rows(path, None)?;
    let Some((head, body)) = rows.split_first() else {
        return Ok(vec![]);
    };
    let name = |c: &Cell| match c {
        Cell::Text(t) => t.clone(),
        other => other.text(),
    };
    let find = |h: &str| head.iter().position(|c| name(c) == h);
    let (Some(f), Some(t)) = (find("Flipkart Serial Number"), find("Final TP")) else {
        return Ok(vec![]);
    };
    let mut out: Vec<(String, i64)> = Vec::new();
    let mut seen: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    for r in body {
        let fsn = match r.get(f).unwrap_or(&Cell::Empty) {
            Cell::Empty => continue,
            Cell::Text(s) => s.trim().to_uppercase(),
            other => other.text().trim().to_uppercase(),
        };
        let tp = match r.get(t).unwrap_or(&Cell::Empty) {
            #[allow(clippy::cast_precision_loss)]
            Cell::Int(i) => Some(*i as f64),
            Cell::Float(x) => Some(*x),
            Cell::Text(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        };
        let Some(tp) = tp.filter(|x| x.is_finite()) else {
            continue;
        };
        #[allow(clippy::cast_possible_truncation)]
        let tp = (tp + 0.5).floor() as i64;
        seen.entry(fsn.clone()).or_default().insert(tp);
        match out.iter_mut().find(|(k, _)| *k == fsn) {
            Some(slot) => slot.1 = tp,
            None => out.push((fsn, tp)),
        }
    }
    let clash: Vec<&String> = seen
        .iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(k, _)| k)
        .take(10)
        .collect();
    if !clash.is_empty() {
        bail!(
            "Final TP file: FSNs with two different TPs: {}",
            clash.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(out)
}

/// pipeline.py `fetch_target_file`: the newest .xlsx in AGENT WORK > FLIPKART > PRICE UPDATE.
pub(crate) fn fetch_target_file(drive: &Drive, dir: &Path) -> Result<PathBuf> {
    let folder = agent_folder(drive, &TARGET_FOLDER, false)?
        .with_context(|| format!("Drive folder AGENT WORK/{} not found", TARGET_FOLDER.join("/")))?;
    let files: Vec<(String, String)> = folder
        .children()?
        .into_iter()
        .filter(|(n, _)| n.to_lowercase().ends_with(".xlsx"))
        .map(|(n, m)| (n, m["modifiedTime"].as_str().unwrap_or_default().to_string()))
        .collect();
    let mut best: Option<&(String, String)> = None;
    for f in &files {
        if best.is_none_or(|b| f.1 > b.1) {
            best = Some(f);
        }
    }
    let name = &best
        .context("No .xlsx Final TP file in AGENT WORK/FLIPKART/PRICE UPDATE")?
        .0;
    folder
        .download(name, &dir.join(name))?
        .with_context(|| format!("{name} not downloaded"))
}

/// `profile_quotes`: for each package group, a listing that returns the profile, then its quotes at every whole
/// rupee (4 at a time, as Python's pool). key -> listing index, key -> SP -> quote.
#[allow(clippy::type_complexity)]
fn profile_quotes(
    client: &FlipkartClient,
    tier: &str,
    listings: &[Value],
    groups: &BTreeMap<String, Vec<usize>>,
) -> Result<(BTreeMap<String, usize>, BTreeMap<String, BTreeMap<i64, Point>>)> {
    let mut samples: BTreeMap<String, usize> = BTreeMap::new();
    let id = |i: usize| listings[i].get("listing_id").cloned().unwrap_or(Value::Null);
    for (key, members) in groups {
        let profile = key.rsplit_once('|').map_or("", |x| x.1);
        let mrp = |i: usize| {
            let m = &listings[i]["mrp"];
            if truthy(m) { m.as_f64().unwrap_or(0.0) } else { 0.0 }
        };
        let mut candidates = members.clone();
        candidates.sort_by(|a, b| mrp(*b).total_cmp(&mrp(*a)));
        for batch in candidates.chunks(50) {
            let items: Vec<Value> = batch
                .iter()
                .map(|i| json!({"listing_id": id(*i), "selling_price": 500}))
                .collect();
            let answers = client.calculator(&items, tier, 50)?;
            let found = batch.iter().find(|i| {
                let a = id(**i)
                    .as_str()
                    .and_then(|l| answers.get(l))
                    .cloned()
                    .unwrap_or(Value::Null);
                point(&a, profile).is_some()
            });
            if let Some(i) = found {
                samples.insert(key.clone(), *i);
                break;
            }
        }
        if !samples.contains_key(key) {
            eprintln!("WARNING {key} unavailable: Flipkart returned no national split");
        }
    }
    let ids: Vec<String> = samples
        .values()
        .filter_map(|i| id(*i).as_str().map(String::from))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut quotes: BTreeMap<String, BTreeMap<i64, Point>> =
        samples.keys().map(|k| (k.clone(), BTreeMap::new())).collect();
    let prices: Vec<i64> = (LOW..=HIGH).collect();
    let next = AtomicUsize::new(0);
    let got: Mutex<Vec<(i64, Vec<(String, Point)>)>> = Mutex::new(Vec::new());
    let failed: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&sp) = prices.get(i) else { break };
                    if failed.lock().map(|f| f.is_some()).unwrap_or(true) {
                        break;
                    }
                    let items: Vec<Value> = ids
                        .iter()
                        .map(|l| json!({"listing_id": l, "selling_price": sp}))
                        .collect();
                    match client.calculator(&items, tier, 50) {
                        Ok(answers) => {
                            let mut results = Vec::new();
                            for (k, s) in &samples {
                                let profile = k.rsplit_once('|').map_or("", |x| x.1);
                                let a = id(*s)
                                    .as_str()
                                    .and_then(|l| answers.get(l))
                                    .cloned()
                                    .unwrap_or(Value::Null);
                                if let Some(p) = point(&a, profile).filter(|p| p.sp == sp) {
                                    results.push((k.clone(), p));
                                }
                            }
                            if sp % 500 == 0 {
                                println!("Read profile quotes through SP {sp}");
                            }
                            if let Ok(mut g) = got.lock() {
                                g.push((sp, results));
                            }
                        }
                        Err(e) => {
                            if let Ok(mut f) = failed.lock() {
                                f.get_or_insert(e.into());
                            }
                            break;
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().map_err(|_| anyhow!("quote reader stopped"))? {
        return Err(e);
    }
    for (sp, results) in got.into_inner().map_err(|_| anyhow!("quote reader stopped"))? {
        for (k, p) in results {
            if let Some(q) = quotes.get_mut(&k) {
                q.insert(sp, p);
            }
        }
    }
    Ok((samples, quotes))
}

/// The rate card rows of one sample (Python's `client.rate_card` loop): each fee's price slabs.
fn rate_card_rows(
    client: &FlipkartClient,
    key: &str,
    fsn: &str,
    tier: &str,
    profile: &str,
) -> Result<Vec<Map<String, Value>>> {
    let rc = client.rate_card(fsn, tier, profile, Local::now().naive_local())?;
    let mut out = Vec::new();
    for (part, _) in ultron_portals::flipkart::FEES {
        let v = rc.get(part).cloned().unwrap_or(Value::Null);
        let slabs = v
            .get("slabs")
            .filter(|s| truthy(s))
            .and_then(|s| s.get("asp"))
            .filter(|a| truthy(a))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for slab in slabs {
            let ap = slab
                .get("agreementParameters")
                .filter(|a| truthy(a))
                .cloned()
                .unwrap_or(json!({}));
            let first = |ks: &[&str]| -> Value {
                for k in ks {
                    if let Some(x) = ap.get(*k).filter(|x| truthy(x)) {
                        return x.clone();
                    }
                }
                ks.last().and_then(|k| ap.get(*k)).cloned().unwrap_or(Value::Null)
            };
            let name = v
                .get("displayName")
                .filter(|d| truthy(d))
                .cloned()
                .unwrap_or(json!(part));
            out.push(
                [
                    ("Key", json!(key)),
                    ("Fee", name),
                    ("Price from", slab.get("start").cloned().unwrap_or(Value::Null)),
                    ("Price to", slab.get("end").cloned().unwrap_or(Value::Null)),
                    ("Rate / fee", first(&["fixedRate", "prepaid", "localFee"])),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
            );
        }
    }
    Ok(out)
}

/// workings/flipkart_price/calculator.py `run`.
#[allow(clippy::too_many_lines)]
pub fn run(ctx: &Ctx) -> Result<u8> {
    let bundle = if ctx.rehearse { python_bundle(ctx) } else { None };
    let theirs = bundle.as_ref().and_then(|b| b.get("calc")).cloned();
    let started = Local::now().naive_local();
    let mut client = FlipkartClient::live()?;
    let tier = client.tier()?;
    let listings = client.listings("ACTIVE", 100, true)?;
    let first = client.first_package.lock().map(|m| m.clone()).unwrap_or_default();
    let packs: Vec<Vec<Value>> = listings.iter().map(|x| package(x, &first)).collect();
    let get = |x: &Value, k: &str| x.get(k).cloned().unwrap_or(Value::Null);
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, x) in listings.iter().enumerate() {
        for profile in ["NON_FBF", "FBF"] {
            let sp = x.get("service_profile").and_then(Value::as_str);
            if sp == Some(profile) || sp == Some("FBF_AND_NON_FBF") {
                let key = format!(
                    "{}|{profile}",
                    group_key(&get(x, "brand"), &get(x, "vertical"), &packs[i])
                );
                groups.entry(key).or_default().push(i);
            }
        }
    }

    let (samples, quotes) = profile_quotes(&client, &tier, &listings, &groups)?;
    let mut rate_cards = Vec::new();
    let mut with_points = BTreeSet::new();
    for (key, sample) in &samples {
        if quotes.get(key).is_none_or(BTreeMap::is_empty) {
            eprintln!("WARNING {key} unavailable: no quoted prices");
            continue;
        }
        with_points.insert(key.clone());
        let profile = key.rsplit_once('|').map_or("", |x| x.1);
        let fsn = get(&listings[*sample], "product_id");
        let fsn = fsn
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| ultron_workings::shadow_kit::py_str(&fsn));
        match rate_card_rows(&client, key, &fsn, &tier, profile) {
            Ok(rows) => rate_cards.extend(rows),
            Err(e) => eprintln!("WARNING Rate card of {key} not read: {e:#}"),
        }
    }
    if groups.keys().any(|k| k.ends_with("|FBF")) && !with_points.iter().any(|k| k.ends_with("|FBF")) {
        bail!("No verified FBF quotes available. The existing Drive workbook was preserved.");
    }

    // TP TO SP: every FSN of the Final TP file, with Flipkart's exact price for its TP
    let work = ctx.dir.join("work");
    std::fs::create_dir_all(&work)?;
    // Drive only when the run needs it (Python: --file with --no-upload never connects)
    let mut drive: Option<Drive> = None;
    let path = match &ctx.file {
        Some(f) => PathBuf::from(f),
        None => fetch_target_file(drive.insert(Drive::connect().context("Drive")?), &work)?,
    };
    let targets = read_targets(&path)?;
    if targets.is_empty() {
        bail!("Final TP workbook contains no usable targets");
    }
    let fsn_of = |x: &Value| {
        let p = get(x, "product_id");
        if truthy(&p) {
            ultron_workings::shadow_kit::py_str(&p).to_uppercase()
        } else {
            String::new()
        }
    };
    let want: Vec<Value> = targets
        .iter()
        .flat_map(|(fsn, tp)| {
            listings
                .iter()
                .filter(move |x| fsn_of(x) == *fsn)
                .map(move |x| json!({"listing_id": get(x, "listing_id"), "type": "reverse", "settlement_value": tp}))
        })
        .collect();
    let exact = if want.is_empty() {
        Map::new()
    } else {
        client.calculator(&want, &tier, 50)?
    };

    // the run as the Python run records it: the shadow's rules make the tables and the message from it
    let calc_started = theirs
        .as_ref()
        .and_then(|c| c["started"].as_str().map(String::from))
        .unwrap_or_else(|| time_text(&started));
    let calc = json!({
        "tier": tier,
        "started": calc_started,
        "listings": listings.iter().zip(&packs).map(|(x, p)| {
            let mut o: Map<String, Value> = LISTING.iter().map(|k| ((*k).to_string(), get(x, k))).collect();
            o.insert("package".into(), Value::Array(p.clone()));
            Value::Object(o)
        }).collect::<Vec<_>>(),
        "samples": samples.iter().map(|(k, i)| json!([k, get(&listings[*i], "listing_id")])).collect::<Vec<_>>(),
        "quotes": samples.keys().map(|k| json!([k, quotes.get(k).map(|q| q.values().map(point_row).collect::<Vec<_>>()).unwrap_or_default()])).collect::<Vec<_>>(),
        "targets": targets.iter().map(|(f, t)| json!([f, t])).collect::<Vec<_>>(),
        "exact": exact.iter().filter(|(_, a)| a.is_object()).map(|(l, a)| (l.clone(), json!({"selling_price": get(a, "selling_price"), "settlement_status": get(a, "settlement_status")}))).collect::<Map<_, _>>(),
    });
    let out = flipkart_calc::rebuild(&calc)?;
    let with: BTreeSet<&String> = out.info.iter().map(|(k, _)| k).collect();
    let omitted: Vec<&String> = groups.keys().filter(|k| !with.contains(k)).collect();
    let payouts: HashMap<String, BTreeMap<i64, i64>> = quotes
        .iter()
        .filter(|(k, _)| with.contains(k))
        .map(|(k, q)| (k.clone(), q.iter().map(|(sp, p)| (*sp, p.settlement)).collect()))
        .collect();
    let (tp_known, tp_same) = out
        .checks
        .iter()
        .find(|(k, _)| k == "_tp_to_sp")
        .map_or((0, 0), |c| c.1);
    let tp_near = out.checks.iter().find(|(k, _)| k == "_tp_to_sp_1").map_or(0, |c| c.1.1);
    println!("TP TO SP: formula SP = Flipkart SP for {tp_same}, within Rs 1 for {tp_near} of {tp_known} listings");

    let book = if ctx.rehearse {
        work.join(NAME)
    } else {
        let dir = std::env::var("ULTRON_OUTPUT")
            .map_or_else(|_| PathBuf::from("output"), PathBuf::from)
            .join("flipkart-calc");
        std::fs::create_dir_all(&dir)?;
        dir.join(NAME)
    };
    flipkart_calc_book::write(
        &book,
        &Book {
            started,
            high: HIGH,
            tier: &tier,
            params: &out.params,
            rate_cards: &rate_cards,
            checks: &out.checks,
            tp_rows: &out.tp_rows,
            sp_rows: &out.sp_rows,
            info: &out.info,
            payouts: &payouts,
        },
    )?;
    println!("Written {}", book.display());
    let mut link = String::new();
    if !ctx.no_upload {
        let shown = format!("AGENT WORK / {}", FOLDER.join(" / "));
        let drive = match drive {
            Some(d) => d,
            None => Drive::connect().context("Drive")?,
        };
        match agent_folder(&drive, &FOLDER, !ctx.rehearse)? {
            Some(folder) => {
                if let Some(id) = ctx.put_drive(&folder, &book, XLSX, &shown)? {
                    link = format!("https://drive.google.com/file/d/{id}/view");
                }
            }
            None if ctx.rehearse => println!("Not uploaded: {} (Drive: {shown})", book.display()),
            None => bail!("Drive folder {shown} not found"),
        }
    }
    // a rehearsal's message carries the Python run's link (its upload is the one on Drive)
    if let Some(l) = theirs.as_ref().and_then(|c| c["link"].as_str()) {
        link = l.to_string();
    }
    let mut text = out.text.clone();
    if !link.is_empty() {
        text.push_str(&format!("\n<a href=\"{link}\">Flipkart Calculator.xlsx</a>"));
    }

    let pairs = |v: &[(String, Value)]| Value::Array(v.iter().map(|(k, x)| json!([k, x])).collect());
    for (key, value) in [
        ("tier", json!(tier)),
        ("listings", calc["listings"].clone()),
        ("samples", calc["samples"].clone()),
        ("quotes", calc["quotes"].clone()),
        ("targets", calc["targets"].clone()),
        ("exact", calc["exact"].clone()),
        ("params", table(&out.params, &PARAM_COLUMNS)),
        (
            "checks",
            Value::Array(out.checks.iter().map(|(k, (n, ok))| json!([k, [n, ok]])).collect()),
        ),
        ("info", pairs(&out.info)),
        ("tp_rows", table(&out.tp_rows, &TP_COLUMNS)),
        ("sp_rows", table(&out.sp_rows, &SP_COLUMNS)),
        ("omitted", json!(omitted)),
        ("text", json!(text)),
    ] {
        ctx.fact(&format!("/calc/{key}"), value);
    }
    ctx.send(&text)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_core::xlsx::{Options, Sheet, write_sheets};

    #[test]
    fn targets_as_python_reads_them() {
        let dir = tempfile_dir("targets");
        let path = dir.join("Final TP.xlsx");
        let sheet = Sheet {
            name: "Sheet1".into(),
            headers: vec!["Flipkart Serial Number".into(), "Final TP".into(), "Other".into()],
            rows: vec![
                vec![Cell::Text(" ktafzbg1 ".into()), Cell::Float(417.5), Cell::Empty],
                vec![Cell::Text("KTAFZBG2".into()), Cell::Text(" 300 ".into()), Cell::Empty],
                vec![Cell::Text("KTAFZBG3".into()), Cell::Text("n/a".into()), Cell::Empty],
                vec![Cell::Empty, Cell::Int(5), Cell::Empty],
                vec![Cell::Text("KTAFZBG1".into()), Cell::Float(418.0), Cell::Empty],
                vec![Cell::Text("KTAFZBG4".into()), Cell::Float(299.49), Cell::Empty],
            ],
        };
        write_sheets(&path, &[sheet], &Options::default()).expect("write");
        assert_eq!(
            read_targets(&path).expect("targets"),
            vec![
                ("KTAFZBG1".to_string(), 418),
                ("KTAFZBG2".into(), 300),
                ("KTAFZBG4".into(), 299)
            ]
        );
        let clash = Sheet {
            name: "Sheet1".into(),
            headers: vec!["Flipkart Serial Number".into(), "Final TP".into()],
            rows: vec![
                vec![Cell::Text("B".into()), Cell::Int(1)],
                vec![Cell::Text("B".into()), Cell::Int(2)],
            ],
        };
        write_sheets(&path, &[clash], &Options::default()).expect("write");
        let err = read_targets(&path).expect_err("clash").to_string();
        assert_eq!(err, "Final TP file: FSNs with two different TPs: B");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn first_package_in_the_answers_order() {
        let x = json!({"listing_id": "L1", "packages": {"a": {"weight": 1.0}, "b": {"weight": 0.4, "length": 30}}});
        let first: HashMap<String, String> = [("L1".to_string(), "b".to_string())].into_iter().collect();
        assert_eq!(
            package(&x, &first),
            vec![json!(0.4), json!(30), Value::Null, Value::Null]
        );
        assert_eq!(package(&x, &HashMap::new())[0], json!(1.0));
        assert_eq!(package(&json!({"listing_id": "L2"}), &first), vec![Value::Null; 4]);
    }

    /// A Seller Hub that answers only the calculator: L1 and L3 quote with a national split (L1 answers SP 251 when
    /// asked 250), L2 never has one.
    struct FakeHub;

    impl ultron_core::wire::Wire for FakeHub {
        fn exchange(&self, req: &ultron_core::wire::Req) -> Result<ultron_core::wire::Resp> {
            let ultron_core::wire::Body::Json(body) = &req.body else {
                bail!("not JSON")
            };
            let mut out = Map::new();
            for it in body["variables"]["listings"].as_array().into_iter().flatten() {
                let lid = it["listing_id"].as_str().unwrap_or_default();
                let sp = it["selling_price"].as_i64().unwrap_or_default();
                let profile = if lid == "L3" { "FBF" } else { "NON_FBF" };
                let split = if lid == "L2" {
                    json!([])
                } else {
                    json!([{"fulfilment_type": profile, "national": {"settlement_value": sp - 100},
                            "settlement_calculator": {"feeGroups": [{"feeKey": "platform_fee", "nationalValue": "10"}],
                                                      "tcs": {"national": 0}}}])
                };
                let asked = if lid == "L1" && sp == 250 { 251 } else { sp };
                out.insert(
                    lid.into(),
                    json!({"selling_price": asked, "seller_price": sp - 50,
                                               "customer_logistics_fee": 50, "zone_level_splits": split}),
                );
            }
            Ok(ultron_core::wire::Resp {
                status: 200,
                body: serde_json::to_vec(&json!({"data": {"getAverageSettlementPrice": out}}))?,
                ..Default::default()
            })
        }
    }

    #[test]
    fn samples_and_quotes_read_as_python_reads_them() {
        let client = FlipkartClient::new(std::sync::Arc::new(FakeHub), "u", "p");
        let listings = vec![
            json!({"listing_id": "L1", "mrp": 500}),
            json!({"listing_id": "L2", "mrp": 900}),
            json!({"listing_id": "L3", "mrp": 700}),
        ];
        let groups: BTreeMap<String, Vec<usize>> = [
            ("A-kurta|1,2,3,4|NON_FBF".to_string(), vec![0, 1]),
            ("A-kurta|1,2,3,4|FBF".to_string(), vec![2]),
            ("B-top||NON_FBF".to_string(), vec![1]),
        ]
        .into_iter()
        .collect();
        let (samples, quotes) = profile_quotes(&client, "bronze", &listings, &groups).expect("quotes");
        assert_eq!(samples.get("A-kurta|1,2,3,4|NON_FBF"), Some(&0));
        assert_eq!(samples.get("A-kurta|1,2,3,4|FBF"), Some(&2));
        assert!(!samples.contains_key("B-top||NON_FBF"));
        let non = &quotes["A-kurta|1,2,3,4|NON_FBF"];
        assert_eq!(non.len(), 2900);
        assert!(!non.contains_key(&250));
        assert_eq!(non[&500].settlement, 400);
        assert_eq!(quotes["A-kurta|1,2,3,4|FBF"].len(), 2901);
    }

    fn tempfile_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ultron-fk-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        d
    }
}
