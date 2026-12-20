//! Ready stock in OMSGuru (`python run.py stock-update`, 10 AM; workings/stock_update/pipeline.py): the last run's
//! stock taken out of the rack, today's list put in. The shadow reruns the rules on what the Python run read: the
//! list check (MASTER-SKU.xlsx and the last STOCK ADD.xlsx), what to remove, what is still in the rack after each
//! removal try, what to add, and the Telegram message. It never touches OMSGuru or Drive.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::shadow_kit::{Bundle, Report, commas, num_i64, parse_date, py_float_of, py_repr, py_str};

pub const FOLDER: &str = "STOCK UPDATE";

/// SKU -> pieces, in the order the sheet lists them.
pub type Qty = Vec<(String, i64)>;

/// The pieces of a SKU (0 when not listed).
pub fn get(q: &Qty, sku: &str) -> i64 {
    q.iter().find(|(s, _)| s == sku).map_or(0, |(_, n)| *n)
}

/// `list_of` (read_list on a sheet's rows): SKU -> QTY, or the error that stops the run before anything changes.
pub fn list_of(rows: &[Vec<Value>], name: &str) -> std::result::Result<Qty, String> {
    list_of_any(rows, name, false)
}

/// `list_of(rows, name, empty)`: with `empty`, a list without any piece is fine (a STOCK ADD.xlsx whose stock went
/// out).
pub fn list_of_any(rows: &[Vec<Value>], name: &str, empty: bool) -> std::result::Result<Qty, String> {
    let head: Vec<String> = rows
        .first()
        .map(|r| r.iter().map(|v| py_str(v).trim().to_uppercase()).collect())
        .unwrap_or_default();
    let (Some(s), Some(q)) = (
        head.iter().position(|h| h == "SKU"),
        head.iter().position(|h| h == "QTY"),
    ) else {
        return Err(format!("{name} needs the columns SKU and QTY"));
    };
    let mut out: Qty = Vec::new();
    let (mut bad, mut twice) = (Vec::new(), Vec::new());
    for row in rows.iter().skip(1) {
        let (Some(sku_v), Some(qty)) = (row.get(s), row.get(q)) else {
            return Err(format!("{name}: a row is shorter than its header"));
        };
        let sku = py_str(sku_v).trim().to_uppercase();
        if sku.is_empty() && (qty.is_null() || qty.as_str() == Some("")) {
            continue;
        }
        let (number, whole) = match py_float_of(qty) {
            Some(f) if f.is_finite() => (f, f.trunc()),
            _ => (-1.0, -1.0),
        };
        if sku.is_empty() || whole < 0.0 || number != whole {
            bad.push(format!(
                "{} = {}",
                if sku.is_empty() { "(no SKU)" } else { &sku },
                py_repr(qty)
            ));
        } else if out.iter().any(|(k, _)| *k == sku) {
            twice.push(sku);
        } else {
            out.push((sku, whole as i64));
        }
    }
    if !bad.is_empty() || !twice.is_empty() {
        let mut parts = Vec::new();
        if !bad.is_empty() {
            parts.push(format!(
                "QTY not a whole number: {}",
                bad[..bad.len().min(8)].join(", ")
            ));
        }
        if !twice.is_empty() {
            parts.push(format!("listed twice: {}", twice[..twice.len().min(8)].join(", ")));
        }
        return Err(format!("{name}: {}", parts.join("; ")));
    }
    if !empty && !out.iter().any(|(_, n)| *n != 0) {
        return Err(format!("{name} has no SKU with a QTY"));
    }
    Ok(out)
}

/// What is left of the last stock: never more than was put in, never more than is there.
pub fn to_remove(added: &Qty, rack: &Qty) -> Qty {
    added
        .iter()
        .filter_map(|(sku, qty)| {
            let n = (*qty).min(get(rack, sku));
            (n > 0).then(|| (sku.clone(), n))
        })
        .collect()
}

/// What of the plan is still in the rack, which held `start` before: pieces above the plan are not the bot's.
pub fn not_gone(plan: &Qty, start: &Qty, now: &Qty) -> Qty {
    plan.iter()
        .filter_map(|(sku, qty)| {
            let n = (*qty).min(get(now, sku) - (get(start, sku) - qty));
            (n > 0).then(|| (sku.clone(), n))
        })
        .collect()
}

