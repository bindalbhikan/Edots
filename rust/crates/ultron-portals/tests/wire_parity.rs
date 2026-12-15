//! Dry run of the Rust portal clients against the Python clients' own requests (rust/tools/golden_wire.py ->
//! rust/fixtures/golden/wire/<client>.json): each step runs on a replay of Python's made-up answers; every request
//! the Rust client builds must equal Python's (method, URL, headers, cookies, body), no call may be missed or added,
//! and each step must return what Python returned. Nothing goes on the network.

use std::path::PathBuf;
use std::sync::Arc;

use chrono::NaiveDate;
use serde_json::{Value, json};
use ultron_core::wire::{Replay, base64};

fn golden(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/golden/wire/{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).expect("golden")).expect("golden json")
}

fn b(data: &[u8]) -> Value {
    json!({"b64": base64(data)})
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("date")
}

/// What a step returned, as the golden writes it.
fn step<T, E: std::fmt::Display>(name: &str, got: Result<T, E>, as_json: impl Fn(T) -> Value) -> Value {
    match got {
        Ok(v) => json!({"step": name, "result": as_json(v)}),
        Err(e) => json!({"step": name, "error": e.to_string()}),
    }
}

fn check(name: &str, g: &Value, replay: &Replay, results: Vec<Value>) {
    let want = g["results"].as_array().expect("results");
    for (i, (w, r)) in want.iter().zip(results.iter()).enumerate() {
        assert_eq!(w, r, "{name} step {i} ({}) differs from Python", w["step"]);
    }
    assert_eq!(want.len(), results.len(), "{name}: number of steps");
    let diffs = replay.differences();
    assert!(
        diffs.is_empty(),
        "{name}: requests differ from Python's:\n{}",
        serde_json::to_string_pretty(&diffs).unwrap_or_default()
    );
}

#[test]
fn ajio_dry_run() {
    use ultron_portals::ajio::{AjioClient, AjioIds, pickup_payload, spf_payload};
    let g = golden("ajio");
    let st = &g["settings"];
    let text = |k: &str| st[k].as_str().unwrap_or_default().to_string();
    let ids = AjioIds {
        pob_ids: text("AJIO_POB_IDS").split(',').map(String::from).collect(),
        store_names: text("AJIO_STORE_NAMES")
            .split(',')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        sap_id: text("AJIO_SAP_ID"),
        contact_no: text("AJIO_CONTACT_NO"),
    };
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let mut c = AjioClient::new(replay.clone(), "seller@example.com", "made-up password", ids.clone());
    let windows = |v: Vec<(NaiveDate, NaiveDate, Vec<u8>)>| {
        Value::Array(
            v.iter()
                .map(|(a, z, x)| json!([a.to_string(), z.to_string(), b(x)]))
                .collect(),
        )
    };
    let mut out = vec![step("login", c.login(), |()| Value::Null)];
    out.push(step(
        "rtv_reports",
        c.rtv_reports(d(2026, 11, 1), d(2026, 12, 10), 30),
        windows,
    ));
    out.push(step(
        "credit_note_reports",
        c.credit_note_reports(d(2026, 12, 1), d(2026, 12, 9), 7),
        windows,
    ));
    out.push(step(
        "order_report",
        c.order_report(d(2026, 12, 1), d(2026, 12, 5)),
        |x| b(&x),
    ));
    out.push(step(
        "order_report_empty",
        c.order_report(d(2026, 12, 6), d(2026, 12, 7)),
        |x| b(&x),
    ));
    out.push(step("listings", c.listings("ACTIVE", 2), Value::Array));
    let brands = vec![
        ("B1".to_string(), "Brand One".to_string()),
        ("B2".to_string(), "Brand Two".to_string()),
    ];
    out.push(step("inventory_exports", c.inventory_exports(&brands, 20.0), |m| {
        Value::Object(m.iter().map(|(k, v)| (k.clone(), b(v))).collect())
    }));
    out.push(step(
        "ticket_list",
        c.ticket_list(d(2026, 12, 1), d(2026, 12, 14), 2),
        Value::Array,
    ));
    out.push(step(
        "ticket_details",
        c.ticket_details(&["T1".into(), "T2".into()]),
        Value::Array,
    ));
    out.push(step("comment_lost", c.comment("T1", "please check again"), |v| v));
    out.push(step("comment", c.comment("T3", "Hello"), |v| v));
    out.push(step(
        "attach",
        c.attach("T3", "proof.jpg", b"\xff\xd8made-up", "image/jpeg"),
        Value::Array,
    ));
    out.push(step("tickets_for_return", c.tickets_for_return("RO1"), Value::Array));
    out.push(step("return_order", c.return_order("RO2", "POB2"), |v| {
        v.unwrap_or(Value::Null)
    }));
    let ro = g["results"]
        .as_array()
        .and_then(|r| r.iter().find(|s| s["step"] == "return_order"))
        .expect("ro")["result"]
        .clone();
    let spf = spf_payload(
        &ids,
        &ro,
        &ro["returnOrderItems"][0],
        "SHORT_QUANTITY",
        "Made up",
        "POB2",
        "seller@example.com",
    );
    out.push(json!({"step": "spf_payload", "result": spf}));
    out.push(step("create_spf", c.create_spf(&spf), Value::String));
    out.push(step("create_spf_lost", c.create_spf(&spf), Value::String));
    let pick = pickup_payload(&ids, "O8", "Pickup not done", "Made up", "POB1", "seller@example.com");
    out.push(json!({"step": "pickup_payload", "result": pick}));
    out.push(step("create_ticket", c.create_ticket(&pick), Value::String));
    check("ajio", &g, &replay, out);
}

