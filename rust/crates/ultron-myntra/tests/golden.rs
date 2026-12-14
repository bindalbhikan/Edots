//! Every bundle in rust/fixtures/golden/myntra/ was made by the real Python working on made-up inputs
//! (rust/tools/golden_myntra.py); the Rust port must give the same answers on each.

use std::path::PathBuf;

use ultron_myntra::{BOTS, bundle::Bundle, shadow};

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/myntra")
}

#[test]
fn every_golden_bundle_matches_python() {
    let mut seen = vec![];
    let mut entries: Vec<_> = std::fs::read_dir(golden_dir())
        .expect("golden folder")
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let b = Bundle::read(&path).expect("bundle");
        let report = shadow(&b).expect("shadow runs");
        let details: Vec<String> = report
            .checks
            .iter()
            .flat_map(|c| c.details.iter().map(move |d| format!("{}: {d}", c.name)))
            .chain(report.errors.iter().cloned())
            .collect();
        assert_eq!(report.differences(), 0, "{}: {details:#?}", path.display());
        assert!(
            report
                .checks
                .iter()
                .all(|c| c.compared > 0 || c.name.starts_with("opt:")),
            "{} compared nothing",
            path.display()
        );
        seen.push(b.bot().to_string());
    }
    for bot in BOTS {
        assert!(seen.iter().any(|s| s == bot), "no golden bundle for {bot}");
    }
}
