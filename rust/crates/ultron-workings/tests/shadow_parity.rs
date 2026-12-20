//! The Rust shadow ports on the golden bundles of rust/tools/golden_shadow.py (the production Python rules on made-up
//! inputs): every check must match.

use std::path::PathBuf;

use ultron_workings::shadow_kit::{Bundle, compare};

fn golden(name: &str) -> Bundle {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/golden/shadow/{name}.json"));
    Bundle::read(&path).unwrap_or_else(|e| panic!("{name}: {e:#}"))
}

fn all_same(bot: &str, name: &str) {
    let report = compare(bot, &golden(name)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
    let diffs: Vec<_> = report.checks.iter().filter(|c| !c.same).collect();
    assert!(
        diffs.is_empty(),
        "{name}: {}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
    assert!(!report.checks.is_empty(), "{name}: no checks");
}

#[test]
fn vms() {
    for name in ["vms", "vms_nolist", "vms_erp_only", "vms_no_orders"] {
        all_same("vms", name);
    }
}

#[test]
fn ajio_ads() {
    for name in ["ajio_ads", "ajio_ads_year"] {
        all_same("ajio-ads", name);
    }
}

#[test]
fn inv_push() {
    for name in ["inv_push", "inv_push_ok", "inv_push_dry", "inv_push_none"] {
        all_same("inv-push", name);
    }
}

#[test]
fn inv_retry() {
    for name in [
        "inv_retry",
        "inv_retry_lag",
        "inv_retry_done",
        "inv_retry_new",
        "inv_retry_last",
        "inv_retry_rewalk",
        "inv_retry_lost",
        "inv_retry_dry",
        "inv_retry_none",
        "inv_retry_no_count",
        "inv_retry_get_form",
        "inv_retry_command",
        "inv_retry_not_digit",
        "inv_retry_unread",
        "inv_retry_box",
        "inv_retry_unconfirmed",
        "inv_retry_alert",
        "inv_retry_refused",
        "inv_retry_http",
    ] {
        all_same("inv-retry", name);
    }
}

#[test]
fn listings() {
    for name in ["listings", "listings_big", "listings_empty", "listings_clean"] {
        all_same("listings", name);
    }
}

#[test]
fn labels() {
    for name in ["labels", "labels_clean", "labels_big", "labels_settings"] {
        all_same("labels", name);
    }
}

#[test]
fn evening() {
    for name in ["evening", "evening_quiet", "evening_midnight"] {
        all_same("evening", name);
    }
}

#[test]
fn ticket_followup() {
    for name in ["ticket_followup", "ticket_followup_test", "ticket_followup_dry"] {
        all_same("ticket-followup", name);
    }
}

#[test]
fn weekly() {
    for name in ["weekly", "weekly_quiet", "weekly_lakh"] {
        all_same("weekly", name);
    }
}

#[test]
fn mis() {
    for name in ["mis", "mis_norates", "mis_empty"] {
        all_same("mis", name);
    }
}

#[test]
fn sla() {
    for name in ["sla", "sla_none", "sla_big"] {
        all_same("sla", name);
    }
}

#[test]
fn deadstock() {
    for name in ["deadstock", "deadstock_none", "deadstock_big"] {
        all_same("deadstock", name);
    }
}

#[test]
fn stock_out() {
    all_same("stock", "stock");
    all_same("stock", "stock_big");
}

#[test]
fn stock_update() {
    for name in [
        "stock_update",
        "stock_update_first",
        "stock_update_dry",
        "stock_update_bad_list",
    ] {
        all_same("stock-update", name);
    }
}

#[test]
fn ready_stock_orders() {
    all_same("ready-stock-orders", "ready_stock");
    all_same("ready-stock-orders", "ready_stock_first");
}

#[test]
fn erp_oms_return() {
    for name in ["erp_oms_return", "erp_oms_return_test", "erp_oms_return_stopped"] {
        all_same("erp-oms-return", name);
    }
}

#[test]
fn login_check() {
    for name in ["login_check", "login_check_fine", "login_check_only"] {
        all_same("login-check", name);
    }
}

#[test]
fn ajio_spf() {
    for name in ["ajio_spf", "ajio_spf_many", "ajio_spf_master"] {
        all_same("ajio-spf", name);
    }
}

#[test]
fn reports_batch() {
    for name in ["reports", "reports_again", "reports_failed"] {
        all_same("reports", name);
    }
}

/// core/failures.py `explain` and `hint` on error texts, against failures.rs.
#[test]
fn failures_explain() {
    use ultron_workings::failures::{explain, hint};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/shadow/failures.json");
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).expect("failures.json")).expect("json");
    assert!(rows.len() > 20);
    for row in rows {
        let text = row["text"].as_str().expect("text");
        let got = explain(text).map(|c| {
            serde_json::json!({"portal": c.portal, "cause": c.cause, "todo": c.todo, "owner": c.owner, "again": c.again})
        });
        assert_eq!(row["cause"], got.unwrap_or(serde_json::Value::Null), "{text}");
        assert_eq!(row["hint"].as_str().expect("hint"), hint(text), "{text}");
    }
}

