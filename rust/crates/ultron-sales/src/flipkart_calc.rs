//! The Flipkart calculator (`src/ultron/workings/flipkart_price/calculator.py`) rebuilt from what a Python run
//! recorded: the active listings, the quotes Flipkart's calculator gave for each brand / category / package /
//! fulfilment group (parsed, and its own answers at every 100 rupees), the Final TP targets with Flipkart's reverse
//! prices. The rules read a calculator answer into fee parameters, group the listings, cut each group's quotes into
//! fee slabs, check the fee breakdown against the quoted payout, find the lowest SP reaching each TP, and build the
//! price slab, TP TO SP and SP TO TP tables and the Telegram message. The workbook's formulas are not compared.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;
use ultron_workings::ajio_tat::bundle::{Bundle, text as py_str, time as when};

use crate::compare::{Grid, Report, show, table_grid};
use crate::flipkart_listing::truthy;
use crate::py;

const HIGH: i64 = 3000;
const GST_ON_FEES: f64 = 0.18;
const TCS_TDS: f64 = 0.006;

/// One calculator quote read into fee parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub sp: i64,
    pub clf: i64,
    pub rate: f64,
    pub fixed: f64,
    pub collection: f64,
    pub shipping: f64,
    pub gst: f64,
    pub settlement: i64,
}

impl Point {
    fn from_row(r: &[Value]) -> Option<Self> {
        let f = |i: usize| r.get(i).and_then(py::num);
        Some(Self {
            sp: r.first().and_then(py::int)?,
            clf: r.get(1).and_then(py::int)?,
            rate: f(2)?,
            fixed: f(3)?,
            collection: f(4)?,
            shipping: f(5)?,
            gst: f(6)?,
            settlement: r.get(7).and_then(py::int)?,
        })
    }

    fn json(&self) -> BTreeMap<String, Value> {
        [
            ("sp", json!(self.sp)),
            ("clf", json!(self.clf)),
            ("rate", json!(self.rate)),
            ("fixed", json!(self.fixed)),
            ("collection", json!(self.collection)),
            ("shipping", json!(self.shipping)),
            ("gst", json!(self.gst)),
            ("settlement", json!(self.settlement)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
    }

    /// The fee parameters a slab is cut on.
    fn params(&self) -> [f64; 6] {
        #[allow(clippy::cast_precision_loss)]
        [
            self.clf as f64,
            self.rate,
            self.fixed,
            self.collection,
            self.shipping,
            self.gst,
        ]
    }
}

fn get<'a>(x: &'a Value, key: &str) -> &'a Value {
    x.get(key).unwrap_or(&Value::Null)
}

/// Python `int(x)` of a number (toward zero).
fn trunc(v: &Value) -> Option<i64> {
    py::int(v).or_else(|| {
        #[allow(clippy::cast_possible_truncation)]
        py::num(v).map(|f| f.trunc() as i64)
    })
}

/// Python `round(x, 1)` (correctly rounded, as Rust's formatting).
fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap_or(x)
}

