//! The agent's SQL check gives Python's verdict on every case (rust/fixtures/golden/sql.json).

use serde_json::Value;

#[test]
fn sql_like_python() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/golden/sql.json");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json");
    let tables: Vec<&str> = g["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for case in g["queries"].as_array().expect("queries") {
        let query = case[0].as_str().expect("query");
        let got = ultron_agent::sql::check(query, &tables).ok();
        assert_eq!(got.as_deref(), case[1].as_str(), "{query}");
    }
}