/// awb_tracker/models.py classify, detect_flow, apply_flow, TrackResult.finalize and attribution.py attribute on
/// made-up courier wording, against awb.rs.
#[test]
fn awb_rules() {
    use serde_json::{Value, json};
    use ultron_workings::awb::{Event, Track, apply_flow, attribute, classify, detect_flow};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/shadow/awb.json");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("awb.json")).expect("json");
    let s = |v: &Value| v.as_str().expect("text").to_string();
    let events = |v: &Value| -> Vec<Event> {
        v.as_array()
            .expect("events")
            .iter()
            .map(|e| Event {
                timestamp: s(&e[0]),
                status: s(&e[1]),
                location: s(&e[2]),
                remark: s(&e[3]),
            })
            .collect()
    };
    for row in g["classify"].as_array().expect("classify") {
        assert_eq!(classify(&[&s(&row[0])]), s(&row[1]), "{row}");
    }
    for row in g["classify_two"].as_array().expect("classify_two") {
        assert_eq!(classify(&[&s(&row[0]), &s(&row[1])]), s(&row[2]), "{row}");
    }
    for row in g["flow"].as_array().expect("flow") {
        assert_eq!(detect_flow(&s(&row[0]), &[&s(&row[1])]), s(&row[2]), "{row}");
    }
    for row in g["apply"].as_array().expect("apply") {
        assert_eq!(apply_flow(&s(&row[0]), &s(&row[1])), s(&row[2]), "{row}");
    }
    let results = g["results"].as_array().expect("results");
    assert!(results.len() > 50);
    for row in results {
        let b = &row["before"];
        let mut t = Track {
            awb: s(&b["awb"]),
            partner: s(&b["partner"]),
            ok: b["ok"].as_bool().expect("ok"),
            status: s(&b["status"]),
            status_raw: s(&b["status_raw"]),
            status_detail: s(&b["status_detail"]),
            current_location: s(&b["current_location"]),
            last_update: s(&b["last_update"]),
            delivered_on: s(&b["delivered_on"]),
            reference_no: s(&b["reference_no"]),
            flow: s(&b["flow"]),
            cancelled_by: s(&b["cancelled_by"]),
            cancel_reason: s(&b["cancel_reason"]),
            events: events(&b["events"]),
            ..Track::default()
        };
        t.finalize();
        let got = json!({"awb": t.awb, "partner": t.partner, "ok": t.ok, "status": t.status,
            "status_raw": t.status_raw, "status_detail": t.status_detail, "current_location": t.current_location,
            "last_update": t.last_update, "delivered_on": t.delivered_on, "reference_no": t.reference_no,
            "flow": t.flow, "cancelled_by": t.cancelled_by, "cancel_reason": t.cancel_reason});
        assert_eq!(got, row["after"], "{b}");
        assert_eq!(t.events, events(&row["order"]), "{b}");
    }
    for row in g["attribute"].as_array().expect("attribute") {
        let t = Track {
            status: s(&row["status"]),
            status_raw: s(&row["status_raw"]),
            status_detail: s(&row["status_detail"]),
            events: events(&row["events"]),
            ..Track::default()
        };
        let (party, evidence) = attribute(&t);
        assert_eq!(json!([party, evidence]), row["party"], "{row}");
    }
}

