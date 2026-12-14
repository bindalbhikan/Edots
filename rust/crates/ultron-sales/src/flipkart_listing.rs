//! The Flipkart listing file (`src/ultron/workings/flipkart_price/listing_file.py`) rebuilt from what a Python run
//! recorded: every listing read from Seller Hub (the fields the file uses, with its first package) and the stock
//! call's answer. The rules make each listing's row (status names, the discount, stock sums, shipping days, the
//! deactivation reasons, the product link), sort the rows (status, brand, category, SKU; an empty value last) and
//! write the Telegram message (counts per status, stock, out of stock among the active, the states not read in full).

use std::cmp::Ordering;
use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use serde_json::{Map, Value, json};
use ultron_core::telegram::esc;
use ultron_workings::ajio_tat::bundle::{Bundle, text as py_str, time as when};

use crate::compare::{Grid, Report, show};
use crate::py;

pub const HEADERS: [&str; 28] = [
    "Seller SKU Id",
    "Flipkart Serial Number",
    "Listing ID",
    "Title",
    "Brand",
    "Category",
    "Vertical",
    "Listing Status",
    "MRP",
    "Selling Price",
    "Bank Settlement",
    "Discount %",
    "Service Profile",
    "Your Stock",
    "Reserved",
    "FBF Stock",
    "Procurement Type",
    "Shipping Days",
    "Shipping Provider",
    "HSN",
    "Weight (kg)",
    "Length (cm)",
    "Breadth (cm)",
    "Height (cm)",
    "Discoverable",
    "Visibility",
    "Live Since",
    "Deactivation Reason",
];
const PRODUCT_URL: &str = "Product URL";
const SORT: [&str; 4] = ["Listing Status", "Brand", "Category", "Seller SKU Id"];

/// Python's truth value of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `x.get(key)`, a missing key as None.
fn get<'a>(x: &'a Value, key: &str) -> &'a Value {
    x.get(key).unwrap_or(&Value::Null)
}

/// `a or b`.
fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) { a } else { b }
}

/// Python `int(v)` of a stock count (a number toward zero, a text as a whole number).
fn int_of(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().unwrap_or_else(|| {
            #[allow(clippy::cast_possible_truncation)]
            {
                n.as_f64().unwrap_or_default().trunc() as i64
            }
        }),
        Value::String(s) => s.trim().parse().unwrap_or_default(),
        Value::Bool(b) => i64::from(*b),
        _ => 0,
    }
}

/// Python `round(x, 4)` (correctly rounded, a tie to the even digit, as Rust's formatting does).
pub fn round4(x: f64) -> f64 {
    format!("{x:.4}").parse().unwrap_or(x)
}

/// Why the listing was taken off: the reasons' names, each once, in order.
pub fn reasons(x: &Value) -> Value {
    let mut found: Vec<&Value> = Vec::new();
    for key in ["reason_for_deactivation", "reason_for_archival"] {
        if let Some(a) = get(x, key).as_array() {
            found.extend(a);
        }
    }
    let mut names: Vec<String> = Vec::new();
    for r in found {
        let name = if r.is_object() {
            py_str(or(
                or(get(r, "reason_code_display_name"), get(r, "reason_code")),
                &json!(""),
            ))
            .unwrap_or_default()
        } else {
            py_str(r).unwrap_or_else(|| "None".into())
        };
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        Value::Null
    } else {
        json!(names.join(", "))
    }
}

fn sum_of(list: &[Value], key: &str) -> Value {
    if list.is_empty() {
        Value::Null
    } else {
        json!(list.iter().map(|s| int_of(or(get(s, key), &json!(0)))).sum::<i64>())
    }
}

