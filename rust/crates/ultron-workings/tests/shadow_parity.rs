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