pub fn to_add(wanted: &Qty, rack: &Qty) -> Qty {
    wanted
        .iter()
        .filter_map(|(sku, qty)| {
            let n = qty - get(rack, sku).max(0);
            (n > 0).then(|| (sku.clone(), n))
        })
        .collect()
}

/// `change_plan`: (to remove, to add) for the SKUs whose QTY in the list is not what went in today: the rack goes to
/// the new QTY. Never more out than was put in; a SKU whose QTY is the same is left alone (pieces sold are not topped
/// up).
pub fn change_plan(was: &Qty, wanted: &Qty, rack: &Qty) -> (Qty, Qty) {
    let out = was
        .iter()
        .filter_map(|(sku, qty)| {
            let w = get(wanted, sku);
            if w >= *qty {
                return None;
            }
            let n = (*qty).min(get(rack, sku) - w);
            (n > 0).then(|| (sku.clone(), n))
        })
        .collect();
    let grown: Qty = wanted
        .iter()
        .filter(|(sku, qty)| *qty > get(was, sku))
        .cloned()
        .collect();
    (out, to_add(&grown, rack))
}

/// The text of a second run the same day with the list unchanged.
pub fn already_message(today: NaiveDate) -> String {
    format!(
        "📦 <b>Stock update · {}</b>\n\nAlready done today, nothing changed.",
        today.format("%d %b %Y")
    )
}

/// The Telegram message of a second run that moved what changed in the list (pipeline.py `change_message`).
pub fn change_message(today: NaiveDate, removed: &Qty, added: &Qty, notes: &[String]) -> String {
    let sum = |q: &Qty| q.iter().map(|(_, n)| n).sum::<i64>();
    let mut lines = vec![
        format!("📦 <b>Stock update · {}</b>", today.format("%d %b %Y")),
        String::new(),
        "MASTER-SKU.xlsx changed since today's run, the rack now follows it:".to_string(),
        format!(
            "➖ Removed: <b>{}</b> pieces, {} SKUs",
            commas(sum(removed)),
            removed.len()
        ),
        format!("➕ Added: <b>{}</b> pieces, {} SKUs", commas(sum(added)), added.len()),
    ];
    if !notes.is_empty() {
        lines.push(String::new());
        lines.push("⚠️ <b>Notes</b>".into());
        lines.extend(notes.iter().map(|n| format!("• {}", esc(n))));
    }
    lines.push(String::new());
    lines.push(format!(
        "📁 Drive: AGENT WORK / {FOLDER} / {}",
        day_names(today).join(" / ")
    ));
    lines.join("\n")
}

pub fn day_names(day: NaiveDate) -> [String; 3] {
    [
        day.format("%Y").to_string(),
        day.format("%B").to_string().to_uppercase(),
        day.format("%d-%m-%Y").to_string(),
    ]
}

/// The Telegram message (pipeline.py `message`).
pub fn message(
    today: NaiveDate,
    last: Option<NaiveDate>,
    added: &Qty,
    removed: &Qty,
    put_in: &Qty,
    notes: &[String],
) -> String {
    let sum = |q: &Qty| q.iter().map(|(_, n)| n).sum::<i64>();
    let used = sum(added) - sum(removed);
    let mut lines = vec![
        format!("📦 <b>Stock update · {}</b>", today.format("%d %b %Y")),
        String::new(),
    ];
    match last {
        Some(day) => {
            lines.push(format!(
                "➖ Removed (stock of {}): <b>{}</b> pieces, {} SKUs",
                day.format("%d %b"),
                commas(sum(removed)),
                removed.len()
            ));
            lines.push(format!("🛒 Sold or blocked since: {} pieces", commas(used)));
        }
        None => lines.push("➖ Removed: nothing, no earlier stock".into()),
    }
    lines.push(format!(
        "➕ Added: <b>{}</b> pieces, {} SKUs",
        commas(sum(put_in)),
        put_in.len()
    ));
    if !notes.is_empty() {
        lines.push(String::new());
        lines.push("⚠️ <b>Notes</b>".into());
        lines.extend(notes.iter().map(|n| format!("• {}", esc(n))));
    }
    lines.push(String::new());
    lines.push(format!(
        "📁 Drive: AGENT WORK / {FOLDER} / {}",
        day_names(today).join(" / ")
    ));
    lines.join("\n")
}

