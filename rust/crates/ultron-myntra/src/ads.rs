//! Myntra Ads report (Python `src/ultron/workings/myntra_ads/pipeline.py`): from what the Ads API gave per ad account
//! (read in Python), the style rows with their ACTION, the ACTION / SUMMARY / DAILY / STYLES / CAMPAIGNS / PLACEMENTS /
//! CHECKS sheets and the Telegram summary.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate};
use serde_json::{Value, json};
use ultron_core::telegram::esc;

use crate::bundle::{self, Bundle};
use crate::compare::Report;
use crate::pyfmt::{self, float_str, g, round, thousands, thousands_fixed};

const DAYS: i64 = 30;
const LOOKBACK: i64 = 8;
const METRICS: [&str; 9] = [
    "SPEND",
    "REVENUE",
    "ROI",
    "UNITS",
    "IMPRESSIONS",
    "CLICKS",
    "CTR %",
    "CPC",
    "CVR %",
];
const LIVE_CAMPAIGN: [&str; 2] = ["LIVE", "DAILY_BUDGET_MET"];
const ACTION_ORDER: [&str; 4] = ["PAUSE: no stock", "PAUSE: no sale", "CHECK: low ROI", "BOOST: high ROI"];
const FOLDER: &str = "MYNTRA / MYNTRA ADS";
const REPORT_NAME: &str = "MYNTRA ADS REPORT.xlsx";

fn style_head() -> Vec<&'static str> {
    let mut h = vec![
        "ACCOUNT",
        "STYLE ID",
        "BRAND",
        "MASTER STYLE CODE",
        "PRODUCT",
        "LIVE IN",
        "LAST SPEND DATE",
        "SPEND TODAY",
        "STOCK",
        "CAMPAIGNS",
    ];
    h.extend(METRICS);
    h.push("ACTION");
    h
}

fn col(name: &str) -> usize {
    style_head().iter().position(|h| *h == name).unwrap_or(0)
}

/// `portals/myntra_ads.num`: {total} of a dict, empty = 0, a number or its text.
pub fn num(v: Option<&Value>) -> f64 {
    let v = match v {
        Some(Value::Object(m)) => m.get("total"),
        other => other,
    };
    match v {
        None | Some(Value::Null) => 0.0,
        Some(Value::String(s)) if s.is_empty() => 0.0,
        Some(x) => bundle::num(x).unwrap_or(f64::NAN),
    }
}

/// spend, revenue, units, impressions, clicks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sums {
    pub spend: f64,
    pub revenue: f64,
    pub units: f64,
    pub impressions: f64,
    pub clicks: f64,
}

impl Sums {
    fn of(v: &Value) -> Self {
        let f = |k: &str| v.get(k).and_then(bundle::num).unwrap_or(0.0);
        Sums {
            spend: f("spend"),
            revenue: f("revenue"),
            units: f("units"),
            impressions: f("impressions"),
            clicks: f("clicks"),
        }
    }

    fn add(&mut self, o: &Sums) {
        self.spend += o.spend;
        self.revenue += o.revenue;
        self.units += o.units;
        self.impressions += o.impressions;
        self.clicks += o.clicks;
    }
}

/// Python `flat`: a row's campaign_metrics as plain sums.
pub fn flat(m: &Value) -> Sums {
    let part = |k: &str| m.get(k).filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
    let (b, p, r) = (
        part("budget_metrics"),
        part("performance_metrics"),
        part("revenue_metrics"),
    );
    Sums {
        spend: num(b.get("budget_spend")),
        revenue: num(r.get("revenue")),
        units: num(r.get("units_sold")),
        impressions: num(p.get("impressions")),
        clicks: num(p.get("clicks")),
    }
}

fn opt(v: Option<f64>) -> Value {
    v.map_or(Value::Null, |x| json!(x))
}

