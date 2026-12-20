//! The Rust AJIO TAT rules give what a whole Python run gave on made-up orders (rust/fixtures/golden/ajio_tat.json,
//! written by rust/tools/golden_ajio_tat.py): the master cell by cell, the ticket decisions, the Telegram texts.

use std::path::Path;

use ultron_workings::ajio_tat::{bundle::Bundle, shadow};

fn golden() -> Bundle {
    Bundle::read(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/golden/ajio_tat.json"
    )))
    .expect("golden bundle")
}

#[test]
fn shadow_run_matches_python() {
    let report = shadow::compare(&golden()).expect("compare");
    let differing: Vec<String> = report
        .checks
        .iter()
        .filter(|c| !c.same)
        .map(|c| format!("{}: {}\n{:#}", c.name, c.summary, c.detail))
        .collect();
    assert!(differing.is_empty(), "{}", differing.join("\n\n"));
    assert!(report.checks.len() >= 10, "{} checks", report.checks.len());
}

#[test]
fn a_changed_answer_shows_as_a_difference() {
    let mut b = golden();
    let report = b.raw.get_mut("telegram_report").expect("report");
    *report = serde_json::Value::String(format!("{}\nmore", report.as_str().expect("text")));
    if let Some(serde_json::Value::Object(f)) = b.raw.get_mut("final")
        && let Some(serde_json::Value::Array(rows)) = f.get_mut("rows")
        && let Some(serde_json::Value::Array(row)) = rows.first_mut()
    {
        row[4] = serde_json::Value::String("SOMEONE ELSE".into());
    }
    let report = shadow::compare(&b).expect("compare");
    let bad: Vec<&str> = report
        .checks
        .iter()
        .filter(|c| !c.same)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(bad, ["master", "Telegram report"]);
    let master = report.checks.iter().find(|c| c.name == "master").expect("master");
    assert!(
        master.summary.contains("1 cells differ (Courier 1)"),
        "{}",
        master.summary
    );
    // the public lines hold counts only, never an order
    assert!(
        report
            .public_lines()
            .iter()
            .all(|l| !l.contains("INV-") && !l.contains("SOMEONE"))
    );
}

// ------------------------------------------------------------------ what the whole run sends besides the bundle
// (rust/fixtures/golden/ajio_tat_outputs.json and ajio_tat_book.json, from rust/tools/golden_ajio_tat.py `outputs`)

mod outputs {
    use std::collections::HashMap;

    use chrono::NaiveDateTime;
    use serde_json::{Map, Value, json};
    use ultron_workings::ajio_tat::book;
    use ultron_workings::ajio_tat::bundle::{self, Table};
    use ultron_workings::ajio_tat::outputs::{
        ScoreRules, TicketRec, courier_scorecard, dashboard_data, form_responses, pickup_followup_text,
        pickup_pending_blocks, pickup_ticket_file, pickup_ticket_report, pickup_ticket_text,
    };
    use ultron_workings::ajio_tat::reports::{pickup_pending_report, summarize};
    use ultron_workings::ajio_tat::rules::Row;
    use ultron_workings::stock_out::{Block, render};
    use ultron_workings::xlsx_look::{Depth, Look, compare_sheet};

    fn read(name: &str) -> Value {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/golden")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
    }

    fn master() -> Vec<Row> {
        let b = read("ajio_tat.json");
        bundle::rows(&Table::from_value(&b["final"]))
    }

    fn now(o: &Value) -> NaiveDateTime {
        bundle::time(&o["now"]).expect("now")
    }

    fn rows_of(blocks: &[Block]) -> Vec<Value> {
        blocks
            .iter()
            .filter_map(|b| match b {
                Block::Listing { rows, .. } => Some(Value::Array(rows.iter().cloned().map(Value::Object).collect())),
                Block::Text(_) => None,
            })
            .collect()
    }

    fn recs(o: &Value) -> Vec<TicketRec> {
        o["done"]
            .as_array()
            .expect("done")
            .iter()
            .map(|d| TicketRec {
                order_id: d["Order ID"].as_str().expect("id").into(),
                awb: d["AWB"].as_str().expect("awb").into(),
                courier: d["Courier"].as_str().expect("courier").into(),
                deadline: bundle::time(&d["Pickup Deadline"]),
                ticket: d["Ticket"].as_str().unwrap_or("").into(),
                result: d["Result"].as_str().unwrap_or("").into(),
                cancelled: d["Cancelled"].as_bool().unwrap_or(false),
                courier_site: d["Courier Site"].as_str().unwrap_or("").into(),
                new: d["New"].as_str().map(String::from),
            })
            .collect()
    }

    #[test]
    fn scorecard_and_dashboard_match_python() {
        let o = read("ajio_tat_outputs.json");
        let rows = master();
        let (text, plain) = courier_scorecard(&rows, now(&o), ScoreRules::default());
        assert_eq!(text, o["scorecard"].as_str().expect("score"));
        assert_eq!(plain, o["scorecard_input"][0].as_str().expect("input"));
        let dash = dashboard_data(&rows, now(&o), now(&o).date(), 15);
        assert_eq!(dash, o["dashboard"]);
    }