/// master_sheet legacy.py's SKU and brand rules and pipeline.py plain_style on made-up seller SKUs, against
/// master_sku.rs.
#[test]
fn master_sku_rules() {
    use serde_json::{Value, json};
    use ultron_workings::master_sku::*;
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/shadow/master_sku.json");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("master_sku.json")).expect("json");
    let s = |v: &Value| v.as_str().expect("text").to_string();
    let parsed = |p: Option<Parsed>| p.map_or(Value::Null, |p| json!([p.normalized, p.my_sku, p.size, p.removed]));
    let channels: Vec<String> = g["channels"].as_array().expect("channels").iter().map(s).collect();
    let skus = g["skus"].as_array().expect("skus");
    assert!(skus.len() > 60);
    for row in skus {
        let sku = s(&row["sku"]);
        let normal = normalize_text(&sku);
        assert_eq!(normal, s(&row["normalized"]), "{sku}");
        assert_eq!(parsed(parse_and_clean(&sku)), row["parsed"], "{sku}");
        assert_eq!(parsed(parse_variant_before_parent(&sku)), row["variant"], "{sku}");
        assert_eq!(parent_family_base(&sku), s(&row["parent"]), "{sku}");
        assert_eq!(raw_family(&sku), s(&row["family"]), "{sku}");
        assert_eq!(without_colour(&normal), s(&row["colourless"]), "{sku}");
        assert_eq!(plain_style(&normal), s(&row["plain"]), "{sku}");
        let brands: Vec<&str> = channels.iter().map(|c| prefix_brand(&sku, c)).collect();
        assert_eq!(json!(brands), row["brands"], "{sku}");
    }
    for row in g["texts"].as_array().expect("texts") {
        assert_eq!(text(&row[0]), s(&row[1]), "{row}");
    }
    for row in g["ajio"].as_array().expect("ajio") {
        assert_eq!(ajio_style_code(&s(&row[0]), &s(&row[1])), s(&row[2]), "{row}");
    }
    for row in g["canonical"].as_array().expect("canonical") {
        assert_eq!(canonical_brand(&s(&row[0])), s(&row[1]), "{row}");
    }
    for row in g["titles"].as_array().expect("titles") {
        assert_eq!(title_brand(&s(&row[0])), s(&row[1]), "{row}");
    }
    for row in g["portals"].as_array().expect("portals") {
        assert_eq!(input_portal(&s(&row[0])), s(&row[1]), "{row}");
    }
    for row in g["title_or_prefix"].as_array().expect("title_or_prefix") {
        let (brand, from) = title_or_prefix_brand(&s(&row[0]), &s(&row[1]), &s(&row[2]));
        assert_eq!(json!([brand, from]), row[3], "{row}");
    }
}

/// ajio_spf/master_engine.py's row rules (text, parse_date, as_number, same_value, is_received, same_sku and
/// computed_values) on made-up return lines, against ajio_master.rs.
#[test]
fn ajio_master_rules() {
    use serde_json::Value;
    use ultron_workings::ajio_master::*;
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/shadow/ajio_master.json");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("ajio_master.json")).expect("json");
    let today = chrono::NaiveDate::parse_from_str(g["today"].as_str().expect("today"), "%Y-%m-%d").expect("date");
    let rows = g["rows"].as_array().expect("rows");
    assert!(rows.len() > 200);
    for r in rows {
        let row = &r["row"];
        let get = |h: &str| row.get(h).cloned().unwrap_or(Value::Null);
        assert_eq!(computed_values(&get, today), r["out"], "{row}");
    }
    for r in g["texts"].as_array().expect("texts") {
        assert_eq!(Value::String(text(&r[0])), r[1], "{r}");
    }
    for r in g["dates"].as_array().expect("dates") {
        let got = parse_date(&r[0]).map_or(Value::Null, |d| Value::String(d.to_string()));
        assert_eq!(got, r[1], "{r}");
    }
    for r in g["numbers"].as_array().expect("numbers") {
        assert_eq!(as_number(&r[0]), r[1].as_f64(), "{r}");
    }
    for r in g["same"].as_array().expect("same") {
        let d = r[2].as_bool().expect("bool");
        assert_eq!(Value::Bool(same_value(&r[0], &r[1], d)), r[3], "{r}");
    }
    for r in g["received"].as_array().expect("received") {
        assert_eq!(Value::Bool(is_received(&r[0])), r[1], "{r}");
    }
    for r in g["same_sku"].as_array().expect("same_sku") {
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        assert_eq!(Value::Bool(same_sku(&s(&r[0]), &s(&r[1]))), r[2], "{r}");
    }
}

