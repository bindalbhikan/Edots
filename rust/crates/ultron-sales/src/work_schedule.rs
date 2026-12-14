//! The work schedule's sheets (`src/ultron/workings/work_schedule/pipeline.py`) rebuilt from what a Python run
//! recorded: each task with its schedule history (code changes and app schedule changes), the successful GitHub runs
//! of each workflow, the months written and the run's clock. The rules decide which slots were due on each day, which
//! a run covered (at or after the slot, within SLOT_HOURS, before the workflow's next slot) and so each day's mark
//! (done, due or none) and colour; then the SCHEDULE sheet and today's counts. The PORTAL and WORK columns are the
//! task's settings as recorded, not rules.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context, Result};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{Value, json};
use ultron_workings::ajio_tat::bundle::{Bundle, time as when};

use crate::compare::{Grid, Report};
use crate::py;

pub const DONE: &str = "\u{2611}";
pub const DUE: &str = "\u{2610}";
const COLUMNS: [&str; 5] = ["SR", "PORTAL", "TASK NAME", "TIME", "DAILY/WEEKLY"];
const GREEN: &str = "C6EFCE";
const RED: &str = "FFC7CE";
const GREY: &str = "F2F2F2";

/// One app schedule change of a slot (from the dashboard's history).
#[derive(Debug, Clone)]
pub struct Change {
    pub origin: i64,
    pub target: i64,
    pub enabled: bool,
    pub day: u32,
    pub revision: i64,
    pub at: NaiveDateTime,
}

#[derive(Debug, Clone, Default)]
pub struct Task {
    pub name: String,
    pub workflow: String,
    pub slots: Vec<i64>,
    pub every: String,
    pub weekdays: Vec<u32>,
    pub day: u32,
    pub days: Vec<u32>,
    pub when: String,
    pub changes: Vec<Change>,
    pub before: Vec<(NaiveDate, Vec<i64>)>,
    pub until: Option<NaiveDate>,
    pub portal: String,
    pub work: String,
}

fn midnight(d: NaiveDate) -> NaiveDateTime {
    d.and_time(NaiveTime::MIN)
}

impl Task {
    pub fn due(&self, d: NaiveDate) -> bool {
        self.until.is_none_or(|u| d < u)
            && (self.weekdays.is_empty() || self.weekdays.contains(&d.weekday().num_days_from_monday()))
            && (self.day == 0 || d.day() == self.day)
            && (self.days.is_empty() || self.days.contains(&d.day()))
    }

    pub fn retired_by(&self, d: NaiveDate) -> bool {
        self.until.is_some_and(|u| u <= d)
    }

    /// The slots in the code on day d (an older time before a code change).
    pub fn slots_of_day(&self, d: NaiveDate) -> &[i64] {
        let mut before: Vec<&(NaiveDate, Vec<i64>)> = self.before.iter().collect();
        before.sort();
        before
            .into_iter()
            .find(|(since, _)| d < *since)
            .map_or(&self.slots[..], |(_, old)| &old[..])
    }

    /// The starts due on day d while each app schedule revision was active.
    pub fn slots_on(&self, d: NaiveDate) -> Vec<i64> {
        if !self.due(d) {
            return Vec::new();
        }
        let mut slots = BTreeSet::new();
        for &original in self.slots_of_day(d) {
            let mut events: Vec<&Change> = self
                .changes
                .iter()
                .filter(|c| c.origin == original && (c.day == 0 || c.day == d.day()))
                .collect();
            events.sort_by_key(|c| (c.at, c.revision));
            let (mut start, mut minute, mut enabled) = (NaiveDateTime::MIN, original, true);
            for i in 0..=events.len() {
                let end = events.get(i).map_or(NaiveDateTime::MAX, |c| c.at);
                let candidate = midnight(d) + Duration::minutes(minute);
                if enabled && start <= candidate && candidate < end {
                    slots.insert(minute);
                }
                let Some(c) = events.get(i) else { break };
                (start, minute, enabled) = (c.at, c.target, c.enabled);
            }
        }
        slots.into_iter().collect()
    }

    /// The TIME column.
    pub fn time(&self) -> String {
        if !self.changes.is_empty() {
            return "Changed (app schedule)".into();
        }
        if self.slots.len() > 1 {
            return if self.when.is_empty() {
                "every 3 hours, 6 AM - 3 AM".into()
            } else {
                self.when.clone()
            };
        }
        let m = self.slots.first().copied().unwrap_or_default();
        u32::try_from(m)
            .ok()
            .and_then(|m| NaiveTime::from_hms_opt(m / 60, m % 60, 0))
            .map(|t| t.format("%I:%M %p").to_string().trim_start_matches('0').to_string())
            .unwrap_or_default()
    }
}

