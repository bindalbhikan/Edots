//! `ultron run myntra-payment` (workings/myntra_payment/pipeline.py, 9 AM on the 3rd): what Myntra paid each seller
//! account in the month before, from the partner portal's Payments > Payment Summary (type TOTAL) on each account's
//! login saved on the worker, as one Telegram message, then the dashboard's month.
//!
//! The rules are the shadow's (`ultron_myntra::payment`: the month, one payout per UTR, the message); this file reads
//! the portal (through Chrome's TLS, `MyntraPortal::live`) and sends. An account whose login or payment history fails
//! is named and left out of the total, never shown as 0. When no account could be read at all, nothing is sent and
//! the run hands over to Python (exit 3), which then reads and tells the same.
//!
//! A rehearsal reads the portal again (read only), takes the Python run's day, keeps the renewed login to itself and
//! compares with the Python run's bundle: the month (`start`, `end`), the payouts as read (`/payouts`, private), each
//! account's month (`/rows`, numbers by value), the failures (`failed`) and the Telegram text (`text`).

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, TimeDelta};
use serde_json::{Map, Value, json};
use ultron_myntra::payment::{self, Month};
use ultron_portals::myntra_portal as mp;

use crate::run::{Ctx, myntra_portal, python_bundle};

/// Python `PAYOUT_KEYS`: what the shadow records of each payout.
const PAYOUT_KEYS: [&str; 4] = ["paymentDate", "utrNumber", "paymentMethod", "amount"];

/// One account's payouts as the bundle records them (`{"account", "payouts": [{k: p.get(k)}]}`).
fn recorded_payouts(account: &str, payouts: &[Value]) -> Value {
    let list: Vec<Value> = payouts
        .iter()
        .map(|p| {
            let m: Map<String, Value> = PAYOUT_KEYS
                .iter()
                .map(|k| ((*k).to_string(), p.get(*k).cloned().unwrap_or(Value::Null)))
                .collect();
            Value::Object(m)
        })
        .collect();
    json!({"account": account, "payouts": list})
}

/// Python `read_account` up to the month: the login, the payouts paid start..end with a day each side, the renewed
/// login kept.
fn read_payouts(ctx: &Ctx, account: &str, start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>, mp::PortalError> {
    let portal = myntra_portal(account)?;
    // one day each side: a payout is kept by its own paymentDate, whatever the portal's range edges do
    let payouts = portal.payment_history(start - TimeDelta::days(1), end + TimeDelta::days(1), "TOTAL", 100)?;
    ctx.keep_myntra_session(&portal, account);
    Ok(payouts)
}

/// What the run made of the accounts' reads: each account's month, the failures, the text (Python `_run` after the
/// reads). `reads` in account order: the payouts read, or the error's text.
pub(crate) struct Made {
    pub rows: Vec<(String, Month)>,
    pub failed: Vec<(String, String)>,
    pub text: String,
}

pub(crate) fn make(start: NaiveDate, end: NaiveDate, reads: &[(String, Result<Vec<Value>, String>)]) -> Made {
    let (mut rows, mut failed) = (Vec::new(), Vec::new());
    for (acc, read) in reads {
        match read {
            Ok(payouts) => match payment::month_total(payouts, start, end) {
                Ok(m) => rows.push((acc.clone(), m)),
                Err(e) => failed.push((acc.clone(), format!("{e:#}"))),
            },
            Err(e) => failed.push((acc.clone(), e.clone())),
        }
    }
    let seller = |acc: &str| {
        mp::SELLERS
            .iter()
            .find(|(a, _)| *a == acc)
            .map(|(_, id)| id.to_string())
            .unwrap_or_else(|| "None".into())
    };
    let text = payment::message(start, &rows, &failed, &seller);
    Made { rows, failed, text }
}

/// The day the month is reported before: `--today`, else the Python run's day in a rehearsal, else today.
fn report_day(ctx: &Ctx) -> Result<NaiveDate> {
    if let Some(t) = &ctx.today {
        return NaiveDate::parse_from_str(t.trim(), "%Y-%m-%d").with_context(|| format!("--today {t}: YYYY-MM-DD"));
    }
    let theirs = ctx.rehearse.then(|| python_bundle(ctx)).flatten().and_then(|b| {
        b["today"]
            .as_str()
            .and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok())
    });
    Ok(theirs.unwrap_or_else(|| Local::now().date_naive()))
}