/// The fee parameters of one calculator answer (the national split of the profile); None as Python's `point`.
pub fn point(ans: &Value, profile: &str) -> Option<Point> {
    let (sp, s) = (get(ans, "selling_price"), get(ans, "seller_price"));
    let zone = get(ans, "zone_level_splits")
        .as_array()
        .and_then(|z| z.iter().find(|z| get(z, "fulfilment_type").as_str() == Some(profile)));
    let zone = zone.filter(|z| truthy(z))?;
    if !truthy(sp) || s.is_null() || get(get(zone, "national"), "settlement_value").is_null() {
        return None;
    }
    let s = py::num(s)?;
    let sc = get(zone, "settlement_calculator");
    let mut fee: Vec<(String, f64)> = Vec::new();
    for f in get(sc, "feeGroups").as_array().into_iter().flatten() {
        let k = show(get(f, "feeKey"));
        let v = py::num(get(f, "nationalValue")).unwrap_or(f64::NAN);
        match fee.iter_mut().find(|(key, _)| *key == k) {
            Some(slot) => slot.1 = v,
            None => fee.push((k, v)),
        }
    }
    let value = |k: &str| fee.iter().find(|(key, _)| key == k).map(|x| x.1);
    let tcs_v = get(get(sc, "tcs"), "national");
    let tcs = if truthy(tcs_v) {
        py::num(tcs_v).unwrap_or_default()
    } else {
        0.0
    };
    let mut gst = 0.05;
    if tcs >= 1.0 {
        let gap = |g: f64| (s / (tcs / 0.005) - 1.0 - g).abs();
        for g in [0.12, 0.18] {
            if gap(g) < gap(gst) {
                gst = g;
            }
        }
    }
    let rate = if s == 0.0 {
        0.0
    } else {
        round1(value("platform_fee").unwrap_or(0.0) / s * 100.0) / 100.0
    };
    let clf = get(ans, "customer_logistics_fee");
    Some(Point {
        sp: trunc(sp)?,
        clf: if truthy(clf) { trunc(clf)? } else { 0 },
        rate,
        fixed: fee
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "platform_fee" | "payment_fee" | "forward_shipping_fee"))
            .map(|x| x.1)
            .sum(),
        collection: value("payment_fee").unwrap_or(0.0),
        shipping: value("forward_shipping_fee").unwrap_or(0.0),
        gst,
        settlement: trunc(get(get(zone, "national"), "settlement_value"))?,
    })
}

/// The payout the fee breakdown gives at a selling price.
pub fn settlement(sp: f64, p: &Point) -> i64 {
    #[allow(clippy::cast_precision_loss)]
    let s = sp - p.clf as f64;
    let fees = s * p.rate + p.fixed + p.collection + p.shipping;
    py::round_half_even(s - fees * (1.0 + GST_ON_FEES) - s / (1.0 + p.gst) * TCS_TDS)
}

/// A slab: SP from, SP to and its parameters.
pub struct Slab {
    pub from: i64,
    pub to: i64,
    pub p: Point,
}

pub fn fee_slabs(points: &BTreeMap<i64, Point>) -> Vec<Slab> {
    let mut rows: Vec<Slab> = Vec::new();
    for (&sp, values) in points {
        if rows.last().is_none_or(|r| r.p.params() != values.params()) {
            let first = rows.is_empty();
            if let Some(r) = rows.last_mut() {
                r.to = sp - 1;
            }
            rows.push(Slab {
                from: if first { 0 } else { sp },
                to: HIGH,
                p: values.clone(),
            });
        }
    }
    if let Some(r) = rows.last_mut() {
        r.to = 99999;
    }
    rows
}

/// The lowest quoted SP reaching each whole-rupee TP.
pub fn reverse_prices(payouts: &BTreeMap<i64, i64>) -> Vec<i64> {
    let mut prices: Vec<i64> = Vec::new();
    for (&sp, &payout) in payouts {
        let len = i64::try_from(prices.len()).unwrap_or(i64::MAX);
        if payout >= len {
            prices.extend(std::iter::repeat_n(
                sp,
                usize::try_from(payout + 1 - len).unwrap_or_default(),
            ));
        }
    }
    prices
}

