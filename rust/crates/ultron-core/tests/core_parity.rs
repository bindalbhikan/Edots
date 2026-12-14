//! Telegram message cuts and Excel sheet names match Python (rust/fixtures/golden/core.json, rust/tools/golden.py).

use std::collections::HashSet;

use serde_json::Value;
use ultron_core::{telegram, xlsx};

fn golden() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/golden/core.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("golden file")).expect("golden json")
}

#[test]
fn split_html_like_python() {
    for case in golden()["split_html"].as_array().expect("cases") {
        let text = case[0].as_str().expect("text");
        let limit = case[1].as_u64().expect("limit") as usize;
        let want: Vec<String> = serde_json::from_value(case[2].clone()).expect("parts");
        assert_eq!(telegram::split_html(text, limit), want, "{limit}: {text:.60}");
    }
}

#[test]
fn plain_and_escape_like_python() {
    let g = golden();
    for (text, want) in g["plain"].as_object().expect("plain") {
        assert_eq!(telegram::plain(text), want.as_str().expect("text"));
    }
    for (text, want) in g["esc"].as_object().expect("esc") {
        assert_eq!(telegram::esc(text), want.as_str().expect("text"));
    }
}

#[test]
fn sheet_names_like_python() {
    let mut taken = HashSet::new();
    for case in golden()["sheet_names"].as_array().expect("names") {
        let name = xlsx::sheet_name(case[0].as_str().expect("asked"), &taken);
        assert_eq!(name, case[1].as_str().expect("given"));
        taken.insert(name);
    }
}