fn ints(v: Option<&Value>) -> Vec<i64> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(py::int).collect())
        .unwrap_or_default()
}

fn small(v: Option<&Value>) -> Vec<u32> {
    ints(v).into_iter().filter_map(|x| u32::try_from(x).ok()).collect()
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

pub fn task(v: &Value) -> Task {
    let changes = v
        .get("changes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| Change {
                    origin: c.get("origin").and_then(py::int).unwrap_or_default(),
                    target: c.get("target").and_then(py::int).unwrap_or_default(),
                    enabled: c.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                    day: c
                        .get("day")
                        .and_then(py::int)
                        .and_then(|d| u32::try_from(d).ok())
                        .unwrap_or_default(),
                    revision: c.get("revision").and_then(py::int).unwrap_or_default(),
                    at: c.get("at").and_then(when).unwrap_or(NaiveDateTime::MIN),
                })
                .collect()
        })
        .unwrap_or_default();
    let before = v
        .get("before")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    Some((py::date(p.first()?)?, ints(p.get(1))))
                })
                .collect()
        })
        .unwrap_or_default();
    Task {
        name: s(v, "name"),
        workflow: s(v, "workflow"),
        slots: ints(v.get("slots")),
        every: s(v, "every"),
        weekdays: small(v.get("weekdays")),
        day: v
            .get("day")
            .and_then(py::int)
            .and_then(|d| u32::try_from(d).ok())
            .unwrap_or_default(),
        days: small(v.get("days")),
        when: s(v, "when"),
        changes,
        before,
        until: v.get("until").and_then(py::date),
        portal: s(v, "portal"),
        work: s(v, "work"),
    }
}

/// SLOT_HOURS as a span (a fraction of an hour too).
fn hours(h: f64) -> Duration {
    #[allow(clippy::cast_possible_truncation)]
    Duration::microseconds((h * 3_600_000_000.0).round() as i64)
}

/// (task index, day, slot number) covered by a successful run: at or after the slot, within the window, the last
/// slot start of the workflow before the run.
pub fn done_slots(
    tasks: &[Task],
    first: NaiveDate,
    last: NaiveDate,
    runs: &HashMap<String, Vec<NaiveDateTime>>,
    window: Duration,
) -> BTreeSet<(usize, NaiveDate, usize)> {
    let mut slots: BTreeMap<&str, Vec<(NaiveDateTime, usize, NaiveDate, usize)>> = BTreeMap::new();
    let mut d = first - Duration::days(1);
    while d <= last + Duration::days(1) {
        for (i, t) in tasks.iter().enumerate() {
            if t.due(d) {
                for (k, m) in t.slots_on(d).into_iter().enumerate() {
                    slots
                        .entry(&t.workflow)
                        .or_default()
                        .push((midnight(d) + Duration::minutes(m), i, d, k));
                }
            }
        }
        d += Duration::days(1);
    }
    let mut done = BTreeSet::new();
    for (wf, items) in &slots {
        let starts: BTreeSet<NaiveDateTime> = items.iter().map(|x| x.0).collect();
        for run in runs.get(*wf).into_iter().flatten() {
            if let Some(&at) = starts.range(..=*run).next_back()
                && *run - at <= window
            {
                done.extend(items.iter().filter(|x| x.0 == at).map(|&(_, i, d, k)| (i, d, k)));
            }
        }
    }
    done
}

fn days_of(month: NaiveDate) -> Vec<NaiveDate> {
    (0..31)
        .map(|i| month + Duration::days(i))
        .filter(|d| d.month() == month.month())
        .collect()
}

/// One month sheet's task rows (cells as written) and each day cell's fill colour.
pub struct Sheet {
    pub rows: Vec<Vec<Value>>,
    pub fills: Vec<Vec<String>>,
}

pub struct Schedule {
    pub sheets: Vec<(String, Sheet)>,
    pub schedule: Vec<Vec<Value>>,
    pub stats: Value,
}

pub fn month_sheet(month: NaiveDate) -> String {
    month.format("%b-%y").to_string().to_uppercase()
}