/// Python `format(x, ".15g")`.
pub fn g15(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{x:.14e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or_default();
    let strip = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if (-4..15).contains(&exp) {
        let decimals = usize::try_from(14 - exp).unwrap_or_default();
        strip(&format!("{x:.decimals$}"))
    } else {
        format!(
            "{}e{}{:02}",
            strip(mantissa),
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        )
    }
}

/// A group's key: brand-category|package dimensions.
pub fn group_key(brand: &Value, vertical: &Value, pack: &[Value]) -> String {
    let text = |v: &Value| {
        if truthy(v) {
            show(v).trim().to_string()
        } else {
            String::new()
        }
    };
    let dims: Vec<String> = pack
        .iter()
        .map(|v| {
            if v.is_null() {
                String::new()
            } else {
                g15(py::num(v).unwrap_or(f64::NAN))
            }
        })
        .collect();
    format!("{}-{}|{}", text(brand), text(vertical), dims.join(","))
}

/// Python `str()` of a package value.
fn pstr(v: &Value) -> String {
    py_str(v).unwrap_or_else(|| "None".into())
}

fn package_text(pack: &[Value]) -> String {
    let p = |i: usize| pstr(pack.get(i).unwrap_or(&Value::Null));
    format!("{} kg, {}x{}x{}", p(0), p(1), p(2), p(3))
}

fn pairs(v: Option<&Value>) -> Vec<(String, Value)> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| Some((show(p.get(0)?), p.get(1)?.clone())))
        .collect()
}

pub struct Outcome {
    pub read: Grid,
    pub params: Vec<Map<String, Value>>,
    pub checks: Vec<(String, (i64, i64))>,
    pub info: Vec<(String, Value)>,
    pub tp_rows: Vec<Map<String, Value>>,
    pub sp_rows: Vec<Map<String, Value>>,
    pub text: String,
}

