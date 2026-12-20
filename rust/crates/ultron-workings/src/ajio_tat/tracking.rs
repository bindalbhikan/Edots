//! Courier tracking for the AJIO TAT run (Python `awb_tracker.runner.track_all` with `project_registry()`, and
//! the pipeline's `track` / `courier_pickup_check`): every AWB through its courier, batches where the courier takes
//! them, a second try on another courier whose AWB shape fits when the named one did not know it.
//!
//! Python tracks on 8 threads; Rust asks one courier call after another (each courier keeps its own spacing), on
//! Chrome's TLS fingerprint (`wire::chrome()`), as Python's curl_cffi does.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use ultron_core::wire::Wire;

use super::rules::{self, Event, NOT_PICKED_COURIER_STATUSES, Summary, pickup_times, prepare_events};
use crate::awb::{Track, UNKNOWN};
use crate::couriers::{Clock, Kind, NOT_FOUND, Registry};

/// One AWB to track and the courier OMSGuru names for it.
#[derive(Clone, Debug)]
pub struct Job {
    pub awb: String,
    pub partner: String,
}

impl Job {
    pub fn new(awb: &str, partner: Option<&str>) -> Self {
        Self {
            awb: awb.trim().to_string(),
            partner: partner.unwrap_or("").trim().to_string(),
        }
    }
}

/// registry.py `project_registry`: tracking_config.json with the SHADOWFAX_TOKEN secret.
pub fn project_config() -> Value {
    let path = ultron_core::config::project_root().join("tracking_config.json");
    let mut cfg: Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}));
    let token = ultron_core::config::env("SHADOWFAX_TOKEN", "");
    if !token.is_empty() {
        if !cfg.get("couriers").is_some_and(Value::is_object) {
            cfg["couriers"] = json!({});
        }
        if !cfg["couriers"].get("SHADOWFAX").is_some_and(Value::is_object) {
            cfg["couriers"]["SHADOWFAX"] = json!({});
        }
        cfg["couriers"]["SHADOWFAX"]["token"] = json!(token);
    }
    cfg
}

fn known_partners() -> String {
    let mut names: Vec<&str> = Kind::ALL.iter().map(|k| k.name()).collect();
    names.sort_unstable();
    names.join(", ")
}