/// workings/myntra_payment/pipeline.py `_run`.
pub fn run(ctx: &Ctx) -> Result<u8> {
    let today = report_day(ctx)?;
    let (start, end) = payment::last_month(today);
    let mut reads = Vec::new();
    let mut recorded = Vec::new();
    for (acc, _) in mp::SELLERS {
        let read = read_payouts(ctx, acc, start, end).map_err(|e| e.to_string());
        match &read {
            Ok(p) => recorded.push(recorded_payouts(acc, p)),
            Err(e) => eprintln!("ERROR {acc} payment history not read: {e}"),
        }
        reads.push((acc.to_string(), read));
    }
    let made = make(start, end, &reads);
    for (acc, m) in &made.rows {
        println!("{acc} {}: {:?}", start.format("%b %Y"), m.to_value());
    }
    ctx.fact("today", json!(today.format("%Y-%m-%d").to_string()));
    ctx.fact("start", json!(start.format("%Y-%m-%d").to_string()));
    ctx.fact("end", json!(end.format("%Y-%m-%d").to_string()));
    ctx.fact_private("/payouts", Value::Array(recorded));
    ctx.fact(
        "/rows",
        Value::Array(made.rows.iter().map(|(a, m)| json!([a, m.to_value()])).collect()),
    );
    ctx.fact(
        "failed",
        Value::Array(made.failed.iter().map(|(a, e)| json!([a, e])).collect()),
    );
    ctx.fact("text", json!(made.text));
    if made.rows.is_empty() && !ctx.rehearse {
        // every account failed in Rust: the Python run reads them and tells it
        bail!(
            "no Myntra account's payment history read: {}",
            made.failed
                .iter()
                .map(|(a, e)| format!("{a}: {e}"))
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    if ctx.no_telegram {
        println!("{}", made.text);
    } else {
        ctx.send(&made.text)?;
        let accounts: Map<String, Value> = made.rows.iter().map(|(a, m)| (a.clone(), m.to_value())).collect();
        let failed: Map<String, Value> = made.failed.iter().map(|(a, e)| (a.clone(), json!(e))).collect();
        ctx.publish(
            "myntra_payment",
            &json!({"month": start.format("%Y-%m").to_string(), "accounts": accounts, "failed": failed}),
        );
    }
    Ok(u8::from(made.rows.is_empty() || !made.failed.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(n: u8) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/golden/myntra")
            .join(format!("payment_{n}.json"));
        serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
    }

    /// The Python run's payouts and failures through the run's own steps give its months and its text.
    #[test]
    fn the_golden_runs_give_pythons_message() {
        for n in [1, 2] {
            let b = golden(n);
            let today = NaiveDate::parse_from_str(b["today"].as_str().expect("today"), "%Y-%m-%d").expect("day");
            let (start, end) = payment::last_month(today);
            assert_eq!(start.format("%Y-%m-%d").to_string(), b["start"]);
            assert_eq!(end.format("%Y-%m-%d").to_string(), b["end"]);
            let failed: Vec<(String, String)> = b["failed"]
                .as_array()
                .expect("failed")
                .iter()
                .map(|p| {
                    (
                        p[0].as_str().expect("a").to_string(),
                        p[1].as_str().expect("e").to_string(),
                    )
                })
                .collect();
            let mut reads: Vec<(String, Result<Vec<Value>, String>)> = Vec::new();
            for (acc, _) in mp::SELLERS {
                if let Some(e) = failed.iter().find(|(a, _)| a == acc).map(|(_, e)| e.clone()) {
                    reads.push((acc.to_string(), Err(e)));
                } else if let Some(p) = b["payouts"]
                    .as_array()
                    .expect("payouts")
                    .iter()
                    .find(|p| p["account"] == acc)
                {
                    reads.push((acc.to_string(), Ok(p["payouts"].as_array().cloned().expect("list"))));
                }
            }
            let made = make(start, end, &reads);
            assert_eq!(made.text, b["text"].as_str().expect("text"), "payment_{n}");
            let rows = Value::Array(made.rows.iter().map(|(a, m)| json!([a, m.to_value()])).collect());
            let theirs = &b["rows"];
            assert_eq!(rows.as_array().map(Vec::len), theirs.as_array().map(Vec::len));
            for (mine, py) in rows
                .as_array()
                .expect("rows")
                .iter()
                .zip(theirs.as_array().expect("rows"))
            {
                assert_eq!(mine[0], py[0]);
                for k in ["total", "prepaid", "postpaid", "other", "payouts"] {
                    assert_eq!(mine[1][k].as_f64(), py[1][k].as_f64(), "payment_{n} {} {k}", py[0]);
                }
            }
        }
    }

    #[test]
    fn payouts_are_recorded_with_their_four_keys() {
        let p = vec![json!({"paymentDate": "2026-11-03", "utrNumber": "U1", "amount": 5, "adviceId": 9})];
        assert_eq!(
            recorded_payouts("MAIN", &p),
            json!({"account": "MAIN", "payouts": [{"paymentDate": "2026-11-03", "utrNumber": "U1",
                   "paymentMethod": null, "amount": 5}]})
        );
    }

    #[test]
    fn a_rehearsal_takes_the_python_runs_day() {
        let out = std::env::temp_dir().join(format!("ultron-mypay-day-{}", std::process::id()));
        let mut ctx = Ctx::for_test("myntra-payment", true);
        ctx.dir = out.join("rust-run").join("myntra-payment");
        let shadow = out.join("shadow").join("myntra-payment");
        std::fs::create_dir_all(&shadow).expect("dir");
        std::fs::write(shadow.join("bundle.json"), r#"{"today": "2027-01-03"}"#).expect("bundle");
        assert_eq!(
            report_day(&ctx).expect("day"),
            NaiveDate::from_ymd_opt(2027, 1, 3).expect("d")
        );
        std::fs::remove_dir_all(out).ok();
    }
}