/// One listing's row (header -> value).
pub fn row_of(x: &Value, stock: Option<&Value>, states: &[(String, String)]) -> Map<String, Value> {
    let st = stock.unwrap_or(&Value::Null);
    let own = get(st, "NON_FBF").as_array().cloned().unwrap_or_default();
    let fbf = get(st, "FBF").as_array().cloned().unwrap_or_default();
    let pk = get(x, "package");
    let (mrp, ssp) = (get(x, "mrp"), get(x, "ssp"));
    let state = get(x, "internal_state");
    let status = states
        .iter()
        .find(|(k, _)| Some(k.as_str()) == state.as_str())
        .map_or_else(|| state.clone(), |(_, v)| json!(v));
    let discount = match (py::num(mrp), py::num(ssp)) {
        (Some(m), Some(s)) if truthy(mrp) && !ssp.is_null() => json!(round4(1.0 - s / m)),
        _ => Value::Null,
    };
    let shipping = get(x, "shipping_days");
    let shipping_days = if truthy(shipping) {
        #[allow(clippy::cast_possible_truncation)]
        let days = (py::num(shipping).unwrap_or_default() / 86400.0).trunc() as i64;
        json!(days)
    } else {
        Value::Null
    };
    let url = get(x, "url");
    let cells: Vec<Value> = vec![
        get(x, "sku_id").clone(),
        get(x, "product_id").clone(),
        get(x, "listing_id").clone(),
        get(x, "title").clone(),
        get(x, "brand").clone(),
        or(get(x, "vertical_display_name"), get(x, "vertical")).clone(),
        get(x, "vertical").clone(),
        status,
        mrp.clone(),
        ssp.clone(),
        get(x, "esp").clone(),
        discount,
        get(x, "service_profile").clone(),
        sum_of(&own, "quantity"),
        sum_of(&own, "reserved"),
        sum_of(&fbf, "quantity"),
        get(x, "procurement_type").clone(),
        shipping_days,
        get(x, "shipping_provider").clone(),
        get(x, "hsn").clone(),
        get(pk, "weight").clone(),
        get(pk, "length").clone(),
        get(pk, "breadth").clone(),
        get(pk, "height").clone(),
        get(x, "is_discoverable").clone(),
        get(x, "visibilityStatePostQc").clone(),
        get(x, "fk_release_date").clone(),
        reasons(x),
        if truthy(url) {
            json!(format!("https://www.flipkart.com{}", show(url)))
        } else {
            Value::Null
        },
    ];
    HEADERS
        .iter()
        .copied()
        .chain([PRODUCT_URL])
        .map(String::from)
        .zip(cells)
        .collect()
}

/// Python's `<` on two sort values of one column (texts, numbers; anything else by its text).
fn cmp_value(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Number(_) | Value::Bool(_), Value::Number(_) | Value::Bool(_)) => py::num(a)
            .unwrap_or_default()
            .partial_cmp(&py::num(b).unwrap_or_default())
            .unwrap_or(Ordering::Equal),
        _ => show(a).cmp(&show(b)),
    }
}

/// The rows by status, brand, category, SKU, an empty value last in each, ties in their order.
pub fn sort_rows(rows: &mut [Map<String, Value>]) {
    rows.sort_by(|a, b| {
        for c in SORT {
            let (x, y) = (a.get(c).unwrap_or(&Value::Null), b.get(c).unwrap_or(&Value::Null));
            let o = match (x.is_null(), y.is_null()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => cmp_value(x, y),
            };
            if o != Ordering::Equal {
                return o;
            }
        }
        Ordering::Equal
    });
}

/// Python `str.capitalize`.
fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect()
    })
}

pub fn message(
    rows: &[Map<String, Value>],
    states: &[(String, String)],
    short: &[String],
    now: NaiveDateTime,
    link: &str,
) -> String {
    let status = |r: &Map<String, Value>| r.get("Listing Status").and_then(Value::as_str).map(String::from);
    let own: Vec<i64> = rows
        .iter()
        .filter(|r| status(r).as_deref() == Some("ACTIVE"))
        .map(|r| r.get("Your Stock").and_then(py::int).unwrap_or(0))
        .collect();
    let counts: Vec<String> = states
        .iter()
        .filter_map(|(_, name)| {
            let n = rows.iter().filter(|r| status(r).as_deref() == Some(name)).count();
            (n > 0).then(|| {
                format!(
                    "{} {}",
                    capitalize(name),
                    py::commas(i64::try_from(n).unwrap_or_default())
                )
            })
        })
        .collect();
    let name = format!("FLIPKART LISTING FILE {}", now.format("%d-%b-%y")).to_uppercase() + ".xlsx";
    let mut msg = vec![
        format!(
            "\u{1f4c4} <b>Flipkart listing file \u{b7} {}</b>",
            now.format("%d %b %H:%M")
        ),
        counts.join(" \u{b7} "),
        format!(
            "Your stock {} units \u{b7} out of stock (active) {}",
            py::commas(own.iter().sum()),
            py::commas(i64::try_from(own.iter().filter(|&&s| s <= 0).count()).unwrap_or_default())
        ),
    ];
    if !short.is_empty() {
        msg.push(format!("\u{26a0}\u{fe0f} Not all listings read: {}", short.join(", ")));
    }
    if !link.is_empty() {
        msg.push(format!("<a href=\"{link}\">{}</a>", esc(&name)));
    }
    msg.join("\n")
}