#[test]
fn live_wire_is_off_by_default() {
    // with ULTRON_RUST_LIVE unset (as in CI and every run until the owner turns it on) nothing leaves the machine
    if ultron_core::wire::live_on() {
        return;
    }
    let mut c = ultron_portals::ajio::AjioClient::new(
        Arc::new(ultron_core::wire::Live::new().expect("live")),
        "x",
        "y",
        Default::default(),
    );
    let err = c.login().expect_err("must refuse");
    assert!(err.to_string().contains("ULTRON_RUST_LIVE"), "{err}");
}

#[test]
fn erp_dry_run() {
    use ultron_portals::erp::{Erp, ErpIds, GRN_HEADERS, web_encrypt};
    let g = golden("erp");
    let st = &g["settings"];
    let num = |k: &str| st[k].as_str().unwrap_or_default().parse::<i64>().expect("id");
    let ids = ErpIds {
        api: st["ERP_API_URL"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string(),
        company_id: num("ERP_COMPANY_ID"),
        company_year_id: num("ERP_COMPANY_YEAR_ID"),
        branch_id: num("ERP_BRANCH_ID"),
    };
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let mut c = Erp::new(replay.clone(), "erp-user", "made-up pw", "UT-1", ids);
    let rows = |v: Vec<serde_json::Map<String, Value>>| Value::Array(v.into_iter().map(Value::Object).collect());
    let out = vec![
        json!({"step": "web_encrypt", "result": web_encrypt("made-up pw 12345")}),
        step("login", c.login(), |()| Value::Null),
        step("grn", c.grn(), rows),
        step("dispatch", c.dispatch(), rows),
        step("packed", c.packed("myntra", d(2026, 12, 1)), rows),
        step("missing_fields", c.report(99, &GRN_HEADERS, &[]), rows),
    ];
    check("erp", &g, &replay, out);
}

#[test]
fn srm_dry_run() {
    use ultron_portals::srm::{Srm, payment_rows};
    let g = golden("srm");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let mut c = Srm::new(replay.clone(), "vendor-user", "made up pw");
    let out = vec![
        step("login", c.login(), |()| Value::Null),
        step("statement", c.statement(d(2026, 11, 1), d(2026, 12, 14)), Value::Array),
        step("payment_rows", c.statement(d(2026, 12, 1), d(2026, 12, 2)), |v| {
            Value::Array(payment_rows(&v))
        }),
    ];
    check("srm", &g, &replay, out);
}

#[test]
fn slikk_dry_run() {
    use std::time::Duration;
    use ultron_core::wire::Wire;
    use ultron_portals::slikk::{Slikk, SlikkSettings, client, expires, login, otp_in, units_by_day};
    let g = golden("slikk");
    let st = &g["settings"];
    let text = |k: &str| st[k].as_str().unwrap_or_default().to_string();
    let settings = SlikkSettings {
        dashboard_url: text("DASHBOARD_URL"),
        dashboard_token: text("DASHBOARD_TOKEN"),
        company_id: None,
        mobile: text("SLIKK_MOBILE"),
    };
    let now = chrono::DateTime::parse_from_rfc3339(&text("now")).expect("now");
    let sms: Vec<Vec<String>> = vec![
        vec![
            "12/15/2026 07:58:30".into(),
            "VM-SLKCLB-T".into(),
            "USE OTP: 111111 to log into your Slikk account".into(),
        ],
        vec![
            "12/15/2026 08:00:20".into(),
            "VM-SLKCLB-T".into(),
            "USE OTP: 246810 to log into your Slikk account".into(),
        ],
        vec![
            "15/12/2026 08:00:10".into(),
            "AD-OTHER".into(),
            "OTP: 999999 for your bank".into(),
        ],
        vec!["bad".into(), "x".into()],
    ];
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let wire: Arc<dyn Wire> = replay.clone();
    let mut polls = 0;
    let new_login = || {
        let rows = sms.clone();
        let mut sheet = move || {
            polls += 1;
            Ok(if polls == 1 { vec![] } else { rows.clone() })
        };
        login(
            &wire,
            &settings,
            "device-1",
            now,
            Duration::from_secs(180),
            Duration::from_secs(10),
            &mut sheet,
        )
    };
    let since = chrono::DateTime::parse_from_rfc3339("2026-12-15T07:59:00+05:30").expect("since");
    let first = text("first_token");
    let out = vec![
        step("expires", expires(&first).ok_or("no exp"), |t| {
            json!(t.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
        }),
        step("otp_in", otp_in(&sms, since).ok_or("no otp"), Value::String),
        step(
            "client_saved",
            client(&wire, &settings, now, new_login).and_then(|mut s| s.company_id()),
            |c| json!(c),
        ),
        step("client_refused", client(&wire, &settings, now, new_login), |s| {
            json!(format!("Bearer {}", s.token()))
        }),
        step("client_expired", client(&wire, &settings, now, new_login), |s| {
            json!(format!("Bearer {}", s.token()))
        }),
        step(
            "units_by_day",
            units_by_day(
                &mut Slikk::new(wire.clone(), "new-access", None),
                &[d(2026, 12, 10), d(2026, 12, 11)],
                d(2026, 12, 15),
            ),
            |u| Value::Object(u.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect()),
        ),
    ];
    check("slikk", &g, &replay, out);
}

#[test]
fn omsguru_returns_dry_run() {
    use ultron_portals::omsguru::OmsGuruError;
    use ultron_portals::omsguru::returns::{Orders, ReturnLookup, myntra_statuses, parse_order_page};
    struct Fake<'a>(&'a Value);
    impl Orders for Fake<'_> {
        fn search(&self, term: &str, kind: &str) -> Result<Vec<String>, OmsGuruError> {
            if term == "BAD" {
                return Err(OmsGuruError::Failed("search failed".into()));
            }
            let hits = self.0["search"][format!("{term}|{kind}")]
                .as_array()
                .cloned()
                .unwrap_or_default();
            Ok(hits.iter().filter_map(|h| h.as_str().map(String::from)).collect())
        }
        fn order_page(&self, order_id: &str) -> Result<String, OmsGuruError> {
            Ok(self.0["pages"][order_id].as_str().unwrap_or_default().to_string())
        }
        fn workers(&self) -> usize {
            3
        }
    }
    let g = golden("omsguru_returns");
    let st = &g["settings"];
    let fake = Fake(st);
    let mut out = Vec::new();
    let mut ids: Vec<&String> = st["pages"].as_object().expect("pages").keys().collect();
    ids.sort();
    for oid in ids {
        let page = st["pages"][oid].as_str().unwrap_or_default();
        out.push(step(&format!("page {oid}"), parse_order_page(page), |(i, o)| {
            json!([i, o])
        }));
    }
    let returns = st["returns"].as_array().cloned().expect("returns");
    let look = ReturnLookup::new(&fake);
    for (i, ret) in returns.iter().enumerate() {
        out.push(step(&format!("lookup {i}"), look.lookup(ret), |f| json!(f)));
    }
    let (found, failed) = ReturnLookup::new(&fake).lookup_many(&returns, |l, r| l.lookup(r));
    out.push(step("lookup_many", Ok::<_, String>(()), |()| {
        json!([found.iter().map(|(r, f)| json!([r, f])).collect::<Vec<_>>(), failed])
    }));
    let wanted: Vec<(String, Value)> = st["myntra"]
        .as_object()
        .expect("myntra")
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let (statuses, unread, notes) = myntra_statuses(&ReturnLookup::new(&fake), &wanted);
    out.push(step("myntra", Ok::<_, String>(statuses), |s| json!(s)));
    out.push(step("myntra_unread", Ok::<_, String>(unread), |u| json!(u)));
    out.push(step("myntra_notes", Ok::<_, String>(notes), |n| json!(n)));
    let replay = Replay::new(&g["calls"]).expect("replay");
    check("omsguru_returns", &g, &replay, out);
}