/// master_sheet pipeline.py's row rules (approved prefixes, OMSGuru fill, same style, new prefixes, same design,
/// remarks) on made-up MASTER DATA rows, against master_rows.rs.
#[test]
fn master_rows_rules() {
    use serde_json::{Value, json};
    use std::collections::HashSet;
    use ultron_workings::master_rows::*;
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/shadow/master_rows.json");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("master_rows.json")).expect("json");
    let rows: Vec<Row> = serde_json::from_value(g["rows"].clone()).expect("rows");
    let names = |v: &Value| -> HashSet<String> {
        v.as_array()
            .expect("names")
            .iter()
            .map(|s| s.as_str().expect("name").to_string())
            .collect()
    };
    let listings = |v: &Value| -> Vec<Listing> {
        v.as_array()
            .expect("listings")
            .iter()
            .map(|l| Listing {
                channel_sku: l[1].clone(),
                listing_id: l[2].clone(),
                channel: l[3].clone(),
            })
            .collect()
    };
    let mut r = rows.clone();
    assert_eq!(json!([drop_approved_prefixes(&mut r), r]), g["drop"]);
    let mut r = rows.clone();
    assert_eq!(json!([fill_from_omsguru(&mut r), r]), g["fill"]);
    let mut r = rows.clone();
    assert_eq!(json!([same_style(&mut r, &names(&g["by_family"])), r]), g["style"]);
    let found: Vec<Value> = new_prefixes(&rows)
        .into_iter()
        .map(|(p, n, s)| json!([p, n, s]))
        .collect();
    assert_eq!(Value::Array(found), g["prefixes"]);
    let mut r = rows.clone();
    let (filled, two) = same_design(&mut r);
    assert_eq!(json!([filled, two, r]), g["design"]);
    let combined: Vec<Row> = serde_json::from_value(g["combined"].clone()).expect("combined");
    let (oms, unmanaged) = (listings(&g["oms"]), listings(&g["unmanaged"]));
    assert_eq!(
        json!(remarks_of(&rows, &oms, &combined, &names(&g["disabled"]), &unmanaged)),
        g["remarks"]
    );
    assert_eq!(
        json!(remarks_of(&rows, &oms, &combined, &HashSet::new(), &[])),
        g["remarks_open"]
    );
    for l in g["labels"].as_array().expect("labels") {
        assert_eq!(json!(channel_label(&l[0])), l[1], "{l}");
    }
}