fn row(cells: Vec<(&str, Value)>) -> Map<String, Value> {
    cells.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub fn rebuild(v: &Value) -> Result<Outcome> {
    let listings: Vec<&Value> = v
        .get("listings")
        .and_then(Value::as_array)
        .context("no listings")?
        .iter()
        .collect();
    let pack = |x: &Value| get(x, "package").as_array().cloned().unwrap_or_default();
    let mut groups: BTreeMap<String, usize> = BTreeMap::new();
    for x in &listings {
        for profile in ["NON_FBF", "FBF"] {
            let sp = get(x, "service_profile").as_str();
            if sp == Some(profile) || sp == Some("FBF_AND_NON_FBF") {
                *groups
                    .entry(format!(
                        "{}|{profile}",
                        group_key(get(x, "brand"), get(x, "vertical"), &pack(x))
                    ))
                    .or_default() += 1;
            }
        }
    }
    let by_id: HashMap<&str, &Value> = listings
        .iter()
        .filter_map(|x| Some((get(x, "listing_id").as_str()?, *x)))
        .collect();

    let quotes: HashMap<String, BTreeMap<i64, Point>> = pairs(v.get("quotes"))
        .into_iter()
        .map(|(k, rows)| {
            let points = rows
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| Point::from_row(r.as_array()?))
                .map(|p| (p.sp, p))
                .collect();
            (k, points)
        })
        .collect();

    // the calculator's own answers read again (every 100 rupees)
    let mut read = Grid::new();
    for (k, answers) in pairs(v.get("raw")) {
        let profile = k.rsplit_once('|').map_or("", |x| x.1);
        for a in answers.as_array().into_iter().flatten() {
            let Some(sp) = a.get(0).and_then(py::int) else { continue };
            let p = a.get(1).and_then(|ans| point(ans, profile)).filter(|p| p.sp == sp);
            read.insert(format!("{k} | {sp}"), p.map(|p| p.json()).unwrap_or_default());
        }
    }

    let (mut params, mut checks, mut info) = (Vec::new(), Vec::new(), Vec::new());
    let mut payouts: HashMap<String, BTreeMap<i64, i64>> = HashMap::new();
    for (key, lid) in pairs(v.get("samples")) {
        let Some(points) = quotes.get(&key).filter(|p| !p.is_empty()) else {
            continue;
        };
        let sample = lid
            .as_str()
            .and_then(|id| by_id.get(id))
            .copied()
            .unwrap_or(&Value::Null);
        let common = pack(sample);
        #[allow(clippy::cast_precision_loss)]
        let good = points
            .iter()
            .filter(|(sp, p)| settlement(**sp as f64, p) == p.settlement)
            .count();
        checks.push((key.clone(), (i64::try_from(points.len())?, i64::try_from(good)?)));
        let text = |x: &Value| if truthy(x) { show(x) } else { String::new() };
        let (brand, vertical) = (text(get(sample, "brand")), text(get(sample, "vertical")));
        info.push((
            key.clone(),
            json!({"brand": brand, "category": vertical, "listings": groups.get(&key).copied().unwrap_or_default(),
                   "package": package_text(&common)}),
        ));
        payouts.insert(key.clone(), points.iter().map(|(sp, p)| (*sp, p.settlement)).collect());
        for r in fee_slabs(points) {
            params.push(row(vec![
                ("Key", json!(key)),
                ("Brand", json!(brand)),
                ("Category", json!(vertical)),
                ("SP from", json!(r.from)),
                ("SP to", json!(r.to)),
                ("CLF", json!(r.p.clf)),
                ("Commission %", json!(r.p.rate)),
                ("Fixed fee", json!(r.p.fixed)),
                ("Collection fee", json!(r.p.collection)),
                ("Shipping fee", json!(r.p.shipping)),
                ("Product GST %", json!(r.p.gst)),
                ("Package (kg, cm)", json!(package_text(&common))),
            ]));
        }
    }

    let exact = v.get("exact").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut tp_rows = Vec::new();
    for (fsn, tp) in pairs(v.get("targets")) {
        let fsn_of = |x: &Value| {
            let id = get(x, "product_id");
            if truthy(id) {
                show(id).to_uppercase()
            } else {
                String::new()
            }
        };
        for x in listings.iter().filter(|x| fsn_of(x) == fsn) {
            let a = get(x, "listing_id")
                .as_str()
                .and_then(|id| exact.get(id))
                .unwrap_or(&Value::Null);
            let fk = get(a, "selling_price");
            tp_rows.push(row(vec![
                ("Profile", get(x, "service_profile").clone()),
                ("Package", get(x, "package").clone()),
                ("FSN", get(x, "product_id").clone()),
                ("SKU", get(x, "sku_id").clone()),
                ("Brand", get(x, "brand").clone()),
                ("Category", get(x, "vertical").clone()),
                ("MRP", get(x, "mrp").clone()),
                ("Final TP", tp.clone()),
                ("SP by Flipkart", if truthy(fk) { fk.clone() } else { Value::Null }),
                ("Flipkart status", get(a, "settlement_status").clone()),
                ("Current SP", get(x, "ssp").clone()),
                ("Current settlement", get(x, "esp").clone()),
            ]));
        }
    }
    let mut sorted: Vec<&Value> = listings.clone();
    let text_or = |x: &Value, k: &str| {
        if truthy(get(x, k)) {
            show(get(x, k))
        } else {
            String::new()
        }
    };
    sorted.sort_by(|a, b| {
        (text_or(a, "brand"), text_or(a, "vertical"))
            .cmp(&(text_or(b, "brand"), text_or(b, "vertical")))
            .then_with(|| match (get(a, "sku_id"), get(b, "sku_id")) {
                (Value::Null, Value::Null) => Ordering::Equal,
                (x, y) => show(x).cmp(&show(y)),
            })
    });
    let sp_rows: Vec<Map<String, Value>> = sorted
        .iter()
        .map(|x| {
            row(vec![
                ("Profile", get(x, "service_profile").clone()),
                ("Package", get(x, "package").clone()),
                ("FSN", get(x, "product_id").clone()),
                ("SKU", get(x, "sku_id").clone()),
                ("Brand", get(x, "brand").clone()),
                ("Category", get(x, "vertical").clone()),
                ("MRP", get(x, "mrp").clone()),
                ("Current SP", get(x, "ssp").clone()),
                ("Settlement by Flipkart", get(x, "esp").clone()),
            ])
        })
        .collect();

    let reverse: HashMap<&String, Vec<i64>> = payouts.iter().map(|(k, p)| (k, reverse_prices(p))).collect();
    let (mut same, mut near, mut known) = (0i64, 0i64, 0i64);
    for t in &tp_rows {
        let fk = &t["SP by Flipkart"];
        let pack: Vec<Value> = t["Package"].as_array().cloned().unwrap_or_default();
        let key = format!(
            "{}|{}",
            group_key(&t["Brand"], &t["Category"], &pack),
            pstr(&t["Profile"])
        );
        let Some(rev) = reverse.get(&key).filter(|_| truthy(fk)) else {
            continue;
        };
        let Some(tp) = py::int(&t["Final TP"]) else { continue };
        if !(0 < tp && usize::try_from(tp).is_ok_and(|i| i < rev.len())) {
            continue;
        }
        known += 1;
        #[allow(clippy::cast_precision_loss)]
        let d = (rev[usize::try_from(tp)?] as f64 - py::num(fk).unwrap_or_default()).abs();
        same += i64::from(d == 0.0);
        near += i64::from(d <= 1.0);
    }

    let with: Vec<&String> = info.iter().map(|(k, _)| k).collect();
    let omitted: Vec<&String> = groups.keys().filter(|k| !with.contains(k)).collect();
    let started = v.get("started").and_then(when).context("no started")?;
    let tier = v.get("tier").map(show).unwrap_or_default();
    let link = v.get("link").and_then(Value::as_str).unwrap_or_default();
    let total: i64 = checks.iter().map(|(_, (n, _))| n).sum();
    let good: i64 = checks.iter().map(|(_, (_, ok))| ok).sum();
    let n = |x: usize| py::commas(i64::try_from(x).unwrap_or_default());
    let mut msg = vec![
        format!(
            "\u{1f9ee} <b>Flipkart calculator \u{b7} {}</b>",
            started.format("%d %b")
        ),
        format!(
            "{} brand/category/package profiles, {} price slabs (tier {})",
            info.len(),
            params.len(),
            esc(&tier)
        ),
        format!(
            "{} national payout quotes. Fee breakdown matches after rounding at {} prices.",
            py::commas(total),
            py::commas(good)
        ),
        format!(
            "TP TO SP: {} listings; formula SP = Flipkart's reverse SP for {}, within Rs 1 for {} of {} (Flipkart's \
             reverse is itself Rs 1 off at times)",
            n(tp_rows.len()),
            py::commas(same),
            py::commas(near),
            py::commas(known)
        ),
        format!("SP TO TP: {} listings", n(sp_rows.len())),
    ];
    if !omitted.is_empty() {
        let names: Vec<&str> = omitted.iter().map(|s| s.as_str()).collect();
        msg.push(format!("Unavailable: {}", esc(&names.join(", "))));
    }
    if !link.is_empty() {
        msg.push(format!("<a href=\"{link}\">Flipkart Calculator.xlsx</a>"));
    }
    checks.push(("_tp_to_sp".into(), (known, same)));
    checks.push(("_tp_to_sp_1".into(), (known, near)));
    Ok(Outcome {
        read,
        params,
        checks,
        info,
        tp_rows,
        sp_rows,
        text: msg.join("\n"),
    })
}

