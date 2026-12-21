//! The return analysis workbook (workings/return_analysis/engine.py `write_report`): Summary, Monthly Summary,
//! Category Performance, Portal Wise (combined reports), Zone Wise / State Wise / Zone Mapping (when a state is
//! known), the SKU pivot of all brands and of each brand, and Reason Mapping, cell for cell in the same look
//! (xlsxwriter formats, merged titles, widths, frozen panes, the pivot's filter and SUBTOTAL row). The rows are the
//! report's prepared lines (`returns::prepare`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::Result;
use chrono::{Datelike, NaiveDate, NaiveDateTime};
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, FormatPattern, Formula, Workbook, Worksheet};

use crate::returns::{STATE_ALIASES, STATE_ZONE, ZONES};

/// A report line after `prepare`: brand, category and MY SKU filled (UNMAPPED), the merged reason of a return, the
/// cleaned state and its zone.
#[derive(Clone, Debug)]
pub struct Prep {
    pub portal: String,
    pub brand: String,
    pub category: String,
    pub my_sku: String,
    pub qty: Option<i64>,
    pub ret: Option<i64>,
    pub month: NaiveDate,
    pub is_return: bool,
    pub reason: Option<String>,
    pub raw_reason: Option<String>,
    pub state: Option<String>,
    pub raw_state: Option<String>,
    pub zone: Option<&'static str>,
}

fn sum<'a>(it: impl Iterator<Item = &'a Option<i64>>) -> i64 {
    it.flatten().sum()
}

fn sales(rows: &[&Prep]) -> i64 {
    sum(rows.iter().map(|r| &r.qty))
}

fn returns(rows: &[&Prep]) -> i64 {
    sum(rows.iter().map(|r| &r.ret))
}

/// One group of `agg`: key, sales, returns, rate.
type Group<K> = (K, i64, i64, f64);

/// engine.agg: sales and returns per key, keys A to Z.
fn agg<K: Ord + Clone>(rows: &[&Prep], key: impl Fn(&Prep) -> Option<K>) -> Vec<Group<K>> {
    let mut g: BTreeMap<K, (i64, i64)> = BTreeMap::new();
    for r in rows {
        if let Some(k) = key(r) {
            let e = g.entry(k).or_default();
            e.0 += r.qty.unwrap_or(0);
            e.1 += r.ret.unwrap_or(0);
        }
    }
    g.into_iter()
        .map(|(k, (s, r))| (k, s, r, if s != 0 { r as f64 / s as f64 * 100.0 } else { 0.0 }))
        .collect()
}

#[derive(Clone, Copy)]
enum By {
    Sales,
    Returns,
}

/// engine.top: highest first, equal values in their (A to Z) order.
fn top<K: Clone>(rows: &[Group<K>], by: By, n: Option<usize>) -> Vec<Group<K>> {
    let mut out = rows.to_vec();
    out.sort_by_key(|x| std::cmp::Reverse(if matches!(by, By::Sales) { x.1 } else { x.2 }));
    if let Some(n) = n {
        out.truncate(n);
    }
    out
}

/// engine.reason_counts: returned units per (merged) reason, highest first, ties A to Z.
fn reason_counts(rows: &[&Prep]) -> Vec<(String, i64)> {
    let mut g: BTreeMap<String, i64> = BTreeMap::new();
    for r in rows {
        if r.is_return
            && let Some(reason) = &r.reason
        {
            *g.entry(reason.clone()).or_default() += r.qty.unwrap_or(0);
        }
    }
    let mut out: Vec<(String, i64)> = g.into_iter().collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.1));
    out
}

/// engine.pct: part of whole as "12.34%" (0 when whole is 0).
pub fn pct(part: i64, whole: i64, digits: usize) -> String {
    let x = if whole != 0 {
        part as f64 / whole as f64 * 100.0
    } else {
        0.0
    };
    format!("{x:.digits$}%")
}

fn rate_text(rate: f64) -> String {
    format!("{rate:.2}%")
}

/// A value of a line: text or a whole number.
#[derive(Clone, Debug)]
enum V {
    S(String),
    N(f64),
}

fn s(x: impl Into<String>) -> V {
    V::S(x.into())
}

fn n(x: i64) -> V {
    V::N(x as f64)
}

/// The colours of Book.LOOK.
fn fill_color(name: &str) -> u32 {
    match name {
        "summary_title" => 0xFAFD88,
        "summary_head" => 0xE7FD88,
        "blue_title" => 0x4F81BD,
        "blue_section" => 0xD9E2F3,
        _ => 0xEEF4FB,
    }
}

/// Book.fmt: one xlsxwriter format.
#[derive(Clone, Copy, Default)]
struct Fmt {
    bold: bool,
    size: Option<f64>,
    white: bool,
    fill: Option<&'static str>,
    align: Option<&'static str>,
    num: Option<&'static str>,
    no_border: bool,
}

impl Fmt {
    fn format(&self) -> Format {
        let mut f = Format::new();
        if !self.no_border {
            f = f.set_border(FormatBorder::Thin);
        }
        if self.bold {
            f = f.set_bold();
        }
        if let Some(size) = self.size {
            f = f.set_font_size(size);
        }
        if self.white {
            f = f.set_font_color(Color::RGB(0xFFFFFF));
        }
        if let Some(fill) = self.fill {
            f = f
                .set_background_color(Color::RGB(fill_color(fill)))
                .set_pattern(FormatPattern::Solid);
        }
        match self.align {
            Some("left") => f = f.set_align(FormatAlign::Left),
            Some("right") => f = f.set_align(FormatAlign::Right),
            Some("center") => f = f.set_align(FormatAlign::Center),
            _ => {}
        }
        if let Some(num) = self.num {
            f = f.set_num_format(num);
        }
        f
    }
}

