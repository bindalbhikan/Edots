//! `run_query` (docs/edots/plan.md, Data engine): DuckDB SQL over copies of the task's saved files, for the Analyst
//! sub-agent's dynamic workings. Each file becomes a table named after it (CSV, Parquet; Excel sheets are turned
//! into CSV first with calamine). After loading, DuckDB's external access is switched off and the settings locked,
//! so a query cannot read other files or URLs. Only one SELECT (or WITH ... SELECT) runs.

use anyhow::{Result, bail};
use async_trait::async_trait;
use edots_tools::{Tool, ToolCtx, ToolOutput, args, schema};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// A query.
#[derive(Deserialize, JsonSchema)]
pub struct QueryArgs {
    /// File names in the task's folder (.csv, .parquet, .xlsx); each becomes a table named after the file (letters,
    /// digits and _ only, e.g. "Orders Nov.xlsx" is orders_nov).
    pub files: Vec<String>,
    /// One SELECT (or WITH ... SELECT) over those tables.
    pub sql: String,
    /// Also write the whole result to this .xlsx file in the task's folder.
    #[serde(default)]
    pub out: Option<String>,
}

/// The table name of a file: its name without the extension, lower case, other characters as `_`.
pub fn table_name(file: &str) -> String {
    let stem = std::path::Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("t")
        .to_lowercase();
    let mut t: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    while t.contains("__") {
        t = t.replace("__", "_");
    }
    let t = t.trim_matches('_').to_string();
    if t.is_empty() || t.starts_with(|c: char| c.is_ascii_digit()) {
        format!("t_{t}")
    } else {
        t
    }
}

/// One read-only statement: a SELECT or WITH, no semicolon inside, none of the words that change or reach out.
pub fn check_sql(sql: &str) -> Result<String> {
    let s = sql.trim().trim_end_matches(';').trim();
    let lower = s.to_lowercase();
    if !(lower.starts_with("select") || lower.starts_with("with")) {
        bail!("only one SELECT (or WITH ... SELECT) is allowed");
    }
    if s.contains(';') {
        bail!("one statement only");
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .collect();
    for bad in [
        "insert",
        "update",
        "delete",
        "drop",
        "create",
        "alter",
        "attach",
        "detach",
        "copy",
        "export",
        "import",
        "install",
        "load",
        "pragma",
        "set",
        "reset",
        "call",
        "checkpoint",
        "vacuum",
    ] {
        if words.contains(&bad) {
            bail!("{bad} is not allowed in a query");
        }
    }
    for f in [
        "read_csv",
        "read_parquet",
        "read_json",
        "read_text",
        "read_blob",
        "glob",
        "http",
        "s3",
    ] {
        if lower.contains(f) {
            bail!("{f} is not allowed: query the tables of the files given");
        }
    }
    Ok(s.to_string())
}

/// The `run_query` tool.
#[derive(Default)]
pub struct RunQuery;

#[async_trait]
impl Tool for RunQuery {
    fn name(&self) -> &'static str {
        "run_query"
    }
    fn description(&self) -> &'static str {
        "Run one SQL SELECT (DuckDB) over files of this task's folder: each file is a table named after it. Returns \
         the first rows and the row count; `out` also writes the whole result to an Excel file."
    }
    fn parameters(&self) -> Value {
        schema::<QueryArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: QueryArgs = args(v)?;
        let sql = check_sql(&a.sql)?;
        if a.files.is_empty() || a.files.len() > 20 {
            bail!("give 1 to 20 files");
        }
        let mut paths = Vec::new();
        for f in &a.files {
            let p = edots_tools::files::inside(&ctx.workdir, f)?;
            if !p.is_file() {
                bail!("no file {f} in this task's folder");
            }
            paths.push((table_name(f), p));
        }
        let out = match &a.out {
            Some(o) if o.to_lowercase().ends_with(".xlsx") => {
                Some(edots_tools::files::inside(&ctx.workdir, o)?)
            }
            Some(_) => bail!("out must end in .xlsx"),
            None => None,
        };
        let workdir = ctx.workdir.clone();
        tokio::task::spawn_blocking(move || engine::run(&workdir, &paths, &sql, out.as_deref()))
            .await
            .map_err(|e| anyhow::anyhow!("query stopped: {e}"))?
    }
}