/// master_sheet legacy.py's mapping run (portal records, brand evidence, map_input, postprocess_results,
/// map_result_brands) on made-up Myntra, Amazon and Nykaa files, against master_map.rs.
#[test]
fn master_map_run() {
    use serde_json::{Value, json};
    use ultron_workings::master_map::*;
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/shadow/master_map.json");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("master_map.json")).expect("json");
    let rows = |key: &str, headers: &[&str]| -> Vec<FileRow> {
        g[key]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| {
                headers
                    .iter()
                    .enumerate()
                    .map(|(i, h)| (h.to_string(), r[i].as_str().expect("cell").to_string()))
                    .collect()
            })
            .collect()
    };
    let myntra = rows(
        "myntra",
        &[
            "seller sku code",
            "sku id",
            "style id",
            "sku code",
            "van",
            "size",
            "brand",
        ],
    );
    let amazon = rows(
        "amazon",
        &["seller-sku", "item-name", "listing-id", "asin1", "product-id"],
    );
    let nykaa = rows("nykaa", &["Nykaa SKU Code", "Vendor SKU Code"]);
    let (fa, fm, fn_) = ("Amazon_All_Listings.txt", "myntra_listing.csv", "nykaa_inventory.csv");
    let mut records = vec![];
    let mut index = BrandIndex::default();
    for (i, r) in amazon.iter().enumerate() {
        records.push(amazon_record(&folded(r), fa, i + 2));
        index.amazon(r, fa);
    }
    for (i, r) in myntra.iter().enumerate() {
        records.push(myntra_record(&folded(r), fm, i + 2));
        index.myntra(r, fm);
    }
    for (i, r) in nykaa.iter().enumerate() {
        records.push(nykaa_record(&folded(r), fn_, i + 2));
        index.nykaa(r, fn_);
    }
    let got: Vec<Value> = records
        .iter()
        .map(|r| {
            json!({"portal": r.portal, "file": r.source_file, "row": r.source_row, "source": r.candidate_source,
                   "raw": r.candidate_raw, "my": r.my_sku, "size": r.size_sku, "status": r.status,
                   "keys": r.keys.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()})
        })
        .collect();
    assert_eq!(Value::Array(got), g["records"]);
    let counts = |m: &std::collections::HashMap<(String, String), Counter>| -> Value {
        let mut v: Vec<(String, String, String, usize)> = m
            .iter()
            .flat_map(|((p, k), c)| c.iter().map(|(b, n)| (p.clone(), k.clone(), b.clone(), *n)))
            .collect();
        v.sort();
        json!(
            v.into_iter()
                .map(|(p, k, b, n)| json!([p, k, b, n]))
                .collect::<Vec<_>>()
        )
    };
    assert_eq!(counts(&index.exact), g["exact"]);
    assert_eq!(counts(&index.family), g["family"]);
    let mut sources: Vec<_> = index
        .sources
        .iter()
        .map(|((p, k, b), s)| (p.clone(), k.clone(), b.clone(), s.clone()))
        .collect();
    sources.sort();
    assert_eq!(
        json!(
            sources
                .into_iter()
                .map(|(p, k, b, s)| json!([p, k, b, s]))
                .collect::<Vec<_>>()
        ),
        g["sources"]
    );
    let (usable, every) = build_index(&records);
    let inputs: Vec<Input> = g["inputs"]
        .as_array()
        .expect("inputs")
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let s = |j: usize| r[j].as_str().expect("cell").to_string();
            (i + 2, s(0), s(1), s(2), s(3))
        })
        .collect();
    let (mut results, stats, recoveries, conflicts) = map_input(&inputs, &records, &usable, &every);
    assert_eq!(json!(stats), g["map_stats"]);
    assert_eq!(json!(recoveries), g["recoveries"]);
    assert_eq!(json!(conflicts), g["conflicts"]);
    assert_eq!(json!(results), g["mapped"]);
    let (final_stats, final_recoveries) = postprocess_results(&mut results);
    assert_eq!(json!(final_stats), g["final_stats"]);
    assert_eq!(json!(final_recoveries), g["final_recoveries"]);
    let brand_stats = map_result_brands(&mut results, &index);
    for (got, want) in results.iter().zip(g["results"].as_array().expect("results")) {
        assert_eq!(&json!(got), want);
    }
    assert_eq!(json!(brand_stats), g["brand_stats"]);
}