pub struct Outcome {
    pub rows: Vec<Map<String, Value>>,
    pub text: String,
}

pub fn rebuild(v: &Value) -> Result<Outcome> {
    let states: Vec<(String, String)> = v
        .get("states")
        .and_then(Value::as_array)
        .context("no states")?
        .iter()
        .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
        .collect();
    let stock = v.get("stock").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut rows: Vec<Map<String, Value>> = v
        .get("listings")
        .and_then(Value::as_array)
        .context("no listings")?
        .iter()
        .map(|x| row_of(x, get(x, "listing_id").as_str().and_then(|id| stock.get(id)), &states))
        .collect();
    sort_rows(&mut rows);
    let short: Vec<String> = v
        .get("short")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let now = v.get("now").and_then(when).context("no now")?;
    let link = v.get("link").and_then(Value::as_str).unwrap_or_default();
    let text = message(&rows, &states, &short, now, link);
    Ok(Outcome { rows, text })
}

fn key(row: &Map<String, Value>, i: usize, seen: &mut HashMap<String, usize>) -> String {
    let id = row.get("Listing ID").map(show).unwrap_or_default();
    let id = if id.is_empty() { format!("(row {})", i + 1) } else { id };
    let n = seen.entry(id.clone()).or_default();
    *n += 1;
    if *n > 1 { format!("{id} #{n}") } else { id }
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("flipkart-listing-file");
    let v = b.raw.get("listing_file").context("no listing_file in the bundle")?;
    let out = rebuild(v)?;
    let headers: Vec<String> = v
        .get("headers")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(show).collect())
        .unwrap_or_default();
    let rs_headers: Vec<String> = if out.rows.is_empty() {
        Vec::new()
    } else {
        HEADERS.iter().copied().chain([PRODUCT_URL]).map(String::from).collect()
    };
    r.list("columns", &headers, &rs_headers, true);
    let py_rows: Vec<Map<String, Value>> = v
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| {
            headers
                .iter()
                .cloned()
                .zip(row.as_array().cloned().unwrap_or_default())
                .collect()
        })
        .collect();
    let (mut seen_py, mut seen_rs) = (HashMap::new(), HashMap::new());
    let py_keys: Vec<String> = py_rows
        .iter()
        .enumerate()
        .map(|(i, x)| key(x, i, &mut seen_py))
        .collect();
    let rs_keys: Vec<String> = out
        .rows
        .iter()
        .enumerate()
        .map(|(i, x)| key(x, i, &mut seen_rs))
        .collect();
    let grid = |rows: &[Map<String, Value>], keys: &[String]| -> Grid {
        keys.iter()
            .cloned()
            .zip(
                rows.iter()
                    .map(|x| x.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
            )
            .collect()
    };
    r.grid("listing rows", &grid(&py_rows, &py_keys), &grid(&out.rows, &rs_keys));
    r.list("row order", &py_keys, &rs_keys, true);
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
    fn discount_rounds_like_python() {
        assert!((round4(1.0 - 31.0 / 32.0) - 0.0312).abs() < 1e-12);
        assert!((round4(0.96875) - 0.9688).abs() < 1e-12);
    }

    #[test]
    fn reasons_each_once() {
        let x = json!({"reason_for_deactivation": [{"reason_code": "A"}, {"reason_code_display_name": "B"}],
                       "reason_for_archival": [{"reason_code": "A"}, "C", {"reason_code": ""}]});
        assert_eq!(reasons(&x), json!("A, B, C"));
        assert_eq!(reasons(&json!({})), Value::Null);
    }

    #[test]
    fn capitalize_like_python() {
        assert_eq!(capitalize("READY FOR ACTIVATION"), "Ready for activation");
    }
}