/// Python `_totals`: SPEND .. CVR % from the sums.
pub fn totals(s: &Sums) -> Vec<Value> {
    vec![
        json!(round(s.spend, 2)),
        json!(round(s.revenue, 2)),
        opt((s.spend != 0.0).then(|| round(s.revenue / s.spend, 2))),
        json!(s.units.trunc() as i64),
        json!(s.impressions.trunc() as i64),
        json!(s.clicks.trunc() as i64),
        opt((s.impressions != 0.0).then(|| round(s.clicks * 100.0 / s.impressions, 2))),
        opt((s.clicks != 0.0).then(|| round(s.spend / s.clicks, 2))),
        opt((s.clicks != 0.0).then(|| round(s.units * 100.0 / s.clicks, 2))),
    ]
}

/// Python `action`.
#[allow(clippy::too_many_arguments)]
pub fn action(
    spend: f64,
    revenue: f64,
    units: f64,
    min_roi: f64,
    good_roi: f64,
    no_sale: f64,
    live: bool,
    stock: Option<f64>,
) -> &'static str {
    if live && stock == Some(0.0) {
        return "PAUSE: no stock";
    }
    if spend >= no_sale && units == 0.0 {
        return "PAUSE: no sale";
    }
    let roi = if spend != 0.0 { revenue / spend } else { 0.0 };
    if spend >= no_sale && roi < min_roi {
        return "CHECK: low ROI";
    }
    if roi >= good_roi && units >= 2.0 {
        return "BOOST: high ROI";
    }
    ""
}

/// One ad account as Python's `collect` left it.
#[derive(Debug, Clone)]
pub struct Account {
    pub name: String,
    pub fresh: bool,
    pub days: Vec<(NaiveDate, Sums)>,
    pub campaigns: Vec<Value>,
    pub placements: Vec<Value>,
    pub styles: Vec<Value>,
    pub wallet: Value,
    pub cards: Vec<String>,
    pub month: Sums,
    pub week: Sums,
    pub yday: Sums,
}

