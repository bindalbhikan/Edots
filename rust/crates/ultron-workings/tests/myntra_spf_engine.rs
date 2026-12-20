//! The Myntra SPF master build against the Python engine on the made-up work folder of
//! rust/tools/myntra_spf_fixtures.py: two builds as the bot runs them (the TICKETS rows read now, then OMSGuru's
//! statuses too), every cell of the master and the data file (values, formulas and their saved values) and the files
//! left in input/ the same.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde_json::Value;
use ultron_workings::myntra_spf::engine::{Engine, Opts, detail_of};
use ultron_workings::myntra_spf::tickets::ItemResult;
use ultron_workings::myntra_spf::{book, sjit};

fn unb64(s: &str) -> Vec<u8> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| *c != b'=' && !c.is_ascii_whitespace()) {
        let v = T.iter().position(|x| *x == c).expect("base64") as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

fn left(root: &Path) -> Vec<String> {
    fn go(d: &Path, root: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                go(&p, root, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    if root.exists() {
        go(root, root, &mut out);
    }
    out.sort();
    out
}

#[test]
fn builds_like_python() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/myntra_spf_engine.json");
    let spec: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path();
    for (name, b64) in spec["start"].as_object().unwrap() {
        std::fs::write(work.join(name), unb64(b64.as_str().unwrap())).unwrap();
    }
    for (rel, f) in spec["inputs"].as_object().unwrap() {
        let p = work.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, unb64(f["b64"].as_str().unwrap())).unwrap();
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(f["mtime"].as_f64().unwrap());
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }
    let today = chrono::NaiveDate::parse_from_str(spec["today"].as_str().unwrap(), "%Y-%m-%d").unwrap();
    let details: Vec<_> = spec["details"].as_array().unwrap().iter().map(detail_of).collect();
    let oms: HashMap<(String, String), String> = spec["oms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                (r[0].as_str().unwrap().into(), r[1].as_str().unwrap().into()),
                r[2].as_str().unwrap().into(),
            )
        })
        .collect();
    let mut bad = Vec::new();
    for (n, build) in spec["builds"].as_array().unwrap().iter().enumerate() {
        let opts = Opts {
            today,
            oms: if n == 0 { HashMap::new() } else { oms.clone() },
            details: details.clone(),
        };
        Engine::new(work, opts).build().unwrap();
        for (key, file) in [
            ("master", "MYNTRA SPF MASTER.xlsx"),
            ("data", "MYNTRA SPF BOT DATA.xlsx"),
        ] {
            let py = tmp.path().join(format!("python-{n}-{file}"));
            std::fs::write(&py, unb64(build[key].as_str().unwrap())).unwrap();
            for d in book::differences(&py, &work.join(file), 40).unwrap() {
                bad.push(format!(
                    "build {n} {file} {}!R{}C{}: python {:?} rust {:?}",
                    d.0,
                    d.1 + 1,
                    d.2 + 1,
                    d.3,
                    d.4
                ));
            }
        }
        let want: Vec<String> = build["left"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect();
        let got = left(&work.join("input"));
        if want != got {
            bad.push(format!("build {n} files left: python {want:?} rust {got:?}"));
        }
    }
    // the SJIT / FBM master on the last build
    let sj = &spec["sjit"];
    let rel = sj["report"][0].as_str().unwrap();
    std::fs::create_dir_all(work.join(rel).parent().unwrap()).unwrap();
    std::fs::write(work.join(rel), unb64(sj["report"][1].as_str().unwrap())).unwrap();
    let tickets: BTreeMap<String, Vec<Value>> = serde_json::from_value(sj["tickets"].clone()).unwrap();
    let mut out: BTreeMap<String, sjit::Out> = BTreeMap::new();
    for (a, o) in sj["out"].as_object().unwrap() {
        let mut x = sjit::Out::default();
        for (k, v) in o["reasons"].as_object().unwrap() {
            x.reasons.insert(k.clone(), v.as_str().unwrap().into());
        }
        for (k, v) in o["results"].as_object().unwrap() {
            x.results.insert(k.clone(), ItemResult::from_json(v));
        }
        out.insert(a.clone(), x);
    }
    let mut prev: Option<std::path::PathBuf> = None;
    for (n, b) in sj["builds"].as_array().unwrap().iter().enumerate() {
        let why = b["why"].as_str().unwrap();
        let dest = work.join(format!("sjit_{n}")).join(sjit::SJIT_MASTER);
        let none = BTreeMap::new();
        let stats = sjit::build(
            &work.join("MYNTRA SPF MASTER.xlsx"),
            work,
            today,
            &tickets,
            if why.is_empty() { &out } else { &none },
            prev.as_deref(),
            &dest,
            why,
        )
        .unwrap();
        let want: Vec<(String, usize, usize, usize)> = b["stats"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(a, x)| {
                (
                    a.clone(),
                    x["rows"].as_u64().unwrap() as usize,
                    x["eligible"].as_u64().unwrap() as usize,
                    x["claims"].as_u64().unwrap() as usize,
                )
            })
            .collect();
        let mut got = stats.clone();
        got.sort();
        let mut want = want;
        want.sort();
        if got != want {
            bad.push(format!("sjit build {n} stats: python {want:?} rust {got:?}"));
        }
        for (key, file) in [("master", sjit::SJIT_MASTER), ("data", sjit::SJIT_DATA)] {
            let py = tmp.path().join(format!("python-sjit-{n}-{file}"));
            std::fs::write(&py, unb64(b[key].as_str().unwrap())).unwrap();
            for d in book::differences(&py, &dest.with_file_name(file), 40).unwrap() {
                bad.push(format!(
                    "sjit build {n} {file} {}!R{}C{}: python {:?} rust {:?}",
                    d.0,
                    d.1 + 1,
                    d.2 + 1,
                    d.3,
                    d.4
                ));
            }
        }
        prev = Some(dest);
    }
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}