/// Python's `repr` of a text: single quotes unless the text holds one and no double quote.
fn py_repr(s: &str) -> String {
    if s.contains('\'') && !s.contains('"') {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn failed_track(awb: &str, partner: &str, error: String) -> Track {
    let mut t = Track {
        awb: awb.to_string(),
        partner: partner.to_string(),
        status: UNKNOWN.into(),
        error,
        ..Track::default()
    };
    t.finalize();
    t
}

/// Python's exception text of a failed courier call: "<class>: <first 120 characters>".
fn call_error(e: &anyhow::Error) -> String {
    let msg: String = format!("{e:#}").chars().take(120).collect();
    format!("RuntimeError: {msg}")
}

/// runner.py `track_all`: one result per job, in the jobs' order.
pub fn track_all(jobs: &[Job], wire: &Arc<dyn Wire>, config: Value) -> Vec<Track> {
    let clock = Rc::new(Clock::new(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64()),
        true,
    ));
    let registry = Registry::new(wire, &clock, config);
    track_with(jobs, &registry)
}

/// [`track_all`] on a given registry (tests: a replayed wire).
pub fn track_with(jobs: &[Job], registry: &Registry) -> Vec<Track> {
    let mut results: Vec<Option<Track>> = vec![None; jobs.len()];
    let mut grouped: Vec<(&'static str, Vec<usize>)> = Vec::new();
    for (i, job) in jobs.iter().enumerate() {
        let Some(kind) = registry.resolve_name(&job.partner, &job.awb) else {
            let partner = if job.partner.is_empty() {
                "?"
            } else {
                job.partner.as_str()
            };
            results[i] = Some(failed_track(
                &job.awb,
                partner,
                format!(
                    "unknown partner {} (known: {})",
                    py_repr(&job.partner),
                    known_partners()
                ),
            ));
            continue;
        };
        match grouped.iter_mut().find(|(n, _)| *n == kind.name()) {
            Some((_, v)) => v.push(i),
            None => grouped.push((kind.name(), vec![i])),
        }
    }
    for (name, indexes) in &grouped {
        let Some(courier) = registry.get(name, "") else {
            continue;
        };
        let size = match courier.kind {
            Kind::BlueDart => 20,
            Kind::Ekart => 25,
            _ => 1,
        };
        for chunk in indexes.chunks(size) {
            let awbs: Vec<&str> = chunk.iter().map(|&i| jobs[i].awb.as_str()).collect();
            let fetched: anyhow::Result<Vec<Track>> = if awbs.len() > 1 {
                courier.fetch_many(&awbs)
            } else {
                awbs.iter().map(|a| courier.fetch(a)).collect()
            };
            let fetched = fetched.unwrap_or_else(|e| {
                let err = call_error(&e);
                awbs.iter().map(|a| failed_track(a, name, err.clone())).collect()
            });
            for (&i, t) in chunk.iter().zip(fetched) {
                results[i] = Some(t);
            }
        }
    }
    // second chance: the named courier did not know the AWB, but its shape fits another courier
    for i in 0..jobs.len() {
        let Some(r) = &results[i] else { continue };
        if r.ok || !(r.status == NOT_FOUND || r.status == UNKNOWN) {
            continue;
        }
        let Some(alt) = registry.alternatives(&jobs[i].awb, &r.partner).first().copied() else {
            continue;
        };
        let Some(courier) = registry.get(alt, "") else { continue };
        if let Ok(t) = courier.fetch(&jobs[i].awb)
            && t.ok
        {
            results[i] = Some(t);
        }
    }
    results.into_iter().flatten().collect()
}

/// A track's summary row as the rules read it (`summary_row`: AWB and STATUS).
pub fn summary_of(t: &Track) -> Summary {
    Summary {
        awb: Some(t.awb.clone()),
        status: Some(t.status.clone()),
    }
}

/// A track's scans as `event_rows` gives them (SEQ from 1).
pub fn events_of(t: &Track) -> Vec<Event> {
    t.events
        .iter()
        .enumerate()
        .map(|(i, e)| Event {
            awb: Some(t.awb.clone()),
            seq: Some(i as i64 + 1),
            timestamp: Some(e.timestamp.clone()),
            status: Some(e.status.clone()),
            ts: None,
        })
        .collect()
}

/// The pipeline's `track`: summaries, scans (as `prepare_tracking` leaves them) and the failures worth naming (a
/// fresh AWB the courier does not know yet is not one).
pub fn tracking(results: &[Track]) -> (Vec<Summary>, Vec<Event>, Vec<String>) {
    let summ = results.iter().map(summary_of).collect();
    let ev = prepare_events(results.iter().flat_map(events_of).collect());
    let failed = results
        .iter()
        .filter(|r| !r.ok && !r.error.is_empty() && r.status != NOT_FOUND)
        .map(|r| format!("{} {}: {}", r.partner, r.awb, r.error))
        .collect();
    (summ, ev, failed)
}

/// The tracking as the shadow bundle records it (`track_summary`, `track_events`): the columns the rules read.
pub fn tables(results: &[Track]) -> (Value, Value) {
    let summ: Vec<Value> = results
        .iter()
        .map(|t| {
            json!([
                t.awb,
                t.partner,
                t.status,
                t.status_raw,
                t.current_location,
                t.last_update,
                t.delivered_on
            ])
        })
        .collect();
    let mut ev: Vec<(String, i64, &str, &str, &str, rules::Dt)> = results
        .iter()
        .flat_map(|t| {
            t.events.iter().enumerate().filter_map(|(i, e)| {
                let ts = rules::parse_when(Some(&e.timestamp))?;
                Some((
                    t.awb.clone(),
                    i as i64 + 1,
                    e.timestamp.as_str(),
                    e.status.as_str(),
                    e.location.as_str(),
                    ts,
                ))
            })
        })
        .collect();
    ev.sort_by(|a, b| (&a.0, a.5, a.1).cmp(&(&b.0, b.5, b.1)));
    let events: Vec<Value> = ev
        .iter()
        .map(|(a, q, t, s, l, ts)| json!([a, q, t, s, l, rules::fmt_time(*ts)]))
        .collect();
    (
        json!({"columns": ["AWB", "PARTNER", "STATUS", "STATUS_RAW", "CURRENT_LOCATION", "LAST_UPDATE", "DELIVERED_ON"],
               "rows": summ}),
        json!({"columns": ["AWB", "SEQ", "TIMESTAMP", "STATUS", "LOCATION", "ts"], "rows": events}),
    )
}

/// The pipeline's `courier_pickup_check` on tracks read now: AWB -> "picked" / "not picked" / "not checked".
pub fn pickup_check(results: &[Track]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for r in results {
        let ev = prepare_events(events_of(r));
        let picked_scan = pickup_times(&ev).values().any(|p| p.time.is_some());
        let not_picked = NOT_PICKED_COURIER_STATUSES.contains(&r.status.as_str()) || r.status == "CANCELLED";
        let seen = if picked_scan || !not_picked {
            "picked"
        } else if !r.ok && r.status != NOT_FOUND {
            "not checked"
        } else {
            "not picked"
        };
        out.insert(r.awb.clone(), seen.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(awb: &str, status: &str, ok: bool, scans: &[(&str, &str)]) -> Track {
        Track {
            awb: awb.into(),
            partner: "Delhivery".into(),
            ok,
            status: status.into(),
            events: scans
                .iter()
                .map(|(t, s)| crate::awb::Event {
                    timestamp: (*t).into(),
                    status: (*s).into(),
                    ..Default::default()
                })
                .collect(),
            ..Track::default()
        }
    }

    #[test]
    fn pickup_check_reads_scans_and_status() {
        let got = pickup_check(&[
            track("A", "IN_TRANSIT", true, &[]),
            track("B", "PENDING", true, &[("2026-12-14 11:00:00", "Shipment Picked Up")]),
            track("C", "NOT_FOUND", false, &[]),
            track("D", "UNKNOWN", false, &[]),
            track("E", "CANCELLED", true, &[("2026-12-14 10:00:00", "Pickup Scheduled")]),
        ]);
        assert_eq!(got["A"], "picked");
        assert_eq!(got["B"], "picked");
        assert_eq!(got["C"], "not picked");
        assert_eq!(got["D"], "not checked");
        assert_eq!(got["E"], "not picked");
    }

    #[test]
    fn failures_leave_out_unknown_awbs() {
        let mut a = track("A", "NOT_FOUND", false, &[]);
        a.error = "RuntimeError: not found".into();
        let mut b = track("B", "UNKNOWN", false, &[]);
        b.error = "RuntimeError: timeout".into();
        let (_, _, failed) = tracking(&[a, b]);
        assert_eq!(failed, vec!["Delhivery B: RuntimeError: timeout".to_string()]);
    }

    #[test]
    fn repr_like_python() {
        assert_eq!(py_repr("Ecom Express"), "'Ecom Express'");
        assert_eq!(py_repr(""), "''");
        assert_eq!(py_repr("it's"), "\"it's\"");
    }
}
