//! The Rust OMSGuru client gives the Python client's answers (rust/fixtures/golden/omsguru.json, written by
//! rust/tools/golden.py from the made-up pages in rust/fixtures/omsguru/). The client cases run the real client
//! against a local server that serves those pages, so its paging, retries and checks are tested too.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use chrono::NaiveDate;
use serde_json::{Value, json};
use ultron_core::retry::Policy;
use ultron_portals::omsguru::{Client, parse};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn page(name: &str) -> String {
    std::fs::read_to_string(fixtures().join("omsguru").join(name)).expect("fixture page")
}

fn golden() -> Value {
    let text = std::fs::read_to_string(fixtures().join("golden/omsguru.json")).expect("golden file");
    serde_json::from_str(&text).expect("golden json")
}

/// A local server: GET path (no query) -> page text ("" when missing); every POST answers `post`.
fn serve(pages: &[(&str, String)], post: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let pages: HashMap<String, String> = pages.iter().map(|(p, t)| ((*p).to_string(), t.clone())).collect();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut reader = BufReader::new(s.try_clone().expect("clone"));
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                continue;
            }
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; length];
            let _ = reader.read_exact(&mut body);
            let mut parts = first.split_whitespace();
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let path = target.split('?').next().unwrap_or("");
            let text = if method == "POST" {
                post.clone()
            } else {
                pages.get(path).cloned().unwrap_or_default()
            };
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    base
}

fn client(pages: &[(&str, String)], post: &str) -> Client {
    let base = serve(pages, post.to_string());
    let mut c = Client::new("someone@example.com", "x", "").expect("client");
    c.base = base;
    c.delay = std::time::Duration::ZERO;
    c.policy = Policy::backoff(7, 0.0, 0.0);
    c
}

#[test]
fn order_pages() {
    let g = golden();
    for (name, oid) in [
        ("order_shipped.html", "7001"),
        ("order_pending.html", "7002"),
        ("order_bare.html", "7003"),
        ("login_page.html", "7004"),
    ] {
        let want = &g["order_pages"][name];
        match parse::order_page(&page(name), oid) {
            Ok((orders, history)) => assert_eq!(json!({"orders": orders, "history": history}), *want, "{name}"),
            Err(e) => assert!(want.get("error").is_some(), "{name}: Rust failed ({e}), Python did not"),
        }
    }
}

#[test]
fn list_window() {
    let g = golden();
    let c = client(
        &[
            ("/orders", page("list_page.html")),
            ("/orders/index/page:2", page("list_last_page.html")),
        ],
        "",
    );
    let day = |d| {
        NaiveDate::from_ymd_opt(2026, 12, d)
            .and_then(|x| x.and_hms_opt(0, 0, 0))
            .expect("day")
    };
    let ids = c.list_orders(day(1), day(8), &["21".into()]).expect("list");
    assert_eq!(json!(ids), g["list_window"]);

    let c = client(&[("/orders", page("list_no_warehouse.html"))], "");
    assert!(c.list_orders(day(1), day(2), &[]).is_err());
    assert!(g["list_no_warehouse"].get("error").is_some());
}

#[test]
fn small_readers() {
    let g = golden();
    for (name, want) in g["records"].as_object().expect("records") {
        assert_eq!(json!(parse::records(&page(name))), *want, "{name}");
    }
    assert_eq!(
        json!(parse::sla_column(&page("list_page.html")).expect("sla")),
        g["sla_column"]
    );
    for (name, want) in g["warehouses"].as_object().expect("warehouses") {
        let c = client(&[("/orders", page(name))], "");
        assert_eq!(json!(c.warehouses().expect("warehouses")), *want, "{name}");
    }
    for (text, want) in g["item_status"].as_object().expect("statuses") {
        assert_eq!(json!(parse::item_status(text)), *want, "{text}");
    }
    let t = |y, m, d, h, mi| {
        NaiveDate::from_ymd_opt(y, m, d)
            .and_then(|x| x.and_hms_opt(h, mi, 0))
            .expect("time")
    };
    let filters = [
        parse::order_filter(
            t(2026, 12, 1, 0, 0),
            t(2026, 12, 8, 13, 30),
            &["12".into(), "34".into()],
        ),
        parse::order_filter(t(2026, 1, 9, 0, 5), t(2026, 1, 9, 12, 0), &[]),
    ];
    assert_eq!(json!(filters), g["order_filter"]);
}

#[test]
fn channels_and_listings() {
    let g = golden();
    let every = client(&[("/channel_companies/index/4", page("channels.html"))], "");
    assert_eq!(json!(every.channels(true).expect("channels")), g["channels_every"]);
    assert_eq!(json!(every.channels(false).expect("channels")), g["channels_active"]);
    let first = client(&[("/channel_companies", page("channels_first_tab.html"))], "");
    assert_eq!(json!(first.channels(true).expect("channels")), g["channels_first_tab"]);

    let failed = client(&[("/channel_listings/index/2", page("failed.html"))], "");
    assert_eq!(json!(failed.failed_listings().expect("failed")), g["failed_listings"]);
    let unmanaged = client(&[("/channel_listings/index/0", page("unmanaged.html"))], "");
    assert_eq!(
        json!(unmanaged.unmanaged_listings().expect("unmanaged")),
        g["unmanaged_listings"]
    );
}

#[test]
fn push_and_search() {
    let g = golden();
    let edit = "/channel_companies/edit/21";
    let ok = client(&[(edit, page("push_before.html"))], &page("push_after.html"));
    assert_eq!(json!(ok.push_inventory("21").expect("push")), g["push"]["ok"]);
    let bad = client(&[(edit, page("push_before.html"))], &page("push_after_error.html"));
    assert!(bad.push_inventory("21").is_err());

    let hits = std::fs::read_to_string(fixtures().join("omsguru/search_awb.json")).expect("hits");
    let search = client(&[("/orders/general_search", hits)], "");
    assert_eq!(json!(search.search("AWB123", "AWB").expect("awb")), g["search"]["AWB"]);
    assert_eq!(
        json!(search.search("AWB123", "ORDER").expect("order")),
        g["search"]["ORDER"]
    );
    let empty = client(&[("/orders/general_search", "  ".into())], "");
    assert_eq!(json!(empty.search("x", "AWB").expect("empty")), g["search"]["empty"]);
    let html = client(&[("/orders/general_search", "<html>".into())], "");
    assert!(html.search("x", "AWB").is_err());
}

#[test]
fn search_many_keeps_term_order_and_names_failures() {
    let hits = std::fs::read_to_string(fixtures().join("omsguru/search_awb.json")).expect("hits");
    let mut c = client(&[("/orders/general_search", hits)], "");
    c.workers = 3;
    let terms: Vec<String> = ["AWB123", "AWB123", "", "AWB123"]
        .iter()
        .map(|t| t.to_string())
        .collect();
    let (ids, errors) = c.search_many(&terms, "ORDER");
    assert_eq!(json!(ids), golden()["search"]["ORDER"], "ids once each, in order");
    assert!(errors.is_empty(), "{errors:?}");

    let mut bad = client(&[("/orders/general_search", "<html>".into())], "");
    bad.workers = 2;
    let (ids, errors) = bad.search_many(&["A1".to_string(), "A2".to_string()], "AWB");
    assert!(ids.is_empty());
    assert_eq!(errors.len(), 2);
    assert!(
        errors[0].starts_with("search A1:") && errors[1].starts_with("search A2:"),
        "{errors:?}"
    );
}