#[test]
fn master_sheet() {
    // the golden's made-up workbook and portal folder, written out from rust/fixtures/master_sheet.json
    let rust = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |p: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(rust.join(p)).expect(p)).expect("json")
    };
    let fixture = std::env::temp_dir().join(format!("ultron-master-sheet-fixture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fixture);
    ultron_workings::master_sheet::write_fixture(&read("fixtures/master_sheet.json"), &fixture).expect("fixture");
    let mut v = read("fixtures/golden/shadow/master_sheet.json");
    for key in ["base", "src", "sheets_path", "inputs"] {
        let path = v[key]
            .as_str()
            .expect(key)
            .replace("{fixture}", &fixture.to_string_lossy());
        v[key] = serde_json::Value::String(path);
    }
    let b = Bundle::parse(&v.to_string()).expect("bundle");
    let report = compare("master-sheet", &b).expect("compare");
    let _ = std::fs::remove_dir_all(&fixture);
    let diffs: Vec<_> = report.checks.iter().filter(|c| !c.same).collect();
    assert!(
        diffs.is_empty(),
        "master_sheet: {}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
    assert!(report.checks.len() >= 8, "master_sheet: {} checks", report.checks.len());
}

#[test]
fn ajio_master_build() {
    // the golden's made-up work folder and Python's master and data file, written out from rust/fixtures
    let rust = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |p: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(rust.join(p)).expect(p)).expect("json")
    };
    let fixture = std::env::temp_dir().join(format!("ultron-ajio-master-fixture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fixture);
    ultron_workings::ajio_engine::write_fixture(&read("fixtures/ajio_engine.json"), &fixture).expect("fixture");
    let mut v = read("fixtures/golden/shadow/ajio_master_build.json");
    ultron_workings::ajio_engine::write_fixture(&serde_json::json!({"files": v["out"].clone()}), &fixture)
        .expect("out");
    let at = fixture.to_string_lossy().to_string();
    for build in v["builds"].as_array_mut().expect("builds") {
        for key in ["in", "master", "data"] {
            if let Some(p) = build[key].as_str() {
                build[key] = serde_json::Value::String(p.replace("{fixture}", &at));
            }
        }
    }
    let b = Bundle::parse(&v.to_string()).expect("bundle");
    let report = compare("ajio-master", &b).expect("compare");
    let _ = std::fs::remove_dir_all(&fixture);
    let diffs: Vec<_> = report.checks.iter().filter(|c| !c.same).collect();
    assert!(
        diffs.is_empty() && !report.checks.is_empty(),
        "ajio_master_build: {}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
}

#[test]
fn sms_catchup() {
    for name in [
        "sms_catchup",
        "sms_catchup_many",
        "sms_catchup_all",
        "sms_catchup_unset",
        "sms_catchup_none",
        "sms_catchup_short",
    ] {
        all_same("sms-catchup", name);
    }
}

#[test]
fn portal_reports() {
    for name in [
        "portal_reports",
        "portal_reports_fresh",
        "portal_reports_backfill",
        "portal_reports_not_over",
        "portal_reports_month",
        "portal_reports_flipkart_fail",
    ] {
        all_same("portal-reports", name);
    }
}

/// A return-analysis golden: Python's workbooks and templates written out to a temp folder, their paths set to it.
fn returns_golden(name: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/golden/shadow/{name}.json"));
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("golden")).expect("json");
    let fixture = std::env::temp_dir().join(format!("ultron-returns-fixture-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fixture);
    if v["out"].is_array() {
        ultron_workings::ajio_engine::write_fixture(&serde_json::json!({"files": v["out"].clone()}), &fixture)
            .expect("out");
    }
    let at = fixture.to_string_lossy().to_string();
    let set = |list: &mut serde_json::Value| {
        for r in list.as_array_mut().into_iter().flatten() {
            for key in ["report", "template"] {
                if let Some(p) = r[key].as_str() {
                    r[key] = serde_json::Value::String(p.replace("{fixture}", &at));
                }
            }
        }
    };
    if v["results"].is_array() {
        set(&mut v["results"]);
    }
    if v["yearly"].is_object() {
        set(&mut v["yearly"]["results"]);
    }
    let b = Bundle::parse(&v.to_string()).expect("bundle");
    let report = compare("returns", &b).unwrap_or_else(|e| panic!("{name}: {e:#}"));
    let _ = std::fs::remove_dir_all(&fixture);
    let diffs: Vec<_> = report.checks.iter().filter(|c| !c.same).collect();
    assert!(
        diffs.is_empty() && !report.checks.is_empty(),
        "{name}: {}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
}

#[test]
fn returns() {
    for name in [
        "returns",
        "returns_10th",
        "returns_none",
        "returns_request",
        "returns_request_10th",
        "returns_year_bad",
        "returns_first_year",
    ] {
        returns_golden(name);
    }
}