impl Account {
    fn of(v: &Value) -> Result<Self> {
        let list = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        let days = list("days")
            .iter()
            .map(|p| {
                Ok((
                    bundle::date(p.get(0).unwrap_or(&Value::Null)).context("day")?,
                    Sums::of(p.get(1).unwrap_or(&Value::Null)),
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Account {
            name: v.get("name").and_then(bundle::text).unwrap_or_default(),
            fresh: v.get("fresh").and_then(Value::as_bool).unwrap_or(false),
            days,
            campaigns: list("campaigns"),
            placements: list("placements"),
            styles: list("styles"),
            wallet: v.get("wallet").cloned().unwrap_or(json!({})),
            cards: list("cards").iter().filter_map(bundle::text).collect(),
            month: Sums::of(v.get("month").unwrap_or(&Value::Null)),
            week: Sums::of(v.get("week").unwrap_or(&Value::Null)),
            yday: Sums::of(v.get("yday").unwrap_or(&Value::Null)),
        })
    }

    fn wallet_read(&self) -> bool {
        self.wallet.as_object().is_some_and(|m| !m.is_empty())
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
        _ => true,
    }
}

fn text(v: Option<&Value>) -> String {
    v.and_then(bundle::text).unwrap_or_default()
}

/// Python `str(v)` (None for null).
fn pystr(v: &Value) -> String {
    bundle::text(v).unwrap_or_else(|| "None".into())
}

/// Python `style_rows`: one row per account + style, most spend first.
pub fn style_rows(
    data: &[Account],
    master: &HashMap<String, Value>,
    thresholds: (f64, f64, f64),
    stock: &HashMap<String, f64>,
) -> Vec<Vec<Value>> {
    struct Agg {
        name: Value,
        campaigns: BTreeSet<String>,
        live: BTreeSet<String>,
        last: Option<Value>,
        today: f64,
        sums: Sums,
    }
    let mut keys: Vec<(String, String)> = vec![];
    let mut by: HashMap<(String, String), Agg> = HashMap::new();
    for d in data {
        for s in &d.styles {
            let key = (d.name.clone(), text(s.get("id")));
            let row = by.entry(key.clone()).or_insert_with(|| {
                keys.push(key.clone());
                Agg {
                    name: s.get("name").cloned().unwrap_or(Value::Null),
                    campaigns: BTreeSet::new(),
                    live: BTreeSet::new(),
                    last: None,
                    today: 0.0,
                    sums: Sums::default(),
                }
            });
            let campaign = text(s.get("campaign"));
            row.campaigns.insert(campaign.clone());
            if truthy(s.get("live")) {
                row.live.insert(format!("{campaign} / {}", text(s.get("ad_group"))));
                row.today += s.get("today").and_then(bundle::num).unwrap_or(0.0);
                if truthy(s.get("last")) {
                    let last = s.get("last").cloned().unwrap_or(Value::Null);
                    if row.last.as_ref().is_none_or(|l| text(Some(&last)) > text(Some(l))) {
                        row.last = Some(last);
                    }
                }
            }
            let f = |k: &str| s.get(k).and_then(bundle::num).unwrap_or(0.0);
            row.sums.add(&Sums {
                spend: f("spend"),
                revenue: f("revenue"),
                units: f("units"),
                impressions: f("impressions"),
                clicks: f("clicks"),
            });
        }
    }
    keys.sort_by(|a, b| {
        let (x, y) = (by[a].sums.spend, by[b].sums.spend);
        (-x).partial_cmp(&-y).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out = vec![];
    for key in keys {
        let r = &by[&key];
        let (account, sid) = key;
        let m = master.get(&sid).cloned().unwrap_or(json!({}));
        let units = stock.get(&sid).copied();
        let pick = |k: &str| {
            if truthy(m.get(k)) {
                m.get(k).cloned().unwrap_or(Value::Null)
            } else {
                json!("")
            }
        };
        let id = if !sid.is_empty() && sid.chars().all(|c| c.is_ascii_digit()) {
            sid.parse::<i64>().map_or(json!(sid), |n| json!(n))
        } else {
            json!(sid)
        };
        let live = !r.live.is_empty();
        let mut row = vec![
            json!(account),
            id,
            pick("Brand"),
            pick("MASTER STYLE CODE"),
            r.name.clone(),
            json!(r.live.iter().cloned().collect::<Vec<_>>().join("; ")),
            r.last.clone().unwrap_or(Value::Null),
            if live { json!(round(r.today, 2)) } else { Value::Null },
            units.map_or(Value::Null, |u| json!(u as i64)),
            json!(r.campaigns.iter().cloned().collect::<Vec<_>>().join(", ")),
        ];
        row.extend(totals(&r.sums));
        let (min_roi, good_roi, no_sale) = thresholds;
        row.push(json!(action(
            r.sums.spend,
            r.sums.revenue,
            r.sums.units,
            min_roi,
            good_roi,
            no_sale,
            live,
            units
        )));
        out.push(row);
    }
    out
}

fn act(s: &[Value]) -> String {
    text(s.last())
}

/// Python `action_rows`.
pub fn action_rows(styles: &[Vec<Value>]) -> Vec<Vec<Value>> {
    let spend = col("SPEND");
    let mut picked: Vec<Vec<Value>> = styles.iter().filter(|s| !act(s).is_empty()).cloned().collect();
    picked.sort_by(|a, b| {
        let rank = |s: &[Value]| ACTION_ORDER.iter().position(|x| *x == act(s)).unwrap_or(9);
        let sp = |s: &[Value]| -s.get(spend).and_then(bundle::num).unwrap_or(0.0);
        rank(a)
            .cmp(&rank(b))
            .then(sp(a).partial_cmp(&sp(b)).unwrap_or(std::cmp::Ordering::Equal))
    });
    picked
}

/// Python `wallet_days`.
pub fn wallet_days(balance: Option<f64>, week: &Sums) -> Option<f64> {
    let per_day = week.spend / 7.0;
    match balance {
        Some(b) if per_day > 0.0 => Some(round(b / per_day, 1)),
        _ => None,
    }
}

/// Python `rolling_roi`.
pub fn rolling_roi(days: &[(NaiveDate, Sums)], day: NaiveDate) -> Option<f64> {
    let mut w = Sums::default();
    for (k, v) in days {
        if day - Duration::days(6) <= *k && *k <= day {
            w.add(v);
        }
    }
    (w.spend != 0.0).then(|| round(w.revenue / w.spend, 2))
}

fn live_campaign(c: &Value) -> bool {
    LIVE_CAMPAIGN.contains(&c.get("campaign_status").and_then(Value::as_str).unwrap_or_default())
}

fn metrics(c: &Value) -> Sums {
    flat(c.get("campaign_metrics").unwrap_or(&Value::Null))
}

fn row(head: &[Value], rest: Vec<Value>) -> Value {
    let mut r = head.to_vec();
    r.extend(rest);
    Value::Array(r)
}

/// Python `workbook`'s sheets: [name, head, rows] each, CHECKS last.
pub fn sheets(data: &[Account], styles: &[Vec<Value>], checks: &[String], yday: NaiveDate) -> Value {
    let (mut summary, mut daily, mut camps, mut places) = (vec![], vec![], vec![], vec![]);
    for d in data {
        let name = json!(d.name);
        for (label, m) in [
            ("YESTERDAY", &d.yday),
            ("LAST 7 DAYS", &d.week),
            ("MONTH TO DATE", &d.month),
        ] {
            let mut t = totals(m);
            let stale = label == "YESTERDAY" && !d.fresh;
            if stale {
                t[1] = Value::Null;
                t[2] = Value::Null;
            }
            t.push(json!(if stale {
                "revenue not updated past yesterday"
            } else {
                ""
            }));
            summary.push(row(&[name.clone(), json!(label)], t));
        }
        let w = d.wallet_read();
        let balance = w.then(|| num(d.wallet.get("ro_balance")));
        let left = wallet_days(balance, &d.week);
        let note = if w {
            format!(
                "wallet balance; PLA credit {}",
                thousands_fixed(num(d.wallet.get("fc_balance")), 2)
            ) + &left.map_or(String::new(), |l| {
                format!("; about {} days left at the 7-day average spend", float_str(l))
            })
        } else {
            "wallet not read".into()
        };
        let mut t = vec![opt(balance)];
        t.extend(std::iter::repeat_n(Value::Null, 8));
        t.push(json!(note));
        summary.push(row(&[name.clone(), json!("WALLET")], t));
        let mut days = d.days.clone();
        days.sort_by_key(|b| std::cmp::Reverse(b.0));
        for (day, m) in &days {
            let mut t = totals(m);
            let stale = *day == yday && !d.fresh;
            if stale {
                t[1] = Value::Null;
                t[2] = Value::Null;
            }
            t.push(if stale {
                Value::Null
            } else {
                opt(rolling_roi(&d.days, *day))
            });
            daily.push(row(&[name.clone(), json!(day.format("%Y-%m-%d").to_string())], t));
        }
        let mut cs = d.campaigns.clone();
        cs.sort_by(|a, b| {
            (!live_campaign(a)).cmp(&!live_campaign(b)).then(
                (-metrics(a).spend)
                    .partial_cmp(&-metrics(b).spend)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        for c in &cs {
            let head = [
                name.clone(),
                c.get("campaign_name").cloned().unwrap_or(Value::Null),
                c.get("campaign_status").cloned().unwrap_or(Value::Null),
            ];
            camps.push(row(&head, totals(&metrics(c))));
        }
        for p in &d.placements {
            places.push(row(
                &[name.clone(), p.get("placement_name").cloned().unwrap_or(Value::Null)],
                totals(&metrics(p)),
            ));
        }
    }
    let mut note = vec![
        json!(["Ad revenue = Myntra's attributed revenue (direct + indirect), not the net sale."]),
        json!([format!(
            "Campaigns, placements and styles: {} - {}.",
            (yday - Duration::days(DAYS - 1)).format("%d %b"),
            yday.format("%d %b %Y")
        )]),
    ];
    note.extend(checks.iter().map(|c| json!([c])));
    let head = |extra: &[&str], tail: &[&str]| -> Vec<String> {
        extra
            .iter()
            .chain(METRICS.iter())
            .chain(tail.iter())
            .map(|s| s.to_string())
            .collect()
    };
    let style_head: Vec<String> = style_head().iter().map(|s| s.to_string()).collect();
    let as_rows = |rows: &[Vec<Value>]| rows.iter().map(|r| Value::Array(r.clone())).collect::<Vec<_>>();
    let all = vec![
        ("ACTION", style_head.clone(), as_rows(&action_rows(styles))),
        ("SUMMARY", head(&["ACCOUNT", "PERIOD"], &["NOTE"]), summary),
        ("DAILY", head(&["ACCOUNT", "DATE"], &["7-DAY ROI"]), daily),
        ("STYLES", style_head, as_rows(styles)),
        ("CAMPAIGNS", head(&["ACCOUNT", "CAMPAIGN", "STATUS"], &[]), camps),
        ("PLACEMENTS", head(&["ACCOUNT", "PLACEMENT"], &[]), places),
    ];
    let one = data.len() == 1;
    if one {
        note.insert(0, json!([format!("Ad account: {}", data[0].name)]));
    }
    let drop = |h: &str| h == "PRODUCT" || (one && h == "ACCOUNT");
    let mut out: Vec<Value> = all
        .into_iter()
        .map(|(name, head, rows)| {
            let keep: Vec<bool> = head.iter().map(|h| !drop(h)).collect();
            let head: Vec<&String> = head.iter().filter(|h| !drop(h)).collect();
            let rows: Vec<Value> = rows
                .iter()
                .map(|r| {
                    let cells = r.as_array().cloned().unwrap_or_default();
                    Value::Array(
                        cells
                            .into_iter()
                            .zip(keep.iter())
                            .filter(|(_, k)| **k)
                            .map(|(v, _)| v)
                            .collect(),
                    )
                })
                .collect();
            json!([name, head, rows])
        })
        .collect();
    out.push(json!(["CHECKS", ["NOTE"], note]));
    Value::Array(out)
}

fn money(v: Option<f64>) -> String {
    v.map_or("-".into(), |x| thousands_fixed(x, 0))
}

fn f(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// Python `summary_text`.
pub fn summary_text(data: &[Account], styles: &[Vec<Value>], checks: &[String], yday: NaiveDate) -> String {
    let mut lines = vec![format!("📣 <b>Myntra Ads</b> · {}", yday.format("%d %b %Y"))];
    for d in data {
        let (mut y, wk, mo) = (totals(&d.yday), totals(&d.week), totals(&d.month));
        let avg: Vec<Option<f64>> = wk.iter().map(|v| v.as_f64().map(|x| x / 7.0)).collect();
        if !d.fresh {
            y[1] = Value::Null;
            y[2] = Value::Null;
        }
        let roi = |r: &[Value]| f(&r[2]).map_or("-".into(), |x| format!("{x:.2}"));
        let cpc = |r: &[Value]| f(&r[7]).map_or("-".into(), |x| format!("{x:.2}"));
        let table = [
            format!("{:<6}{:>7}{:>7}{:>8}", "", "Yday", "7d avg", "MTD"),
            format!(
                "{:<6}{:>7}{:>7}{:>8}",
                "Spend",
                money(f(&y[0])),
                money(avg[0]),
                money(f(&mo[0]))
            ),
            format!(
                "{:<6}{:>7}{:>7}{:>8}",
                "Rev",
                money(f(&y[1])),
                money(avg[1]),
                money(f(&mo[1]))
            ),
            format!("{:<6}{:>7}{:>7}{:>8}", "ROI", roi(&y), roi(&wk), roi(&mo)),
            format!(
                "{:<6}{:>7}{:>7.1}{:>8}",
                "Units",
                int(&y[3]),
                int(&wk[3]) as f64 / 7.0,
                int(&mo[3])
            ),
            format!(
                "{:<6}{:>7}{:>7}{:>8}",
                "Clicks",
                thousands(int(&y[5])),
                thousands_fixed(int(&wk[5]) as f64 / 7.0, 0),
                thousands(int(&mo[5]))
            ),
            format!("{:<6}{:>7}{:>7}{:>8}", "CPC", cpc(&y), cpc(&wk), cpc(&mo)),
        ];
        let met = d
            .campaigns
            .iter()
            .filter(|c| c.get("campaign_status").and_then(Value::as_str) == Some("DAILY_BUDGET_MET"))
            .count();
        lines.push(String::new());
        lines.push(format!("<b>{}</b>", esc(&d.name)));
        lines.push(format!("<pre>{}</pre>", esc(&table.join("\n"))));
        if let (Some(yr), Some(wr)) = (f(&y[2]), f(&wk[2]))
            && wr != 0.0
        {
            let change = (yr - wr) * 100.0 / wr;
            let mark = if change <= -20.0 {
                "⚠️"
            } else if change >= 20.0 {
                "📈"
            } else {
                "➖"
            };
            lines.push(format!(
                "{mark} Yesterday's ROI {yr:.2} vs 7-day {wr:.2}: {change:+.0}%"
            ));
        }
        if d.wallet_read() {
            let bal = num(d.wallet.get("ro_balance"));
            let left = wallet_days(Some(bal), &d.week);
            lines.push(
                format!(
                    "💰 Wallet {} · PLA credit {}",
                    thousands_fixed(bal, 0),
                    thousands_fixed(num(d.wallet.get("fc_balance")), 0)
                ) + &left.map_or(String::new(), |l| format!(" · about {} days left", g(l))),
            );
            if let Some(l) = left
                && l <= 5.0
            {
                let day = yday + Duration::days(1 + l.trunc() as i64);
                lines.push(format!("   👉 Top up by {}", day.format("%d %b")));
            }
        }
        let places: Vec<(Value, f64)> = d
            .placements
            .iter()
            .filter_map(|p| {
                let t = totals(&metrics(p));
                let roi = f(&t[2])?;
                (f(&t[0]).unwrap_or(0.0) >= 500.0)
                    .then(|| (p.get("placement_name").cloned().unwrap_or(Value::Null), roi))
            })
            .collect();
        if places.len() > 1 {
            let mut best = &places[0];
            let mut worst = &places[0];
            for p in &places[1..] {
                if p.1 > best.1 {
                    best = p;
                }
                if p.1 < worst.1 {
                    worst = p;
                }
            }
            lines.push(esc(&format!(
                "📍 Placements, {DAYS} days: best {} ROI {:.2} · worst {} ROI {:.2}",
                pystr(&best.0),
                best.1,
                pystr(&worst.0),
                worst.1
            )));
        }
        if met > 0 {
            lines.push(format!("⏱ Daily budget met: {met} campaign(s)"));
        }
        if !d.cards.is_empty() {
            let cards: Vec<String> = d.cards.iter().take(3).cloned().collect();
            lines.push(format!("💡 {}", esc(&cards.join("; "))));
        }
    }
    let (sid, msc, product, live_in, spend_c, last_c, roi_c, units_c) = (
        col("STYLE ID"),
        col("MASTER STYLE CODE"),
        col("PRODUCT"),
        col("LIVE IN"),
        col("SPEND"),
        col("LAST SPEND DATE"),
        col("ROI"),
        col("UNITS"),
    );
    let is = |s: &&Vec<Value>, a: &str| act(s) == a;
    let live = |s: &&Vec<Value>| truthy(s.get(live_in));
    let no_stock: Vec<&Vec<Value>> = styles.iter().filter(|s| is(s, "PAUSE: no stock")).collect();
    let pause: Vec<&Vec<Value>> = styles.iter().filter(|s| is(s, "PAUSE: no sale")).collect();
    let live_pause: Vec<&Vec<Value>> = pause.iter().copied().filter(|s| live(s)).collect();
    let check = styles.iter().filter(|s| act(s).starts_with("CHECK") && live(s)).count();
    let boost: Vec<&Vec<Value>> = styles.iter().filter(|s| act(s).starts_with("BOOST")).collect();
    let pause_spend = pyfmt::sum(
        pause
            .iter()
            .map(|s| s.get(spend_c).and_then(bundle::num).unwrap_or(0.0)),
    );
    lines.extend([
        String::new(),
        format!("<b>Styles, last {DAYS} days</b>: {}", styles.len()),
        format!(
            "⛔ No sale: {} styles, spend {}; still live: {}",
            pause.len(),
            thousands_fixed(pause_spend, 0),
            live_pause.len()
        ),
        format!("⚠️ Low ROI, live: {check} · 🚀 High ROI: {}", boost.len()),
        if live_pause.is_empty() {
            String::new()
        } else {
            "<i>Pause these (live, no sale; last spend date):</i>".into()
        },
    ]);
    if !no_stock.is_empty() {
        let ids: Vec<String> = no_stock.iter().take(10).map(|s| pystr(&s[sid])).collect();
        let at = lines.len() - 3;
        lines.insert(
            at,
            format!(
                "📦 Ads live on styles with no stock: {} - pause today: {}{}",
                no_stock.len(),
                esc(&ids.join(", ")),
                if no_stock.len() > 10 { " ..." } else { "" }
            ),
        );
    }
    let label = |s: &[Value], n: usize| {
        if truthy(s.get(msc)) {
            pystr(&s[msc])
        } else {
            text(s.get(product)).chars().take(n).collect()
        }
    };
    for s in live_pause.iter().take(8) {
        let last = bundle::date(&s[last_c]).filter(|_| truthy(s.get(last_c)));
        let spent = thousands_fixed(s.get(spend_c).and_then(bundle::num).unwrap_or(0.0), 0);
        let head = format!("  • {} {}: {spent} spent, ", pystr(&s[sid]), label(s, 20));
        let tail = match last {
            Some(day) => format!("last {}", day.format("%d %b")),
            None => format!("no spend in {LOOKBACK} days"),
        };
        let live_in: String = text(s.get(live_in)).chars().take(60).collect();
        lines.push(esc(&(head + &tail)) + &esc(&format!("\n     {live_in}")));
    }
    for s in boost.iter().take(3) {
        lines.push(esc(&format!(
            "  🚀 {} {}: ROI {}, {} sold",
            pystr(&s[sid]),
            label(s, 24),
            pystr(&s[roi_c]),
            pystr(&s[units_c])
        )));
    }
    if !checks.is_empty() {
        lines.push(String::new());
        lines.push("<b>Left out</b>".into());
        lines.extend(checks.iter().map(|c| esc(&format!("• {c}"))));
    }
    lines.push(String::new());
    lines.push(format!(
        "📁 Drive: AGENT WORK / {FOLDER} / {REPORT_NAME} (ACTION sheet: what to do today)"
    ));
    lines.join("\n")
}

fn pairs(b: &Bundle, key: &str) -> Vec<(String, Value)> {
    b.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| (text(p.get(0)), p.get(1).cloned().unwrap_or(Value::Null)))
                .collect()
        })
        .unwrap_or_default()
}

/// The shadow run.
pub fn shadow(b: &Bundle) -> Result<Report> {
    let mut rep = Report::new("myntra-ads");
    let yday = b.date("yday")?;
    let t: Vec<f64> = b
        .need("thresholds")?
        .as_array()
        .context("thresholds")?
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    let thresholds = (
        *t.first().context("min ROI")?,
        *t.get(1).context("good ROI")?,
        *t.get(2).context("no sale")?,
    );
    let master: HashMap<String, Value> = pairs(b, "master").into_iter().collect();
    let stock: HashMap<String, f64> = pairs(b, "stock")
        .into_iter()
        .filter_map(|(k, v)| Some((k, v.as_f64()?)))
        .collect();
    let data: Vec<Account> = b
        .need("data")?
        .as_array()
        .context("data")?
        .iter()
        .map(Account::of)
        .collect::<Result<_>>()?;
    let checks: Vec<String> = b
        .get("checks")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(bundle::text).collect())
        .unwrap_or_default();
    let styles = style_rows(&data, &master, thresholds, &stock);
    let mine: Vec<Value> = styles.iter().map(|r| Value::Array(r.clone())).collect();
    rep.value("styles", &Value::Array(mine), b.get("styles").unwrap_or(&Value::Null));
    rep.value(
        "workbook sheets",
        &sheets(&data, &styles, &checks, yday),
        b.get("sheets").unwrap_or(&Value::Null),
    );
    let text = summary_text(&data, &styles, &checks, yday);
    rep.text(
        "telegram",
        &text,
        b.get("text").and_then(Value::as_str).unwrap_or_default(),
    );
    Ok(rep)
}
