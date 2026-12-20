//! Files: read an Excel or CSV file of the task's folder, write a result workbook, send a file to the chat.

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use calamine::{Data, Reader, open_workbook_auto};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::{Tool, ToolCtx, ToolOutput, args, schema};

/// A path inside the task's folder (no `..`, no absolute path).
pub fn inside(workdir: &Path, rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
    {
        bail!("only files of this task's folder can be used (a plain file name)");
    }
    Ok(workdir.join(p))
}

/// Which file and how much of it.
#[derive(Deserialize, JsonSchema)]
pub struct ReadArgs {
    /// File name in the task's folder (.xlsx, .xls, .csv).
    pub path: String,
    /// Sheet name (default: the first).
    #[serde(default)]
    pub sheet: Option<String>,
    /// Rows to show after the header (default 30, at most 200).
    #[serde(default)]
    pub rows: Option<usize>,
}

pub struct ReadFile;

fn cell(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        other => other.to_string(),
    }
}

/// The rows of a sheet or CSV file as text cells.
pub fn read_table(path: &Path, sheet: Option<&str>) -> Result<(String, Vec<Vec<String>>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if ext == "csv" {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let rows = text.lines().map(split_csv).collect();
        return Ok(("csv".into(), rows));
    }
    let mut wb = open_workbook_auto(path).with_context(|| format!("open {}", path.display()))?;
    let names = wb.sheet_names().to_vec();
    let name = match sheet {
        Some(s) => names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(s))
            .cloned()
            .with_context(|| format!("no sheet {s:?} (sheets: {})", names.join(", ")))?,
        None => names
            .first()
            .cloned()
            .context("the workbook has no sheet")?,
    };
    let range = wb.worksheet_range(&name)?;
    Ok((
        name,
        range.rows().map(|r| r.iter().map(cell).collect()).collect(),
    ))
}

/// One CSV line, with quoted fields.
pub fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

#[async_trait]
impl Tool for ReadFile {
    fn name(&self) -> &'static str {
        "read_file"
    }
    fn description(&self) -> &'static str {
        "Read an Excel or CSV file of this task's folder: its header, row count and the first rows."
    }
    fn parameters(&self) -> Value {
        schema::<ReadArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: ReadArgs = args(v)?;
        let path = inside(&ctx.workdir, &a.path)?;
        let (sheet, rows) = read_table(&path, a.sheet.as_deref())?;
        let n = a.rows.unwrap_or(30).min(200);
        let mut lines = vec![format!(
            "{} / {sheet}: {} rows after the header",
            a.path,
            rows.len().saturating_sub(1)
        )];
        for r in rows.iter().take(n + 1) {
            lines.push(r.join(" | "));
        }
        Ok(ToolOutput::text(lines.join("\n")))
    }
}

/// A workbook to write.
#[derive(Deserialize, JsonSchema)]
pub struct WriteArgs {
    /// File name, ending in .xlsx.
    pub name: String,
    pub sheets: Vec<SheetArgs>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SheetArgs {
    pub name: String,
    /// The first row is the header. Numbers stay numbers.
    pub rows: Vec<Vec<Value>>,
}

pub struct WriteXlsx;

/// Writes the workbook; numbers as numbers, the header bold.
pub fn write_workbook(path: &Path, sheets: &[SheetArgs]) -> Result<()> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    for s in sheets {
        let ws = wb.add_worksheet();
        ws.set_name(s.name.chars().take(31).collect::<String>())?;
        for (r, row) in s.rows.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                let (r, c) = (r as u32, c as u16);
                match v {
                    Value::Number(n) => {
                        ws.write_number(r, c, n.as_f64().unwrap_or(0.0))?;
                    }
                    Value::Null => {}
                    Value::String(t) if r == 0 => {
                        ws.write_string_with_format(r, c, t, &bold)?;
                    }
                    Value::String(t) => {
                        ws.write_string(r, c, t)?;
                    }
                    other => {
                        ws.write_string(r, c, other.to_string())?;
                    }
                }
            }
        }
    }
    wb.save(path)?;
    Ok(())
}

#[async_trait]
impl Tool for WriteXlsx {
    fn name(&self) -> &'static str {
        "write_xlsx"
    }
    fn description(&self) -> &'static str {
        "Write a result workbook (one or more sheets of rows) into this task's folder; the coordinator can send it."
    }
    fn parameters(&self) -> Value {
        schema::<WriteArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: WriteArgs = args(v)?;
        if !a.name.to_lowercase().ends_with(".xlsx") {
            bail!("the name must end in .xlsx");
        }
        if a.sheets.is_empty() {
            bail!("give at least one sheet");
        }
        let path = inside(&ctx.workdir, &a.name)?;
        std::fs::create_dir_all(&ctx.workdir)?;
        write_workbook(&path, &a.sheets)?;
        let rows: usize = a
            .sheets
            .iter()
            .map(|s| s.rows.len().saturating_sub(1))
            .sum();
        Ok(ToolOutput {
            text: format!("wrote {} ({rows} rows)", a.name),
            files: vec![path],
        })
    }
}

/// A file to send.
#[derive(Deserialize, JsonSchema)]
pub struct SendArgs {
    pub path: String,
    #[serde(default)]
    pub caption: String,
}

pub struct SendFile;

#[async_trait]
impl Tool for SendFile {
    fn name(&self) -> &'static str {
        "send_file"
    }
    fn description(&self) -> &'static str {
        "Send a file of this task's folder to the owner's chat with the answer."
    }
    fn parameters(&self) -> Value {
        schema::<SendArgs>()
    }
    fn coordinator_only(&self) -> bool {
        true
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: SendArgs = args(v)?;
        let path = inside(&ctx.workdir, &a.path)?;
        if !path.is_file() {
            bail!("no file {} in this task's folder", a.path);
        }
        ctx.ops.send_file(&ctx.chat, &path, &a.caption).await?;
        Ok(ToolOutput::text(format!("sent {}", a.path)))
    }
}