pub fn qty_of(v: &Value) -> Result<Qty> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Object(o) => o
            .iter()
            .map(|(k, n)| Ok((k.clone(), num_i64(n).context("pieces not a number")?)))
            .collect(),
        _ => anyhow::bail!("not a SKU table"),
    }
}

pub fn qty_json(q: &Qty) -> Value {
    let m: BTreeMap<&str, i64> = q.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    json!(m)
}

/// The shadow on a stock-update bundle.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("stock-update");
    // every list the run read: the same SKU -> QTY, or the same error
    if let Some(lists) = b.value("lists").as_array() {
        for (i, l) in lists.iter().enumerate() {
            let name = l["name"].as_str().unwrap_or("");
            let rows: Vec<Vec<Value>> = l["rows"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|row| row.as_array().cloned().unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default();
            let what = if i == 0 { "list check" } else { "last stock list check" };
            match (list_of(&rows, name), l.get("error").and_then(Value::as_str)) {
                (Ok(out), None) => {
                    r.same_value(what, &l["out"], &qty_json(&out));
                }
                (Err(e), Some(py)) => {
                    r.same_text(what, py, &e);
                }
                (Ok(_), Some(py)) => r.add(
                    what,
                    false,
                    "python refused the list, rust took it".into(),
                    json!({"python": py}),
                ),
                (Err(e), None) => r.add(
                    what,
                    false,
                    "python took the list, rust refused it".into(),
                    json!({"rust": e}),
                ),
            }
        }
    }
    if let Some(dry) = b.value("dry").as_object() {
        let added = qty_of(b.value("added"))?;
        let wanted = qty_of(b.value("wanted"))?;
        let now = qty_of(&dry["rack"])?;
        let out = to_remove(&added, &now);
        let rest: Qty = now.iter().map(|(k, n)| (k.clone(), n - get(&out, k))).collect();
        r.same_value("dry run: to remove", &dry["remove"], &qty_json(&out));
        r.same_value("dry run: to add", &dry["add"], &qty_json(&to_add(&wanted, &rest)));
    }
    if b.has("start") {
        let plan = to_remove(&qty_of(b.value("added"))?, &qty_of(b.value("start"))?);
        r.same_value("to remove", b.value("remove_plan"), &qty_json(&plan));
    }
    if let Some(steps) = b.value("not_gone").as_array() {
        let (mut same, mut first) = (0, Value::Null);
        for (i, s) in steps.iter().enumerate() {
            let left = not_gone(&qty_of(&s["plan"])?, &qty_of(&s["start"])?, &qty_of(&s["now"])?);
            let mut probe = Report::new("");
            if probe.same_value("", &s["left"], &qty_json(&left)) {
                same += 1;
            } else if first.is_null() {
                first = json!({"step": i, "python": s["left"], "rust": qty_json(&left)});
            }
        }
        r.add(
            "still in the rack after a removal",
            same == steps.len(),
            format!("{same} of {} readings same", steps.len()),
            first,
        );
    }
    if let Some(add) = b.value("add").as_object() {
        let plan = to_add(&qty_of(&add["wanted"])?, &qty_of(&add["rack"])?);
        r.same_value("to add", &add["plan"], &qty_json(&plan));
    }
    if let Some(res) = b.value("result").as_object() {
        let today = b.date("today")?;
        let last = parse_date(&b.text("last").unwrap_or_default());
        let notes: Vec<String> = res["notes"]
            .as_array()
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default();
        let text = message(
            today,
            last,
            &qty_of(&res["added"])?,
            &qty_of(&res["removed"])?,
            &qty_of(&res["put_in"])?,
            &notes,
        );
        r.same_text("telegram text", res["text"].as_str().unwrap_or(""), &text);
        let after = qty_of(&res["rack_after"])?;
        let missing: std::collections::BTreeSet<String> = qty_of(&res["put_in"])?
            .into_iter()
            .filter(|(k, _)| get(&after, k) <= 0)
            .map(|(k, _)| k)
            .collect();
        let py: std::collections::BTreeSet<String> = res["missing"]
            .as_array()
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default();
        r.same_set("0 in the rack after the update", &py, &missing);
    }
    if let Some(text) = b.value("already").as_str() {
        let today = b.date("today")?;
        r.same_text("already done today", text, &already_message(today));
    }
    if r.checks.is_empty() {
        r.add(
            "bundle",
            true,
            "the run stopped before its rules ran (nothing to compare)".into(),
            json!({"error": b.value("error")}),
        );
    }
    Ok(r)
}