#[cfg(feature = "duckdb")]
mod engine {
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result};
    use duckdb::Connection;
    use duckdb::types::Value as DValue;
    use edots_tools::ToolOutput;
    use edots_tools::files::{SheetArgs, read_table, write_workbook};
    use serde_json::{Value, json};

    fn quote(p: &Path) -> String {
        format!("'{}'", p.display().to_string().replace('\'', "''"))
    }

    fn cell(v: DValue) -> Value {
        match v {
            DValue::Null => Value::Null,
            DValue::Boolean(b) => json!(b),
            DValue::TinyInt(i) => json!(i),
            DValue::SmallInt(i) => json!(i),
            DValue::Int(i) => json!(i),
            DValue::BigInt(i) => json!(i),
            DValue::UTinyInt(i) => json!(i),
            DValue::USmallInt(i) => json!(i),
            DValue::UInt(i) => json!(i),
            DValue::UBigInt(i) => json!(i),
            DValue::HugeInt(i) => json!(i.to_string()),
            DValue::Float(f) => json!(f),
            DValue::Double(f) => json!(f),
            DValue::Text(s) => json!(s),
            other => json!(format!("{other:?}")),
        }
    }

    fn show(v: &Value) -> String {
        match v {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }

    pub fn run(
        workdir: &Path,
        files: &[(String, PathBuf)],
        sql: &str,
        out: Option<&Path>,
    ) -> Result<ToolOutput> {
        let conn = Connection::open_in_memory()?;
        let tmp = workdir.join(".query");
        std::fs::create_dir_all(&tmp)?;
        for (table, path) in files {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            let source = match ext.as_str() {
                "csv" => format!("read_csv_auto({}, header = true)", quote(path)),
                "parquet" => format!("read_parquet({})", quote(path)),
                "xlsx" | "xls" => {
                    // Excel: the first sheet as CSV (calamine), then read like any CSV
                    let (_, rows) = read_table(path, None)?;
                    let csv = tmp.join(format!("{table}.csv"));
                    let text: String = rows
                        .iter()
                        .map(|r| {
                            r.iter()
                                .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
                                .collect::<Vec<_>>()
                                .join(",")
                                + "\n"
                        })
                        .collect();
                    std::fs::write(&csv, text)?;
                    format!("read_csv_auto({}, header = true)", quote(&csv))
                }
                other => {
                    anyhow::bail!("{table}: .{other} files cannot be queried (csv, parquet, xlsx)")
                }
            };
            conn.execute_batch(&format!(
                "CREATE TABLE \"{table}\" AS SELECT * FROM {source}"
            ))
            .with_context(|| format!("load {}", path.display()))?;
        }
        conn.execute_batch("SET enable_external_access = false; SET lock_configuration = true;")?;
        let mut stmt = conn.prepare(sql)?;
        let mut rows_out: Vec<Vec<Value>> = Vec::new();
        {
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let n = row.as_ref().column_count();
                let mut r = Vec::with_capacity(n);
                for i in 0..n {
                    r.push(cell(row.get::<_, DValue>(i)?));
                }
                rows_out.push(r);
                if rows_out.len() >= 100_000 {
                    break;
                }
            }
        }
        let names: Vec<String> = stmt.column_names();
        let mut text = vec![format!("{} rows", rows_out.len()), names.join(" | ")];
        for r in rows_out.iter().take(50) {
            text.push(r.iter().map(show).collect::<Vec<_>>().join(" | "));
        }
        if rows_out.len() > 50 {
            text.push(format!("... {} more rows", rows_out.len() - 50));
        }
        let mut files_out = Vec::new();
        if let Some(o) = out {
            let mut all = vec![names.iter().map(|n| json!(n)).collect::<Vec<_>>()];
            all.extend(rows_out);
            write_workbook(
                o,
                &[SheetArgs {
                    name: "Result".into(),
                    rows: all,
                }],
            )?;
            text.push(format!(
                "wrote {}",
                o.file_name().and_then(|n| n.to_str()).unwrap_or("")
            ));
            files_out.push(o.to_path_buf());
        }
        let _ = std::fs::remove_dir_all(&tmp);
        Ok(ToolOutput {
            text: text.join("\n"),
            files: files_out,
        })
    }
}

#[cfg(not(feature = "duckdb"))]
mod engine {
    use std::path::{Path, PathBuf};

    use anyhow::{Result, bail};
    use edots_tools::ToolOutput;

    pub fn run(
        _w: &Path,
        _f: &[(String, PathBuf)],
        _sql: &str,
        _out: Option<&Path>,
    ) -> Result<ToolOutput> {
        bail!("this build of eDots has no DuckDB (feature duckdb of edots-analyst)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_the_guard() {
        assert_eq!(table_name("Orders Nov.xlsx"), "orders_nov");
        assert_eq!(table_name("2025-returns.csv"), "t_2025_returns");
        assert!(check_sql("select style, count(*) from orders group by 1;").is_ok());
        assert!(check_sql("with a as (select 1) select * from a").is_ok());
        assert!(check_sql("drop table x").is_err());
        assert!(check_sql("select 1; select 2").is_err());
        assert!(check_sql("select * from read_csv('/etc/passwd')").is_err());
        assert!(
            check_sql("select * from t where x in (select 1) and y = 'a'; attach 'x'").is_err()
        );
    }

    #[cfg(feature = "duckdb")]
    #[tokio::test]
    async fn queries_files_and_writes_the_result() {
        use std::path::Path;
        use std::sync::Arc;

        use edots_core::{EdotsConfig, MemStore};
        use edots_tools::{FakeOps, Registry};

        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(
            dir.path().join("orders.csv"),
            "style,qty\nA1,3\nB2,5\nA1,2\n",
        )
        .expect("csv");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let cfg = Arc::new(EdotsConfig::load(&root).expect("cfg"));
        let mut profile = cfg.agent("analyst").cloned().expect("analyst");
        profile.tools.push("run_query".into());
        let ctx = ToolCtx {
            cfg,
            store: Arc::new(MemStore::new()),
            ops: Arc::new(FakeOps::default()),
            task_id: "t".into(),
            agent: "analyst".into(),
            profile: Some(profile),
            chat: "1".into(),
            workdir: dir.path().to_path_buf(),
        };
        let mut r = Registry::builtin();
        r.add(std::sync::Arc::new(RunQuery));
        let out = r
            .call(
                &ctx,
                "run_query",
                r#"{"files":["orders.csv"],"sql":"select style, sum(qty) as qty from orders group by 1 order by 1","out":"r.xlsx"}"#,
            )
            .await;
        assert!(
            out.text.starts_with("2 rows\nstyle | qty\nA1 | 5\nB2 | 5"),
            "{}",
            out.text
        );
        assert_eq!(out.files.len(), 1);
    }
}