/// engine.Sheet: cells written 1-based.
struct Sheet<'a> {
    ws: &'a mut Worksheet,
}

impl Sheet<'_> {
    fn cell(&mut self, row: u32, col: u16, value: &V, f: Fmt) -> Result<()> {
        let fmt = f.format();
        let (r, c) = (row - 1, col - 1);
        match value {
            V::S(t) if t.is_empty() => {
                self.ws.write_blank(r, c, &fmt)?;
            }
            V::S(t) if t.starts_with('=') => {
                self.ws
                    .write_formula_with_format(r, c, Formula::new(t).set_result("0"), &fmt)?;
            }
            V::S(t) => {
                self.ws.write_string_with_format(r, c, t, &fmt)?;
            }
            V::N(x) => {
                self.ws.write_number_with_format(r, c, *x, &fmt)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn title(
        &mut self,
        row: u32,
        col: u16,
        text: &str,
        span: u16,
        fill: &'static str,
        align: &'static str,
        big: bool,
    ) -> Result<()> {
        let f = Fmt {
            bold: true,
            size: big.then_some(12.0),
            white: big,
            fill: Some(fill),
            align: Some(align),
            ..Fmt::default()
        }
        .format();
        if span > 1 {
            self.ws
                .merge_range(row - 1, col - 1, row - 1, col + span - 2, text, &f)?;
        } else {
            self.ws.write_string_with_format(row - 1, col - 1, text, &f)?;
        }
        Ok(())
    }

    fn width(&mut self, col: u16, w: f64) -> Result<()> {
        self.ws.set_column_width(col - 1, w)?;
        Ok(())
    }

    fn height(&mut self, row: u32, h: f64) -> Result<()> {
        self.ws.set_row_height(row - 1, h)?;
        Ok(())
    }

    /// Sheet.line: numbers right aligned "0", texts left, percentages (text) right.
    fn line(&mut self, row: u32, col: u16, values: &[V], bold: bool) -> Result<()> {
        for (i, v) in values.iter().enumerate() {
            let f = match v {
                V::S(t) if t.ends_with('%') => Fmt {
                    bold,
                    align: Some("right"),
                    ..Fmt::default()
                },
                V::S(_) => Fmt {
                    bold,
                    align: Some("left"),
                    ..Fmt::default()
                },
                V::N(_) => Fmt {
                    bold,
                    align: Some("right"),
                    num: Some("0"),
                    ..Fmt::default()
                },
            };
            self.cell(row, col + i as u16, v, f)?;
        }
        Ok(())
    }

    fn freeze(&mut self, r: u32, c: u16) -> Result<()> {
        self.ws.set_freeze_panes(r, c)?;
        Ok(())
    }
}

fn months_of(rows: &[&Prep]) -> Vec<NaiveDate> {
    rows.iter()
        .map(|r| r.month)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn of_month<'a>(rows: &[&'a Prep], m: NaiveDate) -> Vec<&'a Prep> {
    rows.iter().copied().filter(|r| r.month == m).collect()
}