pub fn rebuild(b: &Bundle) -> Result<Schedule> {
    let v = b.raw.get("schedule").context("no schedule in the bundle")?;
    let tasks: Vec<Task> = v
        .get("tasks")
        .and_then(Value::as_array)
        .context("no tasks")?
        .iter()
        .map(task)
        .collect();
    let mut runs: HashMap<String, Vec<NaiveDateTime>> = HashMap::new();
    for p in v.get("runs").and_then(Value::as_array).into_iter().flatten() {
        let (Some(wf), Some(list)) = (p.get(0).and_then(Value::as_str), p.get(1).and_then(Value::as_array)) else {
            continue;
        };
        runs.insert(wf.into(), list.iter().filter_map(when).collect());
    }
    let months: Vec<NaiveDate> = v
        .get("months")
        .and_then(Value::as_array)
        .context("no months")?
        .iter()
        .filter_map(py::date)
        .collect();
    let now = v.get("now").and_then(when).context("no now")?;
    let first = v.get("first").and_then(py::date).context("no first")?;
    let last = v.get("last").and_then(py::date).context("no last")?;
    let today = v.get("today").and_then(py::date).context("no today")?;
    let window = hours(v.get("slot_hours").and_then(py::num).unwrap_or(12.0));
    let since: HashMap<&str, NaiveDateTime> = runs
        .iter()
        .filter_map(|(wf, r)| Some((wf.as_str(), *r.iter().min()?)))
        .collect();
    let done = done_slots(&tasks, first, last, &runs, window);

    let mut sheets = Vec::new();
    for &m in &months {
        let days = days_of(m);
        let (mut rows, mut fills) = (Vec::new(), Vec::new());
        let mut sr = 0;
        for (n, t) in tasks.iter().enumerate() {
            if t.retired_by(m) {
                continue;
            }
            sr += 1;
            let mut row = vec![
                json!(sr),
                json!(t.portal),
                json!(t.name),
                json!(t.time()),
                json!(t.every),
            ];
            let mut fill = Vec::new();
            for &d in &days {
                let slots = t.slots_on(d);
                let ok = !slots.is_empty() && (0..slots.len()).all(|k| done.contains(&(n, d, k)));
                let began = slots.first().is_some_and(|&s0| {
                    since
                        .get(t.workflow.as_str())
                        .is_some_and(|&at| midnight(d) + Duration::minutes(s0) >= at)
                });
                let mark = if slots.is_empty() || !(ok || began) {
                    ""
                } else if ok {
                    DONE
                } else {
                    DUE
                };
                let last_slot = midnight(d)
                    + Duration::minutes(slots.last().or(t.slots.last()).copied().unwrap_or_default())
                    + window;
                fill.push(
                    match mark {
                        DONE => GREEN,
                        DUE if now > last_slot => RED,
                        "" => GREY,
                        _ => "",
                    }
                    .to_string(),
                );
                row.push(json!(mark));
            }
            row.push(json!(t.work));
            rows.push(row);
            fills.push(fill);
        }
        sheets.push((month_sheet(m), Sheet { rows, fills }));
    }

    let schedule = tasks
        .iter()
        .filter(|t| !t.retired_by(today))
        .enumerate()
        .map(|(n, t)| {
            vec![
                json!(n + 1),
                json!(t.portal),
                json!(t.name),
                json!(t.time()),
                json!(t.every),
                json!(t.work),
            ]
        })
        .collect();

    let today = now.date();
    let due: Vec<(usize, usize)> = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.due(today))
        .flat_map(|(i, t)| (0..t.slots_on(today).len()).map(move |k| (i, k)))
        .collect();
    let stats = json!({
        "today_due": due.len(),
        "today_done": due.iter().filter(|&&(i, k)| done.contains(&(i, today, k))).count(),
    });
    Ok(Schedule {
        sheets,
        schedule,
        stats,
    })
}

/// The header of a month sheet's day columns and the rest, as the grid's column names.
fn header(ndays: usize) -> Vec<String> {
    COLUMNS
        .iter()
        .map(ToString::to_string)
        .chain((1..=ndays).map(|d| d.to_string()))
        .chain(["WORK".to_string()])
        .collect()
}

fn row_grid(grid: &mut Grid, sheet: &str, rows: &[Vec<Value>], cols: &[String]) {
    for (i, row) in rows.iter().enumerate() {
        grid.insert(
            format!("{sheet} | row {}", i + 3),
            cols.iter()
                .cloned()
                .zip(row.iter().cloned().chain(std::iter::repeat(Value::Null)))
                .collect(),
        );
    }
}