fn rows_grid(rows: &[Map<String, Value>]) -> Grid {
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            (
                format!("row {:05}", i + 1),
                r.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            )
        })
        .collect()
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("flipkart-calc");
    let v = b.raw.get("calc").context("no calc in the bundle")?;
    let out = rebuild(v)?;

    // what Python kept of each answer it was given (the quote at that SP, or none)
    let quotes: HashMap<String, HashMap<i64, Point>> = pairs(v.get("quotes"))
        .into_iter()
        .map(|(k, rows)| {
            (
                k,
                rows.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| Point::from_row(r.as_array()?))
                    .map(|p| (p.sp, p))
                    .collect(),
            )
        })
        .collect();
    let py_read: Grid = out
        .read
        .keys()
        .map(|key| {
            let (k, sp) = key.rsplit_once(" | ").unwrap_or((key, ""));
            let p = sp.parse::<i64>().ok().and_then(|sp| quotes.get(k)?.get(&sp));
            (key.clone(), p.map(Point::json).unwrap_or_default())
        })
        .collect();
    r.grid("calculator answers read", &py_read, &out.read);

    let py_params = v.get("params").cloned().unwrap_or(Value::Null);
    let py_params = table_grid(&py_params, &[]);
    let rs_params: Grid = rows_grid(&out.params)
        .into_values()
        .enumerate()
        .map(|(i, x)| (format!("row {}", i + 1), x))
        .collect();
    r.grid("price slabs", &py_params, &rs_params);
    let py_checks: Vec<(String, Value)> = pairs(v.get("checks"));
    r.value(
        "fee breakdown checks",
        &json!(py_checks),
        &json!(
            out.checks
                .iter()
                .map(|(k, (a, b))| (k.clone(), json!([a, b])))
                .collect::<Vec<_>>()
        ),
    );
    r.value("profiles", &json!(pairs(v.get("info"))), &json!(out.info));
    let renumber = |g: Grid| -> Grid {
        g.into_values()
            .enumerate()
            .map(|(i, x)| (format!("row {}", i + 1), x))
            .collect()
    };
    r.grid(
        "TP TO SP rows",
        &table_grid(v.get("tp_rows").unwrap_or(&Value::Null), &[]),
        &renumber(rows_grid(&out.tp_rows)),
    );
    r.grid(
        "SP TO TP rows",
        &table_grid(v.get("sp_rows").unwrap_or(&Value::Null), &[]),
        &renumber(rows_grid(&out.sp_rows)),
    );
    r.text(
        "Telegram report",
        v.get("text").and_then(Value::as_str).unwrap_or_default(),
        &out.text,
    );
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g15_like_python() {
        assert_eq!(g15(0.3), "0.3");
        assert_eq!(g15(0.1 + 0.2), "0.3");
        assert_eq!(g15(30.0), "30");
        assert_eq!(g15(2.5), "2.5");
        assert_eq!(g15(1e16), "1e+16");
        assert_eq!(g15(0.00001), "1e-05");
        assert_eq!(g15(0.0001), "0.0001");
    }

    #[test]
    fn reverse_takes_the_lowest_sp_across_fee_jumps() {
        let payouts: BTreeMap<i64, i64> = [(500, 358), (501, 342), (520, 359), (523, 362)].into_iter().collect();
        let prices = reverse_prices(&payouts);
        assert_eq!(&prices[358..363], &[500, 520, 523, 523, 523]);
        assert_eq!(prices.len(), 363);
    }

    #[test]
    fn mixed_listing_uses_the_profiles_fees() {
        let split = |profile: &str, extra: i64, payout: i64| {
            let mut fees = vec![json!({"feeKey": "platform_fee", "nationalValue": "60.48"})];
            if extra > 0 {
                fees.push(json!({"feeKey": "pick_and_pack_fee", "nationalValue": extra.to_string()}));
            }
            json!({"fulfilment_type": profile, "national": {"settlement_value": payout},
                   "settlement_calculator": {"feeGroups": fees, "tcs": {"national": 2.06}}})
        };
        let answer = json!({"selling_price": 500, "seller_price": 432, "customer_logistics_fee": 68,
                            "zone_level_splits": [split("NON_FBF", 0, 358), split("FBF", 14, 342)]});
        for (profile, expected) in [("NON_FBF", 358), ("FBF", 342)] {
            let p = point(&answer, profile).expect("a point");
            assert_eq!(p.settlement, expected);
            assert_eq!(settlement(500.0, &p), expected);
        }
    }
}