    #[test]
    fn pickup_pending_matches_python() {
        let o = read("ajio_tat_outputs.json");
        let rows = master();
        let blocks = pickup_pending_blocks(&rows, now(&o), 15, "POB123");
        assert_eq!(render(&blocks, true), o["pending"]["inline"].as_str().expect("inline"));
        assert_eq!(render(&blocks, false), o["pending"]["excel"].as_str().expect("excel"));
        assert_eq!(json!(rows_of(&blocks)), o["pending"]["rows"]);
        // the shadow's text is the same message
        assert_eq!(
            pickup_pending_report(&rows, now(&o), 15, "POB123"),
            render(&blocks, true)
        );
    }

    #[test]
    fn pickup_tickets_match_python() {
        let o = read("ajio_tat_outputs.json");
        let done = recs(&o);
        assert_eq!(
            json!(done.iter().map(TicketRec::to_json).collect::<Vec<_>>()),
            o["done"],
            "records read back"
        );
        let live: Vec<TicketRec> = done.iter().filter(|d| !d.cancelled).cloned().collect();
        let report = pickup_ticket_report(&live);
        assert_eq!(render(&report, true), o["tickets"]["inline"].as_str().expect("inline"));
        assert_eq!(json!(rows_of(&report)), o["tickets"]["rows"]);
        let bd: Vec<&TicketRec> = done.iter().filter(|d| d.courier == "BLUEDART").collect();
        let (subject, description) = pickup_ticket_text("BLUEDART", &bd, 2, 3);
        assert_eq!(json!([subject, description]), o["ticket_text"]);
        assert_eq!(pickup_followup_text(&bd), o["followup_text"].as_str().expect("follow"));
        let (name, data) = pickup_ticket_file("BLUEDART", &bd, now(&o)).expect("file");
        assert_eq!(name, o["attachment"]["name"].as_str().expect("name"));
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join(&name);
        std::fs::write(&path, data).expect("write");
        let cells: Vec<Vec<Value>> = ultron_core::xlsx::read_grid(&path, "Pickup pending")
            .expect("read")
            .iter()
            .map(|r| r.iter().map(|c| json!(c.text())).collect())
            .collect();
        assert_eq!(json!(cells), o["attachment"]["cells"]);
    }

    #[test]
    fn form_responses_match_python() {
        let o = read("ajio_tat_outputs.json");
        let done = recs(&o);
        let got = form_responses(&done, now(&o));
        let shown: Vec<Value> = got
            .iter()
            .map(|r| {
                let mut m = Map::new();
                m.insert("courier".into(), json!(r.courier));
                m.insert(
                    "since".into(),
                    json!(ultron_workings::ajio_tat::rules::fmt_time(r.since)),
                );
                m.insert("orders".into(), json!(r.orders));
                Value::Object(m)
            })
            .collect();
        assert_eq!(json!(shown), o["responses"]);
        let lines: Vec<String> = got
            .iter()
            .filter(|r| r.courier != "Delhivery")
            .map(|r| format!("\u{1f4dd} would send the AJIO pickup form: {}", r.what()))
            .collect();
        assert_eq!(json!(lines), o["forms"]);
    }

    #[test]
    fn master_workbook_matches_python() {
        let rows = master();
        let dir = tempfile::tempdir().expect("tmp");
        let mine = dir.path().join("rust.xlsx");
        let as_of = NaiveDateTime::parse_from_str("2026-12-14 17:00:00", "%Y-%m-%d %H:%M:%S").expect("as of");
        book::write(
            &rows,
            &mine,
            "OMSGuru 13-Dec to 14-Dec (10 lines read) + courier tracking (9 open AWBs)",
            Some(as_of),
            &summarize(&rows),
        )
        .expect("write");
        let theirs = dir.path().join("python");
        ultron_workings::ajio_engine::write_fixture(&read("ajio_tat_book.json"), &theirs).expect("unpack");
        let py = Look::read(&theirs.join("AJIO_TAT_MASTER.xlsx")).expect("python book");
        let rs = Look::read(&mine).expect("rust book");
        assert_eq!(
            py.sheets.iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
            rs.sheets.iter().map(|x| x.name.clone()).collect::<Vec<_>>()
        );
        let mut report = ultron_workings::shadow_kit::Report::new("ajio-tat book");
        let mut bad: HashMap<String, String> = HashMap::new();
        for ps in &py.sheets {
            let mine = rs.sheet(&ps.name).expect("sheet");
            if !compare_sheet(&mut report, &ps.name, (&py, ps), (&rs, mine), Depth::Full) {
                bad.insert(ps.name.clone(), String::new());
            }
        }
        assert!(
            bad.is_empty(),
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    }
}
