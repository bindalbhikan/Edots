//! What a saved workbook holds and how it looks, read straight from its XML: every cell's value, formula and
//! style (number format, font, fill, alignment, border), the column widths and formats, the frozen pane and the
//! filter range. Used to copy an Excel sheet's look onto a rewrite (`Xf::format`) and to compare two workbooks
//! cell by cell (`compare`), styles included, which calamine does not read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, FormatPattern, FormatUnderline};
use serde_json::{Value, json};

use crate::shadow_kit::Report;

fn re(p: &str) -> Regex {
    Regex::new(p).expect("regex")
}

static ATTR: LazyLock<Regex> = LazyLock::new(|| re(r#"([\w:]+)\s*=\s*"([^"]*)""#));
static SHEET: LazyLock<Regex> = LazyLock::new(|| re(r"<sheet\b([^>]*?)/?>"));
static REL: LazyLock<Regex> = LazyLock::new(|| re(r"<Relationship\b([^>]*?)/?>"));
static SI: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<si>(.*?)</si>|<si/>"));
static T: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<t(?:\s[^>]*)?>(.*?)</t>"));
static RPH: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<rPh\b.*?</rPh>"));
static NUMFMT: LazyLock<Regex> = LazyLock::new(|| re(r"<numFmt\b([^>]*?)/?>"));
static FONTS: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<fonts\b[^>]*?(?:/>|>(.*?)</fonts>)"));
static FONT: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<font\b[^>]*?(?:/>|>(.*?)</font>)"));
static FILLS: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<fills\b[^>]*?(?:/>|>(.*?)</fills>)"));
static FILL: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<fill\b[^>]*?(?:/>|>(.*?)</fill>)"));
static BORDERS: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<borders\b[^>]*?(?:/>|>(.*?)</borders>)"));
static BORDER: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<border\b[^>]*?(?:/>|>(.*?)</border>)"));
static XFS: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<cellXfs\b[^>]*?(?:/>|>(.*?)</cellXfs>)"));
static XF: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<xf\b([^>]*?)(?:/>|>(.*?)</xf>)"));
static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"<(\w+)\b([^>]*?)/?>"));
static SIDE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?s)<(left|right|top|bottom|start|end)\b([^>]*?)(?:/>|>(.*?)</\w+>)"));
static CELL: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<c\b([^>]*?)(?:/>|>(.*?)</c>)"));
static FORMULA: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<f\b[^>]*?(?:/>|>(.*?)</f>)"));
static V: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<v>(.*?)</v>"));
static IS: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<is>(.*?)</is>"));
static COL: LazyLock<Regex> = LazyLock::new(|| re(r"<col\b([^>]*?)/?>"));
static PANE: LazyLock<Regex> = LazyLock::new(|| re(r"<pane\b([^>]*?)/?>"));
static FILTER: LazyLock<Regex> = LazyLock::new(|| re(r"<autoFilter\b([^>]*?)/?>"));
static ENTITY: LazyLock<Regex> = LazyLock::new(|| re(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);"));

fn attrs(s: &str) -> HashMap<String, String> {
    ATTR.captures_iter(s)
        .map(|c| (c[1].to_string(), unescape(&c[2])))
        .collect()
}

/// XML text with its entities read.
pub fn unescape(s: &str) -> String {
    ENTITY
        .replace_all(s, |c: &regex::Captures| match &c[1] {
            "amp" => "&".to_string(),
            "lt" => "<".to_string(),
            "gt" => ">".to_string(),
            "quot" => "\"".to_string(),
            "apos" => "'".to_string(),
            e => {
                let n = if let Some(h) = e.strip_prefix("#x") {
                    u32::from_str_radix(h, 16).ok()
                } else {
                    e[1..].parse().ok()
                };
                n.and_then(char::from_u32).map(String::from).unwrap_or_default()
            }
        })
        .into_owned()
}

fn on(a: &HashMap<String, String>) -> bool {
    !matches!(a.get("val").map(String::as_str), Some("0" | "false"))
}

/// Excel's built-in number formats by id.
pub fn builtin_format(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "\"$\"#,##0_);(\"$\"#,##0)",
        6 => "\"$\"#,##0_);[Red](\"$\"#,##0)",
        7 => "\"$\"#,##0.00_);(\"$\"#,##0.00)",
        8 => "\"$\"#,##0.00_);[Red](\"$\"#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        37 => "#,##0_);(#,##0)",
        38 => "#,##0_);[Red](#,##0)",
        39 => "#,##0.00_);(#,##0.00)",
        40 => "#,##0.00_);[Red](#,##0.00)",
        41 => r#"_(* #,##0_);_(* \(#,##0\);_(* "-"_);_(@_)"#,
        42 => r#"_("$"* #,##0_);_("$"* \(#,##0\);_("$"* "-"_);_(@_)"#,
        43 => r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#,
        44 => r#"_("$"* #,##0.00_)_("$"* \(#,##0.00\)_("$"* "-"??_)_(@_)"#,
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// A colour as text: "rgb:RRGGBB", "theme:N" (":tint" when tinted), "indexed:N" or "auto".
fn color_of(a: &HashMap<String, String>) -> Option<String> {
    if let Some(rgb) = a.get("rgb") {
        let tail: String = rgb
            .chars()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Some(format!("rgb:{}", tail.to_uppercase()));
    }
    if let Some(t) = a.get("theme") {
        let tint = a.get("tint").and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        return Some(if tint.abs() < 1e-9 {
            format!("theme:{t}")
        } else {
            format!("theme:{t}:{tint:.3}")
        });
    }
    if let Some(i) = a.get("indexed") {
        return Some(format!("indexed:{i}"));
    }
    if a.get("auto").is_some_and(|v| v == "1" || v == "true") {
        return Some("auto".into());
    }
    None
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Font {
    pub name: Option<String>,
    pub size: Option<f64>,
    pub bold: bool,
    pub italic: bool,
    pub underline: Option<String>,
    pub strike: bool,
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fill {
    pub pattern: Option<String>,
    pub fg: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Align {
    pub horizontal: Option<String>,
    pub vertical: Option<String>,
    pub wrap: bool,
}

/// left, right, top, bottom: (style, colour).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Border {
    pub sides: [Option<(String, Option<String>)>; 4],
}

/// One cell style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Xf {
    pub numfmt: String,
    pub font: Font,
    pub fill: Fill,
    pub align: Align,
    pub border: Border,
}

impl Font {
    /// The font as Excel shows it: a missing name, size or colour is the workbook default.
    pub fn shown(&self) -> Value {
        json!({
            "name": self.name.clone().unwrap_or_else(|| "Calibri".into()),
            "size": self.size.unwrap_or(11.0),
            "bold": self.bold,
            "italic": self.italic,
            "underline": self.underline.clone().unwrap_or_default(),
            "strike": self.strike,
            "color": self.color.clone().unwrap_or_else(|| "theme:1".into()),
        })
    }
}

impl Xf {
    /// The style as Excel shows it, to compare two workbooks' cells.
    pub fn shown(&self) -> Value {
        let pattern = self.fill.pattern.clone().unwrap_or_else(|| "none".into());
        let fg = if pattern == "none" { None } else { self.fill.fg.clone() };
        let horizontal = self.align.horizontal.clone().filter(|h| h != "general");
        let vertical = self.align.vertical.clone().filter(|v| v != "bottom");
        let sides: Vec<Value> = self
            .border
            .sides
            .iter()
            .map(|s| match s {
                Some((style, color)) if style != "none" => {
                    json!([style, color.clone().unwrap_or_else(|| "auto".into())])
                }
                _ => Value::Null,
            })
            .collect();
        json!({
            "number format": self.numfmt,
            "font": self.font.shown(),
            "fill": [pattern, fg],
            "alignment": [horizontal, vertical, self.align.wrap],
            "border": sides,
        })
    }

    /// This style as a rust_xlsxwriter format.
    pub fn format(&self) -> Format {
        let mut f = Format::new();
        if self.numfmt != "General" {
            f = f.set_num_format(&self.numfmt);
        }
        f = font_format(f, &self.font);
        if let Some(p) = self.fill.pattern.as_deref().and_then(pattern_of) {
            f = f.set_pattern(p);
            if let Some(c) = self.fill.fg.as_deref().and_then(color) {
                f = f.set_background_color(c);
            }
        }
        if let Some(h) = self.align.horizontal.as_deref().and_then(horizontal_of) {
            f = f.set_align(h);
        }
        if let Some(v) = self.align.vertical.as_deref().and_then(vertical_of) {
            f = f.set_align(v);
        }
        if self.align.wrap {
            f = f.set_text_wrap();
        }
        for (i, side) in self.border.sides.iter().enumerate() {
            let Some((style, c)) = side else { continue };
            let Some(b) = border_of(style) else { continue };
            let c = c.as_deref().and_then(color);
            f = match i {
                0 => {
                    let f = f.set_border_left(b);
                    if let Some(c) = c { f.set_border_left_color(c) } else { f }
                }
                1 => {
                    let f = f.set_border_right(b);
                    if let Some(c) = c {
                        f.set_border_right_color(c)
                    } else {
                        f
                    }
                }
                2 => {
                    let f = f.set_border_top(b);
                    if let Some(c) = c { f.set_border_top_color(c) } else { f }
                }
                _ => {
                    let f = f.set_border_bottom(b);
                    if let Some(c) = c {
                        f.set_border_bottom_color(c)
                    } else {
                        f
                    }
                }
            };
        }
        f
    }
}

/// A font's settings on a format.
pub fn font_format(mut f: Format, font: &Font) -> Format {
    if let Some(n) = &font.name {
        f = f.set_font_name(n);
    }
    if let Some(s) = font.size {
        f = f.set_font_size(s);
    }
    if font.bold {
        f = f.set_bold();
    }
    if font.italic {
        f = f.set_italic();
    }
    if let Some(u) = &font.underline {
        f = f.set_underline(match u.as_str() {
            "double" => FormatUnderline::Double,
            "singleAccounting" => FormatUnderline::SingleAccounting,
            "doubleAccounting" => FormatUnderline::DoubleAccounting,
            _ => FormatUnderline::Single,
        });
    }
    if font.strike {
        f = f.set_font_strikethrough();
    }
    if let Some(c) = font.color.as_deref().and_then(color) {
        f = f.set_font_color(c);
    }
    f
}

/// The tints rust_xlsxwriter writes for theme colour `n`'s shades 1-5.
fn theme_tints(n: u8) -> [f64; 5] {
    match n {
        0 => [-0.05, -0.15, -0.25, -0.35, -0.5],
        1 => [0.5, 0.35, 0.25, 0.15, 0.05],
        2 => [-0.1, -0.25, -0.5, -0.75, -0.9],
        _ => [0.8, 0.6, 0.4, -0.25, -0.5],
    }
}

/// A colour (as `color_of` writes it) for rust_xlsxwriter.
pub fn color(c: &str) -> Option<Color> {
    let mut parts = c.split(':');
    match parts.next()? {
        "rgb" => u32::from_str_radix(parts.next()?, 16).ok().map(Color::RGB),
        "theme" => {
            let n: u8 = parts.next()?.parse().ok()?;
            let tint: f64 = parts.next().and_then(|t| t.parse().ok()).unwrap_or(0.0);
            let shade = if tint.abs() < 1e-9 {
                0
            } else {
                theme_tints(n)
                    .iter()
                    .position(|t| (t - tint).abs() < 0.002)
                    .map_or(0, |i| i as u8 + 1)
            };
            Some(Color::Theme(n, shade))
        }
        "auto" => Some(Color::Automatic),
        _ => None,
    }
}

fn pattern_of(p: &str) -> Option<FormatPattern> {
    Some(match p {
        "solid" => FormatPattern::Solid,
        "mediumGray" => FormatPattern::MediumGray,
        "darkGray" => FormatPattern::DarkGray,
        "lightGray" => FormatPattern::LightGray,
        "darkHorizontal" => FormatPattern::DarkHorizontal,
        "darkVertical" => FormatPattern::DarkVertical,
        "darkDown" => FormatPattern::DarkDown,
        "darkUp" => FormatPattern::DarkUp,
        "darkGrid" => FormatPattern::DarkGrid,
        "darkTrellis" => FormatPattern::DarkTrellis,
        "lightHorizontal" => FormatPattern::LightHorizontal,
        "lightVertical" => FormatPattern::LightVertical,
        "lightDown" => FormatPattern::LightDown,
        "lightUp" => FormatPattern::LightUp,
        "lightGrid" => FormatPattern::LightGrid,
        "lightTrellis" => FormatPattern::LightTrellis,
        "gray125" => FormatPattern::Gray125,
        "gray0625" => FormatPattern::Gray0625,
        _ => return None,
    })
}

fn horizontal_of(h: &str) -> Option<FormatAlign> {
    Some(match h {
        "left" => FormatAlign::Left,
        "center" => FormatAlign::Center,
        "right" => FormatAlign::Right,
        "fill" => FormatAlign::Fill,
        "justify" => FormatAlign::Justify,
        "centerContinuous" => FormatAlign::CenterAcross,
        "distributed" => FormatAlign::Distributed,
        _ => return None,
    })
}

fn vertical_of(v: &str) -> Option<FormatAlign> {
    Some(match v {
        "top" => FormatAlign::Top,
        "center" => FormatAlign::VerticalCenter,
        "justify" => FormatAlign::VerticalJustify,
        "distributed" => FormatAlign::VerticalDistributed,
        _ => return None,
    })
}

fn border_of(s: &str) -> Option<FormatBorder> {
    Some(match s {
        "thin" => FormatBorder::Thin,
        "medium" => FormatBorder::Medium,
        "dashed" => FormatBorder::Dashed,
        "dotted" => FormatBorder::Dotted,
        "thick" => FormatBorder::Thick,
        "double" => FormatBorder::Double,
        "hair" => FormatBorder::Hair,
        "mediumDashed" => FormatBorder::MediumDashed,
        "dashDot" => FormatBorder::DashDot,
        "mediumDashDot" => FormatBorder::MediumDashDot,
        "dashDotDot" => FormatBorder::DashDotDot,
        "mediumDashDotDot" => FormatBorder::MediumDashDotDot,
        "slantDashDot" => FormatBorder::SlantDashDot,
        _ => return None,
    })
}

/// A cell's value as saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Empty,
    Str(String),
    Num(f64),
    Bool(bool),
    Err(String),
}

impl Kind {
    fn shown(&self) -> Value {
        match self {
            Kind::Empty => Value::Null,
            Kind::Str(s) if s.is_empty() => Value::Null,
            Kind::Str(s) => json!(s),
            Kind::Num(n) => json!(n),
            Kind::Bool(b) => json!(b),
            Kind::Err(e) => json!(format!("error {e}")),
        }
    }

    fn same(&self, other: &Kind) -> bool {
        match (self, other) {
            (Kind::Num(a), Kind::Num(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0),
            _ => self.shown() == other.shown(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub style: usize,
    pub kind: Kind,
    pub formula: Option<String>,
}

impl Cell {
    /// Has a value or a formula (openpyxl's `value not in (None, "")`).
    pub fn filled(&self) -> bool {
        self.formula.is_some() || !matches!(&self.kind, Kind::Empty) && self.kind != Kind::Str(String::new())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Col {
    pub width: Option<f64>,
    pub style: Option<usize>,
    /// The first column of its `<col>` element (openpyxl keys a column's settings on that one only).
    pub first: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub x: u32,
    pub y: u32,
    pub state: String,
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub name: String,
    /// (row, column), 1-based.
    pub cells: BTreeMap<(u32, u32), Cell>,
    pub cols: BTreeMap<u32, Col>,
    pub pane: Option<Pane>,
    pub filter: Option<String>,
}

impl Sheet {
    pub fn max_column(&self) -> u32 {
        self.cells.keys().map(|k| k.1).max().unwrap_or(1)
    }
}

/// A workbook's sheets and styles.
pub struct Look {
    pub sheets: Vec<Sheet>,
    pub xfs: Vec<Xf>,
}

/// "AB12" as (12, 28).
pub fn cell_at(r: &str) -> Option<(u32, u32)> {
    let letters: String = r.chars().take_while(char::is_ascii_alphabetic).collect();
    let row: u32 = r[letters.len()..].parse().ok()?;
    let mut col = 0u32;
    for ch in letters.chars() {
        col = col * 26 + (ch.to_ascii_uppercase() as u32 - 'A' as u32 + 1);
    }
    Some((row, col))
}

/// Column 28 as "AB".
pub fn letter(mut col: u32) -> String {
    let mut s = Vec::new();
    while col > 0 {
        let m = (col - 1) % 26;
        s.push((b'A' + m as u8) as char);
        col = (col - 1) / 26;
    }
    s.iter().rev().collect()
}

/// Excel's column width in pixels for a saved width (7-pixel digits).
pub fn pixels(width: f64) -> u32 {
    (((256.0 * width + 18.0) / 256.0) * 7.0).floor() as u32
}

fn part(zip: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> Option<String> {
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

impl Look {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let mut zip =
            zip::ZipArchive::new(std::io::Cursor::new(bytes)).with_context(|| format!("{}", path.display()))?;
        let workbook = part(&mut zip, "xl/workbook.xml").unwrap_or_default();
        let rels = part(&mut zip, "xl/_rels/workbook.xml.rels").unwrap_or_default();
        let targets: HashMap<String, String> = REL
            .captures_iter(&rels)
            .map(|c| attrs(&c[1]))
            .filter_map(|a| {
                let t = a.get("Target")?;
                let t = match t.strip_prefix('/') {
                    Some(abs) => abs.to_string(),
                    None => format!("xl/{t}"),
                };
                Some((a.get("Id")?.clone(), t))
            })
            .collect();
        let strings: Vec<String> = part(&mut zip, "xl/sharedStrings.xml")
            .map(|s| {
                SI.captures_iter(&s)
                    .map(|c| {
                        let inner = c.get(1).map_or("", |m| m.as_str());
                        let inner = RPH.replace_all(inner, "");
                        T.captures_iter(&inner).map(|t| unescape(&t[1])).collect::<String>()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let xfs = styles(&part(&mut zip, "xl/styles.xml").unwrap_or_default());
        let mut sheets = vec![];
        for c in SHEET.captures_iter(&workbook) {
            let a = attrs(&c[1]);
            let name = a.get("name").cloned().unwrap_or_default();
            let target = a
                .get("r:id")
                .and_then(|id| targets.get(id))
                .cloned()
                .unwrap_or_default();
            let xml = part(&mut zip, &target).unwrap_or_default();
            sheets.push(sheet(name, &xml, &strings));
        }
        Ok(Self { sheets, xfs })
    }

    pub fn sheet(&self, name: &str) -> Option<&Sheet> {
        self.sheets.iter().find(|s| s.name == name)
    }

    pub fn xf(&self, i: usize) -> Xf {
        self.xfs.get(i).cloned().unwrap_or_default()
    }

    /// The style of a cell (the default one when the cell is not saved).
    pub fn cell_xf(&self, sheet: &Sheet, at: (u32, u32)) -> Xf {
        self.xf(sheet.cells.get(&at).map_or(0, |c| c.style))
    }
}

fn sheet(name: String, xml: &str, strings: &[String]) -> Sheet {
    let mut s = Sheet {
        name,
        ..Default::default()
    };
    // the sheet data, so a <c> inside a comment or extension is not read
    let data = xml
        .find("<sheetData")
        .map(|i| &xml[i..xml.rfind("</sheetData>").unwrap_or(xml.len())])
        .unwrap_or("");
    for c in CELL.captures_iter(data) {
        let a = attrs(&c[1]);
        let Some(at) = a.get("r").and_then(|r| cell_at(r)) else {
            continue;
        };
        let inner = c.get(2).map_or("", |m| m.as_str());
        let formula = FORMULA
            .captures(inner)
            .map(|f| unescape(f.get(1).map_or("", |m| m.as_str())));
        let v = V.captures(inner).map(|v| unescape(&v[1]));
        let kind = match a.get("t").map(String::as_str) {
            Some("s") => v
                .and_then(|i| i.trim().parse::<usize>().ok())
                .and_then(|i| strings.get(i).cloned())
                .map_or(Kind::Empty, Kind::Str),
            Some("str") => Kind::Str(v.unwrap_or_default()),
            Some("inlineStr") => Kind::Str(
                IS.captures(inner)
                    .map(|m| T.captures_iter(&m[1]).map(|t| unescape(&t[1])).collect())
                    .unwrap_or_default(),
            ),
            Some("b") => v.map_or(Kind::Empty, |x| Kind::Bool(x.trim() == "1" || x.trim() == "true")),
            Some("e") => v.map_or(Kind::Empty, Kind::Err),
            _ => match v {
                Some(x) if !x.trim().is_empty() => x.trim().parse().map_or(Kind::Str(x), Kind::Num),
                _ => Kind::Empty,
            },
        };
        let style = a.get("s").and_then(|x| x.parse().ok()).unwrap_or(0);
        s.cells.insert(at, Cell { style, kind, formula });
    }
    for c in COL.captures_iter(xml) {
        let a = attrs(&c[1]);
        let (Some(min), Some(max)) = (
            a.get("min").and_then(|x| x.parse::<u32>().ok()),
            a.get("max").and_then(|x| x.parse::<u32>().ok()),
        ) else {
            continue;
        };
        for col in min..=max.min(min + 16_384) {
            s.cols.insert(
                col,
                Col {
                    width: a.get("width").and_then(|x| x.parse().ok()),
                    style: a.get("style").and_then(|x| x.parse().ok()),
                    first: col == min,
                },
            );
        }
    }
    if let Some(p) = PANE.captures(xml) {
        let a = attrs(&p[1]);
        let n = |k: &str| a.get(k).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0) as u32;
        s.pane = Some(Pane {
            x: n("xSplit"),
            y: n("ySplit"),
            state: a.get("state").cloned().unwrap_or_else(|| "split".into()),
        });
    }
    s.filter = FILTER.captures(xml).and_then(|f| attrs(&f[1]).get("ref").cloned());
    s
}

fn styles(xml: &str) -> Vec<Xf> {
    let mut formats: HashMap<u32, String> = HashMap::new();
    for c in NUMFMT.captures_iter(xml) {
        let a = attrs(&c[1]);
        if let (Some(id), Some(code)) = (a.get("numFmtId").and_then(|x| x.parse().ok()), a.get("formatCode")) {
            formats.insert(id, code.clone());
        }
    }
    let section = |r: &Regex| {
        r.captures(xml)
            .and_then(|c| c.get(1))
            .map_or(String::new(), |m| m.as_str().to_string())
    };
    let fonts: Vec<Font> = FONT
        .captures_iter(&section(&FONTS))
        .map(|c| {
            let mut f = Font::default();
            for t in TAG.captures_iter(c.get(1).map_or("", |m| m.as_str())) {
                let a = attrs(&t[2]);
                match &t[1] {
                    "name" => f.name = a.get("val").cloned(),
                    "sz" => f.size = a.get("val").and_then(|x| x.parse().ok()),
                    "b" => f.bold = on(&a),
                    "i" => f.italic = on(&a),
                    "strike" => f.strike = on(&a),
                    "u" => {
                        let u = a.get("val").cloned().unwrap_or_else(|| "single".into());
                        f.underline = (u != "none").then_some(u);
                    }
                    "color" => f.color = color_of(&a),
                    _ => {}
                }
            }
            f
        })
        .collect();
    let fills: Vec<Fill> = FILL
        .captures_iter(&section(&FILLS))
        .map(|c| {
            let inner = c.get(1).map_or("", |m| m.as_str());
            let mut f = Fill::default();
            for t in TAG.captures_iter(inner) {
                let a = attrs(&t[2]);
                match &t[1] {
                    "patternFill" => f.pattern = a.get("patternType").cloned(),
                    "gradientFill" => f.pattern = Some("gradient".into()),
                    "fgColor" => f.fg = color_of(&a),
                    _ => {}
                }
            }
            f
        })
        .collect();
    let borders: Vec<Border> = BORDER
        .captures_iter(&section(&BORDERS))
        .map(|c| {
            let mut b = Border::default();
            for s in SIDE.captures_iter(c.get(1).map_or("", |m| m.as_str())) {
                let i = match &s[1] {
                    "left" | "start" => 0,
                    "right" | "end" => 1,
                    "top" => 2,
                    _ => 3,
                };
                let a = attrs(&s[2]);
                let color = s
                    .get(3)
                    .and_then(|inner| TAG.captures(inner.as_str()))
                    .and_then(|t| color_of(&attrs(&t[2])));
                b.sides[i] = a.get("style").map(|st| (st.clone(), color));
            }
            b
        })
        .collect();
    XF.captures_iter(&section(&XFS))
        .map(|c| {
            let a = attrs(&c[1]);
            let n = |k: &str| a.get(k).and_then(|x| x.parse::<usize>().ok()).unwrap_or(0);
            let id = n("numFmtId") as u32;
            let numfmt = formats
                .get(&id)
                .cloned()
                .or_else(|| builtin_format(id).map(str::to_string))
                .unwrap_or_else(|| "General".into());
            let mut align = Align::default();
            if let Some(inner) = c.get(2)
                && let Some(t) = TAG.captures_iter(inner.as_str()).find(|t| &t[1] == "alignment")
            {
                let al = attrs(&t[2]);
                align.horizontal = al.get("horizontal").cloned();
                align.vertical = al.get("vertical").cloned();
                align.wrap = al.get("wrapText").is_some_and(|w| w == "1" || w == "true");
            }
            Xf {
                numfmt,
                font: fonts.get(n("fontId")).cloned().unwrap_or_default(),
                fill: fills.get(n("fillId")).cloned().unwrap_or_default(),
                align,
                border: borders.get(n("borderId")).cloned().unwrap_or_default(),
            }
        })
        .collect()
}

/// How much of two workbooks `compare` checks.
#[derive(Clone, Copy, PartialEq)]
pub enum Depth {
    /// values, formulas, styles, column widths and formats, pane and filter
    Full,
    /// values and formulas only
    Values,
}

/// Compare one sheet of two workbooks; adds a check named `label` to the report (up to 12 differences listed).
pub fn compare_sheet(r: &mut Report, label: &str, py: (&Look, &Sheet), rs: (&Look, &Sheet), depth: Depth) -> bool {
    let (pl, ps) = py;
    let (rl, rsh) = rs;
    let mut diffs: Vec<Value> = vec![];
    let mut count = 0usize;
    // what kind of difference and in which columns: no cell content, so the public log can carry it
    let mut kinds: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut where_: BTreeSet<u32> = BTreeSet::new();
    let mut note = |kind: &'static str, column: Option<u32>, d: Value| {
        count += 1;
        *kinds.entry(kind).or_default() += 1;
        if let Some(c) = column {
            where_.insert(c);
        }
        if diffs.len() < 12 {
            diffs.push(d);
        }
    };
    let keys: BTreeSet<(u32, u32)> = ps.cells.keys().chain(rsh.cells.keys()).copied().collect();
    let empty = Cell {
        style: 0,
        kind: Kind::Empty,
        formula: None,
    };
    for at in keys {
        let a = ps.cells.get(&at).unwrap_or(&empty);
        let b = rsh.cells.get(&at).unwrap_or(&empty);
        let name = format!("{}{}", letter(at.1), at.0);
        // a formula's saved result is whatever the writer put there (openpyxl writes none): Excel works it out again
        let both_formulas = a.formula.is_some() && b.formula.is_some();
        if !both_formulas && !a.kind.same(&b.kind) {
            note(
                "value",
                Some(at.1),
                json!({"cell": name, "python": a.kind.shown(), "rust": b.kind.shown()}),
            );
        }
        if a.formula != b.formula {
            note(
                "formula",
                Some(at.1),
                json!({"cell": name, "python formula": a.formula, "rust formula": b.formula}),
            );
        }
        if depth == Depth::Full {
            let (x, y) = (pl.xf(a.style).shown(), rl.xf(b.style).shown());
            if x != y {
                note(
                    "style",
                    Some(at.1),
                    json!({"cell": name, "python style": x, "rust style": y}),
                );
            }
        }
    }
    if depth == Depth::Full {
        let cols: BTreeSet<u32> = ps.cols.keys().chain(rsh.cols.keys()).copied().collect();
        for c in cols {
            let (a, b) = (ps.cols.get(&c), rsh.cols.get(&c));
            let px = |x: Option<&Col>| x.and_then(|x| x.width).map(pixels);
            let fmt = |l: &Look, x: Option<&Col>| x.and_then(|x| x.style).map(|s| l.xf(s).numfmt);
            if px(a) != px(b) {
                note(
                    "width",
                    Some(c),
                    json!({"column": letter(c), "python width (pixels)": px(a), "rust width (pixels)": px(b)}),
                );
            }
            let (fa, fb) = (fmt(pl, a), fmt(rl, b));
            let general = |f: &Option<String>| f.as_deref().is_none_or(|f| f == "General");
            if fa != fb && !(general(&fa) && general(&fb)) {
                note(
                    "column format",
                    Some(c),
                    json!({"column": letter(c), "python format": fa, "rust format": fb}),
                );
            }
        }
        let frozen = |p: &Option<Pane>| p.as_ref().map(|p| (p.x, p.y, p.state.clone()));
        if frozen(&ps.pane) != frozen(&rsh.pane) {
            note(
                "pane",
                None,
                json!({"pane": "frozen", "python": frozen(&ps.pane), "rust": frozen(&rsh.pane)}),
            );
        }
        if ps.filter != rsh.filter {
            note(
                "filter",
                None,
                json!({"filter": "range", "python": ps.filter, "rust": rsh.filter}),
            );
        }
    }
    let same = count == 0;
    let summary = if same {
        format!("{} cells the same", ps.cells.len())
    } else {
        let kinds = kinds
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut columns = where_.iter().take(8).map(|&c| letter(c)).collect::<Vec<_>>();
        if where_.len() > 8 {
            columns.push(format!("{} more", where_.len() - 8));
        }
        let headers = header_names(ps, &where_);
        let columns = if columns.is_empty() {
            String::new()
        } else if headers.is_empty() {
            format!("; columns {}", columns.join(" "))
        } else {
            format!("; columns {} ({headers})", columns.join(" "))
        };
        format!("{count} difference(s): {kinds}{columns}")
    };
    r.add(label, same, summary, Value::Array(diffs));
    same
}

/// The row-1 headers of `columns` in a sheet (Python's), up to 8, joined: column names only, never cell content.
fn header_names(sheet: &Sheet, columns: &BTreeSet<u32>) -> String {
    columns
        .iter()
        .take(8)
        .filter_map(|&c| match sheet.cells.get(&(1, c)).map(|cell| &cell.kind) {
            Some(Kind::Str(t)) => Some(t.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// openpyxl saves a text cell that reads exactly like an Excel error ("#N/A", "#REF!", ...) as that error, not as
/// text. rust_xlsxwriter has no error cells, so after a save this turns such text cells into errors the same way.
pub fn openpyxl_errors(path: &Path) -> Result<()> {
    const ERRORS: [&str; 7] = ["#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A"];
    static SI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<si>(.*?)</si>").expect("regex"));
    static PLAIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^<t(?: xml:space="preserve")?>([^<]*)</t>$"#).expect("regex"));
    static CELL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<c r="([A-Z]+[0-9]+)"((?: s="[0-9]+")?) t="s"><v>([0-9]+)</v></c>"#).expect("regex")
    });
    let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let Some(strings) = part(&mut zip, "xl/sharedStrings.xml") else {
        return Ok(());
    };
    let errors: HashMap<String, &str> = SI
        .captures_iter(&strings)
        .enumerate()
        .filter_map(|(n, c)| {
            let text = PLAIN.captures(&c[1])?.get(1)?.as_str().replace("&amp;", "&");
            ERRORS.iter().find(|e| **e == text).map(|e| (n.to_string(), *e))
        })
        .collect();
    if errors.is_empty() {
        return Ok(());
    }
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name()?.to_string();
        let mut body = Vec::new();
        entry.read_to_end(&mut body)?;
        if name.starts_with("xl/worksheets/") && name.ends_with(".xml") {
            let xml = String::from_utf8(body)?;
            let done = CELL.replace_all(&xml, |c: &regex::Captures| match errors.get(&c[3]) {
                Some(e) => format!(r#"<c r="{}"{} t="e"><v>{}</v></c>"#, &c[1], &c[2], e),
                None => c[0].to_string(),
            });
            body = done.into_owned().into_bytes();
        }
        out.start_file(name, opts)?;
        std::io::Write::write_all(&mut out, &body)?;
    }
    let data = out.finish()?.into_inner();
    std::fs::write(path, data)?;
    Ok(())
}