pub fn compare(b: &Bundle) -> Result<Report> {
    let mut r = Report::new("work-schedule");
    let out = rebuild(b)?;
    let v = b.raw.get("schedule").context("no schedule in the bundle")?;
    let (mut py_cells, mut rs_cells, mut py_fills, mut rs_fills) = (Grid::new(), Grid::new(), Grid::new(), Grid::new());
    let py_sheets: Vec<&Value> = v
        .get("sheets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let mut py_names = Vec::new();
    for ps in &py_sheets {
        let name = s(ps, "name");
        let ndays = ps.get("month").and_then(py::date).map_or(0, |m| days_of(m).len());
        let cols = header(ndays);
        let rows: Vec<Vec<Value>> = ps
            .get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|x| x.as_array().cloned().unwrap_or_default())
            .collect();
        row_grid(&mut py_cells, &name, &rows, &cols);
        let fills: Vec<Vec<Value>> = ps
            .get("fills")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|x| x.as_array().cloned().unwrap_or_default())
            .collect();
        row_grid(&mut py_fills, &name, &fills, &cols[COLUMNS.len()..]);
        py_names.push(name);
    }
    let mut rs_names = Vec::new();
    for (name, sheet) in &out.sheets {
        let cols = header(sheet.fills.first().map_or(0, Vec::len));
        row_grid(&mut rs_cells, name, &sheet.rows, &cols);
        let fills: Vec<Vec<Value>> = sheet
            .fills
            .iter()
            .map(|f| f.iter().map(|x| json!(x)).collect())
            .collect();
        row_grid(&mut rs_fills, name, &fills, &cols[COLUMNS.len()..]);
        rs_names.push(name.clone());
    }
    r.list("month sheets", &py_names, &rs_names, true);
    r.grid("month sheet cells", &py_cells, &rs_cells);
    r.grid("day colours", &py_fills, &rs_fills);
    let cols: Vec<String> = COLUMNS
        .iter()
        .map(ToString::to_string)
        .chain(["WORK".to_string()])
        .collect();
    let (mut py_sched, mut rs_sched) = (Grid::new(), Grid::new());
    let rows: Vec<Vec<Value>> = v
        .get("schedule")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|x| x.as_array().cloned().unwrap_or_default())
        .collect();
    row_grid(&mut py_sched, "SCHEDULE", &rows, &cols);
    row_grid(&mut rs_sched, "SCHEDULE", &out.schedule, &cols);
    r.grid("SCHEDULE sheet", &py_sched, &rs_sched);
    r.value("today due and done", v.get("stats").unwrap_or(&Value::Null), &out.stats);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("a day")
    }

    #[test]
    fn time_column() {
        let mut t = Task {
            slots: vec![9 * 60 + 5],
            ..Task::default()
        };
        assert_eq!(t.time(), "9:05 AM");
        t.slots = vec![17 * 60 + 30];
        assert_eq!(t.time(), "5:30 PM");
        t.slots = vec![600, 900];
        assert_eq!(t.time(), "every 3 hours, 6 AM - 3 AM");
    }

    #[test]
    fn a_change_moves_and_switches_off_a_slot() {
        let at = |day, h| d(2026, 12, day).and_hms_opt(h, 0, 0).expect("a time");
        let t = Task {
            slots: vec![600],
            changes: vec![
                Change {
                    origin: 600,
                    target: 620,
                    enabled: true,
                    day: 0,
                    revision: 1,
                    at: at(5, 12),
                },
                Change {
                    origin: 600,
                    target: 620,
                    enabled: false,
                    day: 0,
                    revision: 2,
                    at: at(10, 9),
                },
            ],
            ..Task::default()
        };
        assert_eq!(t.slots_on(d(2026, 12, 4)), vec![600]);
        assert_eq!(t.slots_on(d(2026, 12, 5)), vec![600]); // 10 AM ran before the noon change
        assert_eq!(t.slots_on(d(2026, 12, 6)), vec![620]);
        assert_eq!(t.slots_on(d(2026, 12, 10)), Vec::<i64>::new());
    }

    #[test]
    fn an_older_time_before_a_code_change() {
        let t = Task {
            slots: vec![630],
            before: vec![(d(2026, 12, 14), vec![600])],
            ..Task::default()
        };
        assert_eq!(t.slots_on(d(2026, 12, 13)), vec![600]);
        assert_eq!(t.slots_on(d(2026, 12, 14)), vec![630]);
    }
}