fn write_summary(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let left = Fmt {
        align: Some("left"),
        ..Fmt::default()
    };
    let head = Fmt {
        bold: true,
        fill: Some("summary_head"),
        align: Some("left"),
        ..Fmt::default()
    };
    let section = |sh: &mut Sheet, row: u32, text: &str, span: u16, headers: &[&str]| -> Result<u32> {
        sh.title(row, 1, text, span, "summary_title", "left", false)?;
        for (i, h) in headers.iter().enumerate() {
            sh.cell(row + 1, 1 + i as u16, &s(*h), head)?;
        }
        Ok(row + 2)
    };
    let line = |sh: &mut Sheet, row: u32, values: &[V]| -> Result<()> {
        for (i, v) in values.iter().enumerate() {
            sh.cell(row, 1 + i as u16, v, left)?;
        }
        Ok(())
    };
    let (sales, rets) = (sales(df), returns(df));
    sh.title(1, 1, "OVERALL METRICS", 2, "summary_title", "left", false)?;
    line(sh, 2, &[s("Total Sales Units"), n(sales)])?;
    line(sh, 3, &[s("Total Return Units"), n(rets)])?;
    line(sh, 4, &[s("Overall Return Rate (%)"), s(pct(rets, sales, 2))])?;

    let mut row = section(
        sh,
        6,
        "BRAND WISE SUMMARY",
        4,
        &["BRAND", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (brand, s_, r, rate) in agg(df, |p| Some(p.brand.clone())) {
        line(sh, row, &[s(brand), n(s_), n(r), s(rate_text(rate))])?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "CATEGORY WISE SUMMARY",
        4,
        &["CATEGORY", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (cat, s_, r, rate) in top(&agg(df, |p| Some(p.category.clone())), By::Sales, None) {
        line(sh, row, &[s(cat), n(s_), n(r), s(rate_text(rate))])?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "TOP RETURN REASONS",
        3,
        &["RETURN REASON", "TOTAL QUANTITY", "PERCENTAGE"],
    )?;
    for (reason, qty) in reason_counts(df).into_iter().take(20) {
        line(sh, row, &[s(reason), n(qty), s(pct(qty, rets, 2))])?;
        row += 1;
    }
    let skus = agg(df, |p| Some(p.my_sku.clone()));
    row = section(
        sh,
        row + 1,
        "TOP SELLING SKUs",
        4,
        &["MY SKU", "SALES QUANTITY", "RETURN QUANTITY", "RETURN RATE (%)"],
    )?;
    for (sku, s_, r, rate) in top(&skus, By::Sales, Some(20)) {
        line(sh, row, &[s(sku), n(s_), n(r), s(rate_text(rate))])?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "TOP RETURNED SKUs",
        4,
        &["MY SKU", "RETURN QUANTITY", "SALES QUANTITY", "RETURN RATE (%)"],
    )?;
    for (sku, s_, r, rate) in top(&skus, By::Returns, Some(20)) {
        line(sh, row, &[s(sku), n(r), n(s_), s(rate_text(rate))])?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "MONTH WISE SUMMARY",
        4,
        &["MONTH", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (month, s_, r, rate) in agg(df, |p| Some(p.month)) {
        line(
            sh,
            row,
            &[s(month.format("%Y-%m").to_string()), n(s_), n(r), s(rate_text(rate))],
        )?;
        row += 1;
    }
    sh.width(1, 38.0)?;
    sh.width(2, 18.14)?;
    sh.width(4, 16.57)?;
    Ok(())
}

fn write_month_block(sh: &mut Sheet, df: &[&Prep], col: u16, heading: &str) -> Result<()> {
    let head = Fmt {
        bold: true,
        fill: Some("blue_head"),
        align: Some("center"),
        ..Fmt::default()
    };
    let section = |sh: &mut Sheet, row: u32, text: &str, headers: &[&str]| -> Result<u32> {
        sh.title(row, col, text, 4, "blue_section", "center", false)?;
        for (i, h) in headers.iter().enumerate() {
            sh.cell(row + 1, col + i as u16, &s(*h), head)?;
        }
        Ok(row + 2)
    };
    sh.title(1, col, heading, 4, "blue_title", "center", true)?;
    let (sales, rets) = (sales(df), returns(df));
    sh.title(3, col, "OVERALL METRICS", 4, "blue_section", "center", false)?;
    sh.line(4, col, &[s("Total Sales Units"), n(sales)], false)?;
    sh.line(5, col, &[s("Total Return Units"), n(rets)], false)?;
    sh.line(6, col, &[s("Overall Return Rate (%)"), s(pct(rets, sales, 2))], false)?;

    let mut row = section(sh, 8, "STATUS WISE SUMMARY", &["STATUS", "QTY", "%"])?;
    for (status, qty) in [
        ("TOTAL", sales),
        ("Delivered", sales - rets),
        ("RETURN", rets),
        ("EXCHANGE", 0),
        ("RTO", 0),
    ] {
        sh.line(row, col, &[s(status), n(qty), s(pct(qty, sales, 1))], false)?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "BRAND WISE SUMMARY",
        &["BRAND", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (brand, s_, r, rate) in top(&agg(df, |p| Some(p.brand.clone())), By::Sales, None) {
        sh.line(row, col, &[s(brand), n(s_), n(r), s(rate_text(rate))], false)?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "CATEGORY WISE SUMMARY",
        &["CATEGORY", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (cat, s_, r, rate) in top(&agg(df, |p| Some(p.category.clone())), By::Sales, None) {
        sh.line(row, col, &[s(cat), n(s_), n(r), s(rate_text(rate))], false)?;
        row += 1;
    }
    let skus = agg(df, |p| Some(p.my_sku.clone()));
    row = section(
        sh,
        row + 1,
        "TOP SELLING SKUs",
        &["MY SKU", "SALES QTY", "RETURN QTY", "RETURN RATE (%)"],
    )?;
    for (sku, s_, r, rate) in top(&skus, By::Sales, Some(10)) {
        sh.line(row, col, &[s(sku), n(s_), n(r), s(rate_text(rate))], false)?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "TOP RETURNED SKUs",
        &["MY SKU", "RETURN QTY", "SALES QTY", "RETURN RATE (%)"],
    )?;
    for (sku, s_, r, rate) in top(&skus, By::Returns, Some(10)) {
        sh.line(row, col, &[s(sku), n(r), n(s_), s(rate_text(rate))], false)?;
        row += 1;
    }
    row = section(
        sh,
        row + 1,
        "TOP RETURN REASONS",
        &["ORDER STATUS", "RETURN REASON", "TOTAL QUANTITY", "PERCENTAGE"],
    )?;
    let reasons = reason_counts(df);
    for (reason, qty) in &reasons {
        sh.line(
            row,
            col,
            &[s("RETURN"), s(reason.clone()), n(*qty), s(pct(*qty, rets, 2))],
            false,
        )?;
        row += 1;
    }
    row += 1;
    for status in ["EXCHANGE", "RTO"] {
        sh.line(row, col, &[s(status), s("No reasons"), n(0), s("0.00%")], false)?;
        row += 1;
    }
    for (reason, qty) in &reasons {
        sh.line(
            row,
            col,
            &[s("ALL"), s(reason.clone()), n(*qty), s(pct(*qty, rets, 2))],
            false,
        )?;
        row += 1;
    }
    sh.width(col, 24.71)?;
    sh.width(col + 1, 14.71)?;
    Ok(())
}

fn upper_month(m: NaiveDate) -> String {
    m.format("%b-%Y").to_string().to_uppercase()
}

fn write_monthly_summary(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let months = months_of(df);
    for (i, m) in months.iter().enumerate() {
        write_month_block(
            sh,
            &of_month(df, *m),
            1 + 5 * i as u16,
            &format!("MONTH: {}", upper_month(*m)),
        )?;
    }
    write_month_block(sh, df, 1 + 5 * months.len() as u16, "OVERALL")?;
    sh.height(1, 15.75)?;
    sh.freeze(1, 0)
}

fn blue_section(sh: &mut Sheet, row: u32, text: &str, headers: &[&str]) -> Result<u32> {
    sh.title(row, 1, text, headers.len() as u16, "blue_title", "center", true)?;
    sh.height(row, 15.75)?;
    let f = Fmt {
        bold: true,
        fill: Some("blue_section"),
        align: Some("center"),
        ..Fmt::default()
    };
    for (i, h) in headers.iter().enumerate() {
        sh.cell(row + 1, 1 + i as u16, &s(*h), f)?;
    }
    Ok(row + 2)
}

fn write_category_performance(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let (sales_, rets) = (sales(df), returns(df));
    sh.title(1, 1, "CATEGORY PERFORMANCE ANALYSIS", 6, "blue_title", "center", true)?;
    sh.height(1, 15.75)?;
    let mut row = blue_section(
        sh,
        4,
        "OVERALL CATEGORY RANKING",
        &[
            "RANK",
            "CATEGORY",
            "SALES UNITS",
            "RETURN UNITS",
            "RETURN RATE (%)",
            "SALES SHARE (%)",
        ],
    )?;
    for (rank, (cat, s_, r, rate)) in top(&agg(df, |p| Some(p.category.clone())), By::Sales, None)
        .into_iter()
        .enumerate()
    {
        sh.line(
            row,
            1,
            &[
                n(rank as i64 + 1),
                s(cat),
                n(s_),
                n(r),
                s(rate_text(rate)),
                s(pct(s_, sales_, 2)),
            ],
            false,
        )?;
        row += 1;
    }
    row = blue_section(
        sh,
        row + 2,
        "MONTH-WISE CATEGORY TREND",
        &["MONTH", "CATEGORY", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for m in months_of(df) {
        for (cat, s_, r, rate) in top(&agg(&of_month(df, m), |p| Some(p.category.clone())), By::Sales, None) {
            sh.line(
                row,
                1,
                &[s(upper_month(m)), s(cat), n(s_), n(r), s(rate_text(rate))],
                false,
            )?;
            row += 1;
        }
    }
    row = blue_section(
        sh,
        row + 2,
        "TOP RETURN REASONS BY CATEGORY",
        &[
            "CATEGORY",
            "RETURN REASON",
            "TOTAL QUANTITY",
            "CATEGORY RETURN %",
            "OVERALL RETURN %",
        ],
    )?;
    let cats: BTreeSet<&String> = df.iter().map(|p| &p.category).collect();
    for cat in cats {
        let part: Vec<&Prep> = df.iter().copied().filter(|p| &p.category == cat).collect();
        let reasons = reason_counts(&part);
        if reasons.is_empty() {
            continue;
        }
        let cat_returns: i64 = reasons.iter().map(|x| x.1).sum();
        for (reason, qty) in reasons.iter().take(5) {
            sh.line(
                row,
                1,
                &[
                    s(cat.clone()),
                    s(reason.clone()),
                    n(*qty),
                    s(pct(*qty, cat_returns, 2)),
                    s(pct(*qty, rets, 2)),
                ],
                false,
            )?;
            row += 1;
        }
        row += 1;
    }
    sh.width(1, 22.71)?;
    sh.width(3, 16.71)?;
    sh.freeze(1, 0)
}

fn write_portal_wise(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let (sales_, rets) = (sales(df), returns(df));
    let portals = top(&agg(df, |p| Some(p.portal.clone())), By::Sales, None);
    let mut row = blue_section(
        sh,
        1,
        "PORTAL WISE SALE RETURN",
        &[
            "PORTAL",
            "SALES UNITS",
            "RETURN UNITS",
            "RETURN RATE (%)",
            "SALES SHARE (%)",
            "RETURN SHARE (%)",
        ],
    )?;
    for (portal, s_, r, rate) in &portals {
        sh.line(
            row,
            1,
            &[
                s(portal.clone()),
                n(*s_),
                n(*r),
                s(rate_text(*rate)),
                s(pct(*s_, sales_, 2)),
                s(pct(*r, rets, 2)),
            ],
            false,
        )?;
        row += 1;
    }
    sh.line(
        row,
        1,
        &[
            s("TOTAL"),
            n(sales_),
            n(rets),
            s(pct(rets, sales_, 2)),
            s("100.00%"),
            s("100.00%"),
        ],
        true,
    )?;
    row += 1;
    let of = |name: &str| -> Vec<&Prep> { df.iter().copied().filter(|p| p.portal == name).collect() };
    row = blue_section(
        sh,
        row + 2,
        "PORTAL WISE BRAND",
        &["PORTAL", "BRAND", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (portal, ..) in &portals {
        for (brand, s_, r, rate) in top(&agg(&of(portal), |p| Some(p.brand.clone())), By::Sales, None) {
            sh.line(
                row,
                1,
                &[s(portal.clone()), s(brand), n(s_), n(r), s(rate_text(rate))],
                false,
            )?;
            row += 1;
        }
    }
    row = blue_section(
        sh,
        row + 2,
        "PORTAL WISE CATEGORY",
        &["PORTAL", "CATEGORY", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for (portal, ..) in &portals {
        for (cat, s_, r, rate) in top(&agg(&of(portal), |p| Some(p.category.clone())), By::Sales, None) {
            sh.line(
                row,
                1,
                &[s(portal.clone()), s(cat), n(s_), n(r), s(rate_text(rate))],
                false,
            )?;
            row += 1;
        }
    }
    row = blue_section(
        sh,
        row + 2,
        "TOP RETURN REASONS BY PORTAL",
        &[
            "PORTAL",
            "RETURN REASON",
            "TOTAL QUANTITY",
            "PORTAL RETURN %",
            "OVERALL RETURN %",
        ],
    )?;
    for (portal, ..) in &portals {
        let reasons = reason_counts(&of(portal));
        let total: i64 = reasons.iter().map(|x| x.1).sum();
        for (reason, qty) in reasons.iter().take(5) {
            sh.line(
                row,
                1,
                &[
                    s(portal.clone()),
                    s(reason.clone()),
                    n(*qty),
                    s(pct(*qty, total, 2)),
                    s(pct(*qty, rets, 2)),
                ],
                false,
            )?;
            row += 1;
        }
        if !reasons.is_empty() {
            row += 1;
        }
    }
    sh.width(1, 16.0)?;
    sh.width(2, 40.0)?;
    for c in 3..7 {
        sh.width(c, 17.0)?;
    }
    sh.freeze(1, 0)
}

fn write_zone_wise(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let known: Vec<&Prep> = df.iter().copied().filter(|p| p.zone.is_some()).collect();
    let (sales_, rets) = (sales(&known), returns(&known));
    let mut row = blue_section(
        sh,
        1,
        "ZONE WISE SALE RETURN",
        &[
            "ZONE",
            "SALES UNITS",
            "RETURN UNITS",
            "RETURN RATE (%)",
            "SALES SHARE (%)",
            "RETURN SHARE (%)",
        ],
    )?;
    let by_zone: HashMap<&str, (i64, i64, f64)> = agg(&known, |p| p.zone)
        .into_iter()
        .map(|(z, s_, r, rate)| (z, (s_, r, rate)))
        .collect();
    for zone in ZONES {
        let (s_, r, rate) = by_zone.get(zone).copied().unwrap_or((0, 0, 0.0));
        sh.line(
            row,
            1,
            &[
                s(zone),
                n(s_),
                n(r),
                s(rate_text(rate)),
                s(pct(s_, sales_, 2)),
                s(pct(r, rets, 2)),
            ],
            false,
        )?;
        row += 1;
    }
    sh.line(
        row,
        1,
        &[
            s("TOTAL"),
            n(sales_),
            n(rets),
            s(pct(rets, sales_, 2)),
            s("100.00%"),
            s("100.00%"),
        ],
        true,
    )?;
    row += 1;
    let missing = sum(df.iter().filter(|p| p.zone.is_none()).map(|p| &p.qty));
    if missing != 0 {
        // the row index is 0-based here (engine.py writes ws.write_string(row, 0, ...)): one row lower
        sh.ws.write_string(
            row,
            0,
            format!("State not available in portal report: {missing} sales units not counted above"),
        )?;
        row += 1;
    }
    let of = |zone: &str| -> Vec<&Prep> { known.iter().copied().filter(|p| p.zone == Some(zone)).collect() };
    row = blue_section(
        sh,
        row + 2,
        "ZONE WISE BRAND",
        &["ZONE", "BRAND", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for zone in ZONES {
        for (brand, s_, r, rate) in top(&agg(&of(zone), |p| Some(p.brand.clone())), By::Sales, None) {
            sh.line(row, 1, &[s(zone), s(brand), n(s_), n(r), s(rate_text(rate))], false)?;
            row += 1;
        }
    }
    row = blue_section(
        sh,
        row + 2,
        "ZONE WISE CATEGORY",
        &["ZONE", "CATEGORY", "SALES UNITS", "RETURN UNITS", "RETURN RATE (%)"],
    )?;
    for zone in ZONES {
        for (cat, s_, r, rate) in top(&agg(&of(zone), |p| Some(p.category.clone())), By::Sales, None) {
            sh.line(row, 1, &[s(zone), s(cat), n(s_), n(r), s(rate_text(rate))], false)?;
            row += 1;
        }
    }
    row = blue_section(
        sh,
        row + 2,
        "TOP RETURN REASONS BY ZONE",
        &[
            "ZONE",
            "RETURN REASON",
            "TOTAL QUANTITY",
            "ZONE RETURN %",
            "OVERALL RETURN %",
        ],
    )?;
    for zone in ZONES {
        let reasons = reason_counts(&of(zone));
        if reasons.is_empty() {
            continue;
        }
        let total: i64 = reasons.iter().map(|x| x.1).sum();
        for (reason, qty) in reasons.iter().take(5) {
            sh.line(
                row,
                1,
                &[
                    s(zone),
                    s(reason.clone()),
                    n(*qty),
                    s(pct(*qty, total, 2)),
                    s(pct(*qty, rets, 2)),
                ],
                false,
            )?;
            row += 1;
        }
        row += 1;
    }
    sh.width(1, 16.0)?;
    sh.width(2, 30.0)?;
    for c in 3..7 {
        sh.width(c, 17.0)?;
    }
    sh.freeze(1, 0)
}

fn write_state_wise(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let (sales_, rets) = (sales(df), returns(df));
    let mut row = blue_section(
        sh,
        1,
        "STATE WISE SALE RETURN",
        &[
            "STATE",
            "ZONE",
            "SALES UNITS",
            "RETURN UNITS",
            "RETURN RATE (%)",
            "SALES SHARE (%)",
            "RETURN SHARE (%)",
        ],
    )?;
    let g = top(
        &agg(df, |p| {
            Some((
                p.state.clone().unwrap_or_else(|| "NOT AVAILABLE".into()),
                p.zone.unwrap_or("-").to_string(),
            ))
        }),
        By::Sales,
        None,
    );
    let (known, unknown): (Vec<_>, Vec<_>) = g.into_iter().partition(|x| x.0.0 != "NOT AVAILABLE");
    for ((state, zone), s_, r, rate) in known.into_iter().chain(unknown) {
        sh.line(
            row,
            1,
            &[
                s(state),
                s(zone),
                n(s_),
                n(r),
                s(rate_text(rate)),
                s(pct(s_, sales_, 2)),
                s(pct(r, rets, 2)),
            ],
            false,
        )?;
        row += 1;
    }
    sh.line(
        row,
        1,
        &[
            s("TOTAL"),
            s(""),
            n(sales_),
            n(rets),
            s(pct(rets, sales_, 2)),
            s("100.00%"),
            s("100.00%"),
        ],
        true,
    )?;
    sh.width(1, 34.0)?;
    sh.width(2, 10.0)?;
    for c in 3..8 {
        sh.width(c, 17.0)?;
    }
    sh.freeze(2, 0)
}

fn write_zone_mapping(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let mut aliases: HashMap<&str, Vec<&str>> = HashMap::new();
    for (alias, state) in STATE_ALIASES {
        aliases.entry(state).or_default().push(alias);
    }
    let mut row = blue_section(
        sh,
        1,
        "STATE TO ZONE MAPPING",
        &["ZONE", "STATE", "CODES / OTHER NAMES"],
    )?;
    for zone in ZONES {
        let mut states: Vec<&str> = STATE_ZONE
            .iter()
            .filter(|(_, z)| *z == zone)
            .map(|(st, _)| *st)
            .collect();
        states.sort_unstable();
        for state in states {
            let codes = aliases.get(state).map(|a| a.join(", ")).unwrap_or_default();
            sh.line(row, 1, &[s(zone), s(state), s(codes)], false)?;
            row += 1;
        }
    }
    row = blue_section(
        sh,
        row + 2,
        "STATE VALUES IN THIS REPORT",
        &[
            "STATE IN PORTAL REPORT",
            "MAPPED STATE",
            "ZONE",
            "SALES UNITS",
            "RETURN UNITS",
        ],
    )?;
    let raw = |p: &Prep| p.raw_state.as_deref().unwrap_or("(blank)").trim().to_string();
    let mut first: HashMap<String, (Option<String>, Option<&'static str>)> = HashMap::new();
    for p in df {
        first.entry(raw(p)).or_insert((p.state.clone(), p.zone));
    }
    for (value, s_, r, _) in top(&agg(df, |p| Some(raw(p))), By::Sales, None) {
        let (state, zone) = first[&value].clone();
        sh.line(
            row,
            1,
            &[
                s(value),
                s(state.unwrap_or_else(|| "NOT MAPPED".into())),
                s(zone.unwrap_or("-")),
                n(s_),
                n(r),
            ],
            false,
        )?;
        row += 1;
    }
    for (c, w) in [(1, 24.0), (2, 40.0), (3, 40.0), (4, 14.0), (5, 14.0)] {
        sh.width(c, w)?;
    }
    sh.freeze(2, 0)
}

fn write_reason_mapping(sh: &mut Sheet, df: &[&Prep]) -> Result<()> {
    let ret: Vec<&Prep> = df.iter().copied().filter(|p| p.is_return).collect();
    let rets = sum(ret.iter().map(|p| &p.qty));
    let counts = reason_counts(df);
    let mut row = blue_section(
        sh,
        1,
        "MERGED RETURN REASONS",
        &["MERGED REASON", "RETURN QTY", "PERCENTAGE"],
    )?;
    for (reason, qty) in &counts {
        sh.line(row, 1, &[s(reason.clone()), n(*qty), s(pct(*qty, rets, 2))], false)?;
        row += 1;
    }
    row = blue_section(
        sh,
        row + 2,
        "REASON VALUES IN THIS REPORT",
        &["MERGED REASON", "REASON IN PORTAL REPORT", "RETURN QTY"],
    )?;
    let order: HashMap<&String, usize> = counts.iter().enumerate().map(|(i, (r, _))| (r, i)).collect();
    let mut g: BTreeMap<(String, String), i64> = BTreeMap::new();
    for p in &ret {
        if let (Some(m), Some(raw)) = (&p.reason, &p.raw_reason) {
            *g.entry((m.clone(), raw.clone())).or_default() += p.qty.unwrap_or(0);
        }
    }
    let mut rows: Vec<((String, String), i64)> = g.into_iter().collect();
    rows.sort_by_key(|((m, _), q)| (order.get(m).copied().unwrap_or(usize::MAX), std::cmp::Reverse(*q)));
    for ((merged, raw), qty) in rows {
        sh.line(row, 1, &[s(merged), s(raw), n(qty)], false)?;
        row += 1;
    }
    for (c, w) in [(1, 44.0), (2, 50.0), (3, 14.0)] {
        sh.width(c, w)?;
    }
    sh.freeze(2, 0)
}

/// Python's `round(x)` of a float (half to even).
fn round_even(x: f64) -> f64 {
    x.round_ties_even()
}

/// Decimal(repr(x)).quantize(Decimal("0.01"), ROUND_HALF_UP): Excel's ROUND of the value Python shows.
pub fn round_half_up_2(x: f64) -> f64 {
    let r = crate::shadow_kit::py_float(x);
    if r.contains('e') || r.contains("inf") || r.contains("nan") {
        return if x.abs() < 1.0 { 0.0 } else { x };
    }
    let neg = r.starts_with('-');
    let body = r.trim_start_matches('-');
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let mut digits: Vec<u8> = format!("{int}{:0<2}", frac.get(..2).unwrap_or(frac))
        .bytes()
        .map(|b| b - b'0')
        .collect();
    if frac.as_bytes().get(2).is_some_and(|d| *d >= b'5') {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let text: String = digits.iter().map(|d| (b'0' + d) as char).collect();
    let (a, b) = text.split_at(text.len() - 2);
    let v: f64 = format!("{a}.{b}").parse().unwrap_or(0.0);
    if neg { -v } else { v }
}

/// Excel's serial number of a time (days since 1899-12-30, the 1900 leap day already counted).
pub fn excel_serial(t: &NaiveDateTime) -> f64 {
    let base = NaiveDate::from_ymd_opt(1899, 12, 30)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or_default();
    let d = *t - base;
    d.num_microseconds().map_or(0.0, |us| us as f64 / 86_400_000_000.0)
}

/// Column 28 as "AB".
fn letter(col: u16) -> String {
    crate::xlsx_look::letter(u32::from(col) + 1)
}

/// engine.MONTHS_TITLE: the heading over the SKU sheets' monthly return % columns.
pub const MONTHS_TITLE: &str = "LAST 12 MONTHS RETURN %";

/// engine.last_months: the `n` order months ending with `latest`, oldest first.
pub fn last_months(latest: NaiveDate, n: i32) -> Vec<NaiveDate> {
    let at = latest.year() * 12 + latest.month0() as i32;
    (0..n)
        .rev()
        .filter_map(|i| NaiveDate::from_ymd_opt((at - i).div_euclid(12), (at - i).rem_euclid(12) as u32 + 1, 1))
        .collect()
}

/// engine.month_rates: (MY SKU, month) -> return units / sale units of that order month; no sale, no entry.
fn month_rates(hist: &[&Prep]) -> HashMap<(String, NaiveDate), f64> {
    let mut g: HashMap<(String, NaiveDate), (i64, i64)> = HashMap::new();
    for p in hist {
        let e = g.entry((p.my_sku.clone(), p.month)).or_default();
        e.0 += p.qty.unwrap_or(0);
        e.1 += p.ret.unwrap_or(0);
    }
    g.into_iter()
        .filter(|(_, (s, _))| *s != 0)
        .map(|(k, (s, r))| (k, r as f64 / s as f64))
        .collect()
}

/// engine.write_sku_pivot: sale, return and reasons per MY SKU, then its return % in each of the last 12 order
/// months ("-" = no sale that month). `hist`: those months' rows (None: no monthly columns).
fn write_sku_pivot(
    ws: &mut Worksheet,
    df: &[&Prep],
    design: &HashMap<String, String>,
    launch: &HashMap<String, NaiveDateTime>,
    hist: Option<&[&Prep]>,
    months: &[NaiveDate],
) -> Result<()> {
    let months: &[NaiveDate] = if hist.is_some() { months } else { &[] };
    let rates = match hist {
        Some(h) if !months.is_empty() => month_rates(h),
        _ => HashMap::new(),
    };
    let g = agg(df, |p| Some(p.my_sku.clone()));
    let reasons: Vec<String> = df
        .iter()
        .filter(|p| p.is_return)
        .filter_map(|p| p.reason.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut by: HashMap<(String, String), i64> = HashMap::new();
    for p in df.iter().filter(|p| p.is_return) {
        if let Some(reason) = &p.reason {
            *by.entry((p.my_sku.clone(), reason.clone())).or_default() += p.qty.unwrap_or(0);
        }
    }
    let mut headers: Vec<String> = [
        "MY SKU",
        "DESIGN NO",
        "PORTAL LAUNCH DATE",
        "SALE UNIT",
        "RETURN TOTAL",
        "RETURN %",
    ]
    .iter()
    .map(|h| h.to_string())
    .collect();
    headers.extend(reasons.iter().cloned());
    let bold = Fmt {
        bold: true,
        no_border: true,
        ..Fmt::default()
    }
    .format();
    let day = Fmt {
        num: Some("DD-MM-YYYY"),
        no_border: true,
        ..Fmt::default()
    }
    .format();
    let two = Fmt {
        num: Some("0.00"),
        no_border: true,
        ..Fmt::default()
    }
    .format();
    let at = headers.len() as u16; // the first month's column
    let whole = Fmt {
        num: Some("0%"),
        no_border: true,
        ..Fmt::default()
    }
    .format();
    let none = Fmt {
        align: Some("right"),
        no_border: true,
        ..Fmt::default()
    }
    .format();
    let mut titles = headers.clone();
    titles.extend(months.iter().map(|m| m.format("%b-%y").to_string()));
    for (j, h) in titles.iter().enumerate() {
        if h.is_empty() {
            ws.write_blank(1, j as u16, &bold)?;
        } else {
            ws.write_string_with_format(1, j as u16, h, &bold)?;
        }
    }
    let mut r: u32 = 2;
    for (sku, sales, rets, _) in &g {
        let rate = if *sales != 0 {
            round_even(*rets as f64 / *sales as f64 * 100.0 * 100.0) / 100.0
        } else {
            0.0
        };
        if !sku.is_empty() {
            ws.write_string(r, 0, sku)?;
        }
        if let Some(d) = design.get(sku)
            && !d.is_empty()
        {
            ws.write_string(r, 1, d)?;
        }
        match launch.get(sku) {
            Some(t) => {
                ws.write_number_with_format(r, 2, excel_serial(t), &day)?;
            }
            None => {
                ws.write_blank(r, 2, &day)?;
            }
        }
        ws.write_number(r, 3, *sales as f64)?;
        ws.write_number(r, 4, *rets as f64)?;
        ws.write_number_with_format(r, 5, rate, &two)?;
        for (j, reason) in reasons.iter().enumerate() {
            let q = by.get(&(sku.clone(), reason.clone())).copied().unwrap_or(0);
            ws.write_number(r, 6 + j as u16, q as f64)?;
        }
        for (j, m) in months.iter().enumerate() {
            let col = at + j as u16;
            match rates.get(&(sku.clone(), *m)) {
                Some(x) => ws.write_number_with_format(r, col, *x, &whole)?,
                None => ws.write_string_with_format(r, col, "-", &none)?,
            };
        }
        r += 1;
    }
    let (first, last) = (3u32, r.max(3));
    let sales_: i64 = g.iter().map(|x| x.1).sum();
    let rets: i64 = g.iter().map(|x| x.2).sum();
    let mut totals: Vec<(u16, i64)> = vec![(4, sales_), (5, rets)];
    for (j, reason) in reasons.iter().enumerate() {
        let q: i64 = by.iter().filter(|((_, x), _)| x == reason).map(|(_, q)| q).sum();
        totals.push((7 + j as u16, q));
    }
    let rate = if sales_ != 0 {
        round_half_up_2(rets as f64 / sales_ as f64 * 100.0)
    } else {
        0.0
    };
    ws.write_string_with_format(0, 0, "Grand Total", &bold)?;
    ws.write_blank(0, 1, &bold)?;
    ws.write_blank(0, 2, &bold)?;
    for (col, value) in totals {
        let l = letter(col - 1);
        ws.write_formula_with_format(
            0,
            col - 1,
            Formula::new(format!("=SUBTOTAL(9,{l}{first}:{l}{last})")).set_result(value.to_string()),
            &bold,
        )?;
    }
    let bold_two = Fmt {
        bold: true,
        num: Some("0.00"),
        no_border: true,
        ..Fmt::default()
    }
    .format();
    ws.write_formula_with_format(
        0,
        5,
        Formula::new("=IFERROR(ROUND(E1/D1*100,2),0)").set_result(rate.to_string()),
        &bold_two,
    )?;
    if !months.is_empty() {
        let center = Fmt {
            bold: true,
            align: Some("center"),
            no_border: true,
            ..Fmt::default()
        }
        .format();
        ws.merge_range(0, at, 0, at + months.len() as u16 - 1, MONTHS_TITLE, &center)?;
    }
    for (c, w) in [(1u16, 13.0), (2, 12.0), (3, 12.0), (6, 9.14)] {
        ws.set_column_width(c - 1, w)?;
    }
    ws.autofilter(1, 0, last - 1, at + months.len() as u16 - 1)?;
    ws.set_freeze_panes(2, 1)?;
    Ok(())
}

/// engine.sheet_title: a sheet name Excel takes, not used yet (any case).
pub fn sheet_title(name: &str, used: &mut BTreeSet<String>) -> String {
    let clean: String = name
        .chars()
        .map(|c| if "[]:*?/\\".contains(c) { '_' } else { c })
        .take(31)
        .collect();
    let mut out = if clean.is_empty() { "Sheet".to_string() } else { clean };
    let base = out.clone();
    let mut i = 2;
    while used.contains(&out.to_lowercase()) {
        out = format!("{}_{i}", base.chars().take(28).collect::<String>());
        i += 1;
    }
    used.insert(out.to_lowercase());
    out
}

/// engine.write_report on prepared lines: the workbook saved at `path`. `hist` / `months`: the rows and the order
/// months of the SKU sheets' LAST 12 MONTHS RETURN %.
pub fn write_report(
    path: &Path,
    df: &[Prep],
    design: &HashMap<String, String>,
    launch: &HashMap<String, NaiveDateTime>,
    hist: Option<&[Prep]>,
    months: &[NaiveDate],
) -> Result<()> {
    let hist_all: Option<Vec<&Prep>> = hist.map(|h| h.iter().collect());
    let all: Vec<&Prep> = df.iter().collect();
    let mut wb = Workbook::new();
    write_summary(
        &mut Sheet {
            ws: wb.add_worksheet().set_name("Summary")?,
        },
        &all,
    )?;
    write_monthly_summary(
        &mut Sheet {
            ws: wb.add_worksheet().set_name("Monthly Summary")?,
        },
        &all,
    )?;
    write_category_performance(
        &mut Sheet {
            ws: wb.add_worksheet().set_name("Category Performance")?,
        },
        &all,
    )?;
    let mut used: BTreeSet<String> = [
        "summary",
        "monthly summary",
        "category performance",
        "all brands",
        "portal wise",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    let portals: BTreeSet<&String> = df.iter().map(|p| &p.portal).collect();
    if portals.len() > 1 {
        write_portal_wise(
            &mut Sheet {
                ws: wb.add_worksheet().set_name("Portal Wise")?,
            },
            &all,
        )?;
    }
    let has_zone = df.iter().any(|p| p.zone.is_some());
    if has_zone {
        write_zone_wise(
            &mut Sheet {
                ws: wb.add_worksheet().set_name("Zone Wise")?,
            },
            &all,
        )?;
        write_state_wise(
            &mut Sheet {
                ws: wb.add_worksheet().set_name("State Wise")?,
            },
            &all,
        )?;
        used.extend(
            ["zone wise", "state wise", "zone mapping"]
                .iter()
                .map(|x| x.to_string()),
        );
    }
    write_sku_pivot(
        wb.add_worksheet().set_name("All Brands")?,
        &all,
        design,
        launch,
        hist_all.as_deref(),
        months,
    )?;
    let brands: BTreeSet<&String> = df.iter().map(|p| &p.brand).collect();
    for brand in brands {
        let name = sheet_title(brand, &mut used);
        let part: Vec<&Prep> = all.iter().copied().filter(|p| &p.brand == brand).collect();
        let part_hist: Option<Vec<&Prep>> = hist_all
            .as_ref()
            .map(|h| h.iter().copied().filter(|p| &p.brand == brand).collect());
        write_sku_pivot(
            wb.add_worksheet().set_name(name)?,
            &part,
            design,
            launch,
            part_hist.as_deref(),
            months,
        )?;
    }
    if has_zone {
        write_zone_mapping(
            &mut Sheet {
                ws: wb.add_worksheet().set_name("Zone Mapping")?,
            },
            &all,
        )?;
    }
    let name = sheet_title("Reason Mapping", &mut used);
    write_reason_mapping(
        &mut Sheet {
            ws: wb.add_worksheet().set_name(name)?,
        },
        &all,
    )?;
    wb.save(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_like_python() {
        assert_eq!(round_half_up_2(2.675), 2.68);
        assert_eq!(round_half_up_2(33.33333333333333), 33.33);
        assert_eq!(round_half_up_2(99.995), 100.0);
        assert_eq!(round_half_up_2(50.0), 50.0);
        assert_eq!(pct(1, 3, 2), "33.33%");
        assert_eq!(pct(1, 0, 1), "0.0%");
        let mut used = BTreeSet::from(["summary".to_string()]);
        assert_eq!(sheet_title("Summary", &mut used), "Summary_2");
        assert_eq!(sheet_title("A/B:C", &mut used), "A_B_C");
    }
}