#[test]
fn myntra_api_dry_run() {
    use ultron_portals::myntra_api::{MyntraApi, borrowed_token};
    let g = golden("myntra_api");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let api = MyntraApi::new(
        replay.clone(),
        "made-up-token",
        "C45111W17453",
        "https://api.example.com/",
    )
    .expect("api");
    let ids: Vec<String> = ["S1", "S2", "S3", "S4", "S 5/x"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let mut out = vec![
        step(
            "too_wide",
            api.order_list_page("PK", d(2026, 11, 1), d(2026, 11, 20), 0),
            |v| v,
        ),
        step(
            "open_lines",
            api.open_lines(d(2026, 12, 1), d(2026, 12, 10), &["PK", "SH"], 3),
            Value::Array,
        ),
        step("lines_of", api.lines_of(&ids, 3, true), Value::Array),
        step("packet", api.packet("P/1 2"), |v| v),
        step("invoice", api.invoice_details("P9"), |v| v),
        step(
            "recon",
            api.return_recon(d(2026, 12, 1), d(2026, 12, 5), "CUSTOMER_RETURN", &[], 0),
            |v| v,
        ),
    ];
    let pages = &g["settings"]["channel_pages"];
    let now = chrono::Local::now().naive_local();
    for account in ["main", "DBCC", "FMCC", "EXIM", "NOPE"] {
        let got = borrowed_token(account, "", now, |url| {
            let cid = url.split('/').rev().nth(2).unwrap_or_default();
            Ok(pages[cid].as_str().unwrap_or_default().to_string())
        });
        out.push(step(&format!("token {account}"), got, Value::String));
    }
    check("myntra_api", &g, &replay, out);
}

#[test]
fn myntra_ads_dry_run() {
    use ultron_core::wire::Wire;
    use ultron_portals::myntra_ads::{
        AdsSettings, MyntraAds, VIEW_CAMPAIGN, VIEW_STYLE, connect, day_of, ms, num, parse_cookies,
    };
    use ultron_portals::util::Fields;
    let g = golden("myntra_ads");
    let st = &g["settings"];
    let text = |k: &str| st[k].as_str().unwrap_or_default().to_string();
    let settings = AdsSettings {
        dashboard_url: text("DASHBOARD_URL"),
        dashboard_token: text("DASHBOARD_TOKEN"),
        session_json: String::new(),
    };
    let now = chrono::DateTime::parse_from_rfc3339(&text("now")).expect("now");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let wire: Arc<dyn Wire> = replay.clone();
    let fields = |f: Fields| Value::Object(f.0.into_iter().map(|(k, v)| (k, json!(v))).collect());
    let ok = |v: Value| Ok::<_, String>(v);
    let acc_json = |a: &ultron_portals::myntra_ads::AdAccount| json!([a.ad_account, a.business, a.name, a.brands]);
    let mut out = vec![
        step(
            "parse_curl",
            ok(fields(parse_cookies(
                "curl 'x' -b 'erp.rt=R; session=S; x=1' -H 'a: b'",
            ))),
            |v| v,
        ),
        step(
            "parse_lines",
            ok(fields(parse_cookies(
                "accept\n*/*\ncookie\n  erp.at=T; _xsrf=Q\nreferer\nx",
            ))),
            |v| v,
        ),
        step(
            "parse_header",
            ok(fields(parse_cookies("Cookie: session=Z; erp.at=Y"))),
            |v| v,
        ),
        step(
            "ms",
            ok(json!([ms(d(2026, 12, 1), false), ms(d(2026, 12, 1), true)])),
            |v| v,
        ),
        step(
            "day_of",
            ok(json!(
                [day_of(&json!(1764527400000i64)), day_of(&json!("1764613799999"))]
                    .iter()
                    .map(|d| d.map(|d| d.to_string()))
                    .collect::<Vec<_>>()
            )),
            |v| v,
        ),
        step(
            "num",
            ok(json!([
                num(&json!("91027")),
                num(&json!(3)),
                num(&json!({"total": "2.5", "direct": 1})),
                num(&json!("")),
                num(&Value::Null),
                num(&json!({"direct": 1}))
            ])),
            |v| v,
        ),
        step(
            "expired",
            MyntraAds::new(wire.clone(), &Fields(vec![("session".into(), "GONE".into())])).and_then(|mut a| a.boot()),
            |_| Value::Null,
        ),
        step(
            "no_login",
            MyntraAds::new(wire.clone(), &Fields(vec![("erp.rt".into(), "R".into())])),
            |_| Value::Null,
        ),
    ];
    let ads = connect(&wire, &settings, now).expect("connect");
    let acc = ads.accounts[0].clone();
    out.push(step(
        "accounts",
        ok(json!(ads.accounts.iter().map(acc_json).collect::<Vec<_>>())),
        |v| v,
    ));
    out.push(step("cookies", ok(fields(ads.cookies())), |v| v));
    out.push(step("details", ads.details(&acc), |a| acc_json(&a)));
    out.push(step(
        "summary",
        ads.summary(&acc, d(2026, 12, 1), d(2026, 12, 7)),
        |v| v,
    ));
    out.push(step(
        "campaigns",
        ads.report(&acc, VIEW_CAMPAIGN, d(2026, 12, 1), d(2026, 12, 7), &[]),
        Value::Array,
    ));
    out.push(step(
        "styles",
        ads.report(
            &acc,
            VIEW_STYLE,
            d(2026, 12, 1),
            d(2026, 12, 7),
            &[("campaign_id", json!(42)), ("ad_group_id", json!("g7"))],
        ),
        Value::Array,
    ));
    out.push(step("wallet", ads.wallet(&acc), |v| v));
    out.push(step("cards", ads.action_cards(&acc), Value::Array));
    check("myntra_ads", &g, &replay, out);
}

#[test]
fn flipkart_dry_run() {
    use ultron_portals::flipkart::FlipkartClient;
    let g = golden("flipkart");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let now = chrono::NaiveDateTime::parse_from_str(g["settings"]["now"].as_str().expect("now"), "%Y-%m-%dT%H:%M:%S")
        .expect("now");
    let map = |m: serde_json::Map<String, Value>| Value::Object(m);
    let days = |m: std::collections::BTreeMap<NaiveDate, i64>| {
        Value::Object(m.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect())
    };
    let file = |(name, data): (String, Vec<u8>)| json!([name, b(&data)]);
    let mut bad = FlipkartClient::new(replay.clone(), "bad@example.com", "made-up password");
    let mut out = vec![step("login refused", bad.login(3), |()| Value::Null)];
    let mut c = FlipkartClient::new(replay.clone(), "seller@example.com", "made-up password");
    out.push(step("login", c.login(3), |()| Value::Null));
    out.push(step("earn_more", c.earn_more(d(2026, 11, 1), d(2026, 11, 30)), |m| {
        json!(m)
    }));
    out.push(step(
        "fbf_units",
        c.fbf_units(&[d(2026, 12, 1), d(2026, 12, 2)], &[]),
        |(g, x)| json!([days(g), days(x)]),
    ));
    out.push(step(
        "sales report",
        c.report("Sales Report", d(2026, 12, 1), d(2026, 12, 7), 45, 30, None),
        file,
    ));
    out.push(step(
        "returns report",
        c.report("Returns", d(2026, 12, 1), d(2026, 12, 7), 45, 30, Some(d(2026, 12, 1))),
        file,
    ));
    out.push(step(
        "quota",
        c.report("Tax Invoice", d(2026, 12, 1), d(2026, 12, 7), 45, 30, None),
        file,
    ));
    out.push(step(
        "not ready",
        c.report("Stock", d(2026, 12, 1), d(2026, 12, 7), 0, 30, None),
        file,
    ));
    out.push(step("changed", c.report_requests(1, Some("Bad")), Value::Array));
    c.list_max = 3;
    out.push(step("listings", c.listings("ACTIVE", 2, true), Value::Array));
    out.push(json!({"step": "last_count", "result": c.last_count}));
    out.push(step("listings none", c.listings("INACTIVE", 2, true), Value::Array));
    out.push(step("listings partial", c.listings("INACTIVE", 2, false), Value::Array));
    out.push(step(
        "listings over",
        c.listings("INACTIVATED_BY_FLIPKART", 2, true),
        Value::Array,
    ));
    let items = [
        json!({"listing_id": "L1", "service_profile": "FBF"}),
        json!({"listing_id": "L2", "service_profile": null}),
        json!({"listing_id": "L3"}),
    ];
    out.push(step("stock", c.stock(&items, 2), map));
    out.push(step("stock refused", c.stock(&[json!({"listing_id": "L9"})], 200), map));
    out.push(step("tier", c.tier(), Value::String));
    let calc = [
        json!({"listing_id": "L1", "selling_price": 999}),
        json!({"listing_id": "L2", "type": "reverse", "settlement_value": 500}),
        json!({"listing_id": "L3", "selling_price": 1}),
    ];
    out.push(step("calculator", c.calculator(&calc, "silver", 2), map));
    out.push(step("rate_card", c.rate_card("FSN1", "silver", "NON_FBF", now), map));
    out.push(step("price_history", c.price_history("L1", "esp"), |v| v));
    out.push(step("price_history refused", c.price_history("L2", "ssp"), |v| v));
    out.push(step(
        "update",
        c.update_settlement("SKU 1/A", "FSN1", &json!(1299.0), 899, 650, "Made Up Seller"),
        |v| v,
    ));
    out.push(step(
        "update no answer",
        c.update_settlement("SKU2", "FSN2", &json!(999), 500, 400, "Made Up Seller"),
        |v| v,
    ));
    out.push(step("seller_name", c.seller_name(), Value::String));
    check("flipkart", &g, &replay, out);
}

#[test]
fn omsguru_stock_dry_run() {
    use ultron_portals::omsguru::stock::{OmsStock, import_csv};
    use ultron_portals::util::py_quote;
    let g = golden("omsguru_stock");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let now = chrono::NaiveDateTime::parse_from_str(g["settings"]["now"].as_str().expect("now"), "%Y-%m-%dT%H:%M:%S")
        .expect("now");
    let lines = |v: Vec<((String, String), i64)>| {
        Value::Object(
            v.into_iter()
                .map(|((rack, sku), n)| (format!("({}, {})", py_quote(&rack), py_quote(&sku)), json!(n)))
                .collect(),
        )
    };
    let bad = OmsStock::new(replay.clone(), "bad@example.com", "made-up password", "");
    let mut out = vec![step("login refused", bad.login(), |()| Value::Null)];
    let c = OmsStock::new(replay.clone(), "bot@example.com", "made-up password", "");
    out.push(step("login", c.login(), |()| Value::Null));
    out.push(step("rack_stock", c.rack_stock("a1"), |m| json!(m)));
    out.push(step("rack changed", c.rack_stock("A1"), |m| json!(m)));
    out.push(step("rack short", c.rack_stock("A1"), |m| json!(m)));
    out.push(step("rack logged out", c.rack_stock("A1"), |m| json!(m)));
    let qty = |v: &[(&str, i64)]| v.iter().map(|(k, n)| ((*k).to_string(), *n)).collect::<Vec<_>>();
    out.push(json!({"step": "import_csv", "result": b(&import_csv("W1", "A1", "ADD",
        &qty(&[("SKU-1", 5), ("SKU,9", 1), ("SKU \"3\"", 2)])))}));
    out.push(step("not running", c.import_running(now, 30), |x| json!(x)));
    out.push(step("running", c.import_running(now, 30), |x| json!(x)));
    out.push(step(
        "running import",
        c.run_import("stock.csv", b"a,b\r\n", 10.0, now),
        |x| json!(x),
    ));
    out.push(step("no time", c.import_running(now, 30), |x| json!(x)));
    out.push(step(
        "held import",
        c.run_import("stock.csv", b"a,b\r\n", 10.0, now),
        |x| json!(x),
    ));
    let data = import_csv("W1", "A1", "ADD", &qty(&[("SKU-1", 5), ("SKU,9", 1)]));
    out.push(step(
        "run_import",
        c.run_import("stock A1.csv", &data, 10.0, now),
        |x| json!(x),
    ));
    out.push(step("putaways", c.putaways(), |x| json!(x)));
    out.push(step("putaway_lines", c.putaway_lines("12"), lines));
    out.push(step("putaway_lines missing", c.putaway_lines("404"), lines));
    out.push(step("complete_putaway", c.complete_putaway("12"), |()| Value::Null));
    out.push(step("complete again", c.complete_putaway("13"), |()| Value::Null));
    check("omsguru_stock", &g, &replay, out);
}

#[test]
fn services_dry_run() {
    use ultron_core::wire::Wire;
    use ultron_portals::services::{
        GitHub, Phone, Worker, myntra_session_read, myntra_session_save, publish, whatsapp,
    };
    let g = golden("services");
    let replay = Arc::new(Replay::new(&g["calls"]).expect("replay"));
    let wire: Arc<dyn Wire> = replay.clone();
    let now = chrono::NaiveDateTime::parse_from_str(g["settings"]["now"].as_str().expect("now"), "%Y-%m-%dT%H:%M:%S")
        .expect("now");
    let now_ms = g["settings"]["time"].as_f64().expect("time") * 1000.0;
    let w = Worker {
        url: g["settings"]["worker"].as_str().expect("worker").into(),
        token: "made-up-token".into(),
    };
    let flag = |name: &str, x: bool| json!({"step": name, "result": x});
    let mut out = vec![
        flag(
            "publish",
            publish(
                &wire,
                &w,
                "morning",
                &json!({"units": 12, "label": "Mon ✓", "published_at": "old"}),
                now,
            ),
        ),
        flag(
            "publish refused",
            publish(&wire, &w, "broken", &json!({"units": 1}), now),
        ),
    ];
    let p = Phone::new(&wire, w.clone());
    out.push(step("phone status", p.status(), |v| v));
    out.push(step("phone online", p.online(now_ms, 20.0), |x| json!(x)));
    let items = json!(["S1", "S2"]);
    out.push(step(
        "run_job",
        p.run_job("myntra_style", &items, 5.0, 20.0, "a1b2c3d4e5", now_ms),
        |v| v,
    ));
    out.push(step(
        "run_job late",
        p.run_job("myntra_style", &items, 5.0, 20.0, "f6a7b8c9d0", now_ms),
        |v| v,
    ));
    out.push(step(
        "run_job gone",
        p.run_job("gone", &json!([1]), 1.0, 20.0, "0123456789", now_ms),
        |v| v,
    ));
    out.push(step(
        "run_job slow",
        p.run_job("slow", &json!([1]), 1.0, 25.0, "9876543210", now_ms),
        |v| v,
    ));
    out.push(step(
        "run_job offline",
        p.run_job("never", &json!([1]), 1.0, 25.0, "x", now_ms),
        |v| v,
    ));
    out.push(step(
        "run_job bad wait",
        p.run_job("never", &json!([1]), 0.0, 20.0, "x", now_ms),
        |v| v,
    ));
    out.push(flag(
        "whatsapp",
        whatsapp(
            &wire,
            "+910000000000",
            "made-up-key",
            "Morning report: 12 units & 3 returns",
        ),
    ));
    out.push(flag(
        "whatsapp long",
        whatsapp(&wire, "+910000000000", "made-up-key", &"line \n".repeat(300)),
    ));
    out.push(flag("whatsapp refused", whatsapp(&wire, "+910000000000", "bad", "x")));
    out.push(json!({"step": "myntra read", "result": myntra_session_read(&wire, &w, "MAIN")}));
    out.push(json!({"step": "myntra read none", "result": myntra_session_read(&wire, &w, "DBCC")}));
    let cookies = [json!({"name": "at", "value": "made-up 2", "domain": "partnersapi.myntrainfo.com", "expires": 1})];
    out.push(flag(
        "myntra save",
        myntra_session_save(&wire, &w, &cookies, "MAIN", now),
    ));
    out.push(flag(
        "myntra save refused",
        myntra_session_save(&wire, &w, &cookies, "FMCC", now),
    ));
    out.push(flag(
        "myntra save nothing",
        myntra_session_save(&wire, &w, &[], "MAIN", now),
    ));
    let ist = chrono::FixedOffset::east_opt(19800).expect("ist");
    let gh = GitHub::new(&wire, g["settings"]["repo"].as_str().expect("repo"), "made-up-gh", ist);
    out.push(step("workflows", gh.workflows(), Value::Object));
    out.push(step("runs", gh.runs("ajio-tat.yml", 150), Value::Array));
    out.push(step("run", gh.run(77), |v| v));
    out.push(step("run missing", gh.run(404), |v| v));
    out.push(step("jobs", gh.jobs(77), |v| v));
    let inputs = json!({"days": 3, "fresh": true, "note": null});
    out.push(step(
        "dispatch",
        gh.dispatch("ajio-tat.yml", inputs.as_object().expect("inputs"), "main"),
        |()| Value::Null,
    ));
    out.push(step(
        "dispatch refused",
        gh.dispatch("missing.yml", &serde_json::Map::new(), "dev"),
        |()| Value::Null,
    ));
    out.push(step("rerun", gh.rerun_failed(77), |()| Value::Null));
    out.push(step("rerun refused", gh.rerun_failed(78), |()| Value::Null));
    check("services", &g, &replay, out);
}
