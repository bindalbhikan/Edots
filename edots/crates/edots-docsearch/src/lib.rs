//! `docs_search`: keyword search over the portal API docs and knowledge files (`docs/knowledge/`, API registry
//! pages, official specs) with tantivy, built into the program: no model, no server.
//!
//! Files are split into sections (one per Markdown heading, one per top-level key of a JSON / YAML spec), so a hit
//! points at the part of a page that answers, not the whole page. Two fields are searched: the words of a section
//! (`body`, split on anything that is not a letter or digit) and its identifiers (`ident`, kept whole: `order_id`,
//! `/v2/orders/search`, `seller.flipkart.com`), because API names and fields are exact words.
//!
//! The engine and the `docs_search` tool (`DocsSearch`, an `edots_tools::Tool`) are behind the `tantivy` feature;
//! without it the crate holds the types and the file splitting. Read only; never needs the owner's yes
//! (docs/edots/tools.md).

use std::fs;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[cfg(feature = "tantivy")]
mod index;
#[cfg(feature = "tantivy")]
mod tool;
#[cfg(feature = "tantivy")]
pub use index::DocsIndex;
#[cfg(feature = "tantivy")]
pub use tool::DocsSearch;

/// The tool's name in the registry and in model tool calls.
pub const NAME: &str = "docs_search";
/// What the model reads about the tool.
pub const DESCRIPTION: &str = "Search the portal API docs and knowledge files (Myntra, AJIO, Flipkart, OMSGuru and \
    others) by keywords. Returns the best matching sections with their file, heading and a short snippet. Use exact \
    API paths or field names when you know them (for example order_id or /v2/orders).";

pub const DEFAULT_LIMIT: usize = 5;
pub const MAX_LIMIT: usize = 20;
/// Files bigger than this are skipped (a spec this size is better split first).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Snippet length in characters.
pub const SNIPPET_CHARS: usize = 240;
const EXTENSIONS: &[&str] = &["md", "markdown", "txt", "json", "yaml", "yml"];

/// Input of `docs_search`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocsSearchInput {
    /// Keywords, API paths or field names to look for.
    pub query: String,
    /// How many sections to return (default 5, at most 20).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Only files whose source name contains this text, for example "myntra" or "seller.flipkart.com".
    #[serde(default)]
    pub source: Option<String>,
}

/// Output of `docs_search`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema, PartialEq)]
pub struct DocsSearchOutput {
    pub hits: Vec<DocsHit>,
    /// Sections in the index (all files).
    pub sections_indexed: u64,
}

/// One matching section.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema, PartialEq)]
pub struct DocsHit {
    /// Source name: the file name without its extension (for example "myntra-partner").
    pub source: String,
    /// File path relative to the root it was indexed from.
    pub path: String,
    /// Heading path of the section ("Orders > Search"), empty for text before the first heading.
    pub heading: String,
    /// The matching part of the section, plain text, with the matched words between ** and **.
    pub snippet: String,
    pub score: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum DocsSearchError {
    #[error("the query is empty")]
    EmptyQuery,
    #[error("reading {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[cfg(feature = "tantivy")]
    #[error("search index: {0}")]
    Index(#[from] tantivy::TantivyError),
    #[cfg(feature = "tantivy")]
    #[error("search index directory: {0}")]
    Directory(#[from] tantivy::directory::error::OpenDirectoryError),
}

/// One section of one file, before it is indexed.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub source: String,
    pub path: String,
    pub heading: String,
    pub body: String,
}

#[cfg(feature = "tantivy")]
pub(crate) fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every section of every supported file under `roots`, in a stable order.
pub fn collect_sections<P: AsRef<Path>>(roots: &[P]) -> Result<Vec<Section>, DocsSearchError> {
    let mut out = Vec::new();
    for root in roots {
        let root = root.as_ref();
        let meta = fs::metadata(root).map_err(|source| DocsSearchError::Io {
            path: root.to_path_buf(),
            source,
        })?;
        if meta.is_file() {
            let base = root.parent().unwrap_or(Path::new(""));
            add_file(base, root, &mut out)?;
            continue;
        }
        let mut files = Vec::new();
        walk(root, &mut files)?;
        files.sort();
        for file in files {
            add_file(root, &file, &mut out)?;
        }
    }
    Ok(out)
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), DocsSearchError> {
    let entries = fs::read_dir(dir).map_err(|source| DocsSearchError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| DocsSearchError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let kind = entry.file_type().map_err(|source| DocsSearchError::Io {
            path: path.clone(),
            source,
        })?;
        if kind.is_dir() {
            walk(&path, files)?;
        } else if kind.is_file() && has_supported_extension(&path) {
            files.push(path);
        }
    }
    Ok(())
}

fn has_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn add_file(base: &Path, file: &Path, out: &mut Vec<Section>) -> Result<(), DocsSearchError> {
    let meta = fs::metadata(file).map_err(|source| DocsSearchError::Io {
        path: file.to_path_buf(),
        source,
    })?;
    if meta.len() > MAX_FILE_BYTES {
        return Ok(());
    }
    let bytes = fs::read(file).map_err(|source| DocsSearchError::Io {
        path: file.to_path_buf(),
        source,
    })?;
    let text = String::from_utf8_lossy(&bytes);
    let rel = file
        .strip_prefix(base)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/");
    let source = source_name(file);
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let parts = match ext.as_str() {
        "md" | "markdown" => split_markdown(&text),
        "json" => split_json(&text),
        "yaml" | "yml" => split_yaml(&text),
        _ => vec![(String::new(), text.to_string())],
    };
    for (heading, body) in parts {
        if body.trim().is_empty() && heading.is_empty() {
            continue;
        }
        out.push(Section {
            source: source.clone(),
            path: rel.clone(),
            heading,
            body,
        });
    }
    Ok(())
}

/// The file name without its last extension: `seller.flipkart.com.md` gives `seller.flipkart.com`.
fn source_name(file: &Path) -> String {
    file.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// One part per heading (levels 1 to 6), with the heading path ("A > B > C"). Headings inside fenced code are not
/// headings.
pub fn split_markdown(text: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut heading = String::new();
    let mut body = String::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            body.push_str(line);
            body.push('\n');
            continue;
        }
        if !in_fence && let Some((level, title)) = markdown_heading(trimmed) {
            if !body.trim().is_empty() || !heading.is_empty() {
                parts.push((heading.clone(), std::mem::take(&mut body)));
            }
            body.clear();
            stack.retain(|(l, _)| *l < level);
            stack.push((level, title));
            heading = stack
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" > ");
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    if !body.trim().is_empty() || !heading.is_empty() {
        parts.push((heading, body));
    }
    parts
}

fn markdown_heading(line: &str) -> Option<(usize, String)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &line[level..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    Some((level, title.to_string()))
}

/// A JSON spec: one part per top-level key; for an OpenAPI spec, one part per path under `paths`.
pub fn split_json(text: &str) -> Vec<(String, String)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return vec![(String::new(), text.to_string())];
    };
    let Some(obj) = value.as_object() else {
        return vec![(String::new(), text.to_string())];
    };
    let mut parts = Vec::new();
    for (key, val) in obj {
        if key == "paths"
            && let Some(paths) = val.as_object()
        {
            for (path, op) in paths {
                parts.push((format!("paths > {path}"), format!("{path}\n{}", pretty(op))));
            }
            continue;
        }
        parts.push((key.clone(), pretty(val)));
    }
    parts
}

fn pretty(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// A YAML spec, without a YAML parser: one part per top-level key (a line with no indent ending in ':'), and one
/// part per path under `paths:` (two-space keys).
pub fn split_yaml(text: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut top = String::new();
    let mut heading = String::new();
    let mut body = String::new();
    let flush = |parts: &mut Vec<(String, String)>, heading: &str, body: &mut String| {
        if !body.trim().is_empty() {
            parts.push((heading.to_string(), std::mem::take(body)));
        }
        body.clear();
    };
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        let key = line
            .trim_end()
            .strip_suffix(':')
            .filter(|k| !k.trim().is_empty() && !k.trim_start().starts_with('#'));
        if indent == 0 && !line.starts_with('-') && line.contains(':') {
            flush(&mut parts, &heading, &mut body);
            top = line
                .split(':')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string();
            heading = top.clone();
        } else if indent == 2 && top == "paths" && key.is_some() {
            flush(&mut parts, &heading, &mut body);
            let path = key
                .unwrap_or_default()
                .trim()
                .trim_matches(['"', '\''])
                .to_string();
            heading = format!("paths > {path}");
        }
        body.push_str(line);
        body.push('\n');
    }
    flush(&mut parts, &heading, &mut body);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_sections_follow_heading_levels_and_skip_code_fences() {
        let md = "intro\n# Orders\ntext a\n## Search\n```\n# not a heading\n```\ntext b\n# Returns\ntext c\n";
        let parts = split_markdown(md);
        let headings: Vec<&str> = parts.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(headings, ["", "Orders", "Orders > Search", "Returns"]);
        assert!(parts[2].1.contains("# not a heading"));
    }

    #[test]
    fn hashtag_without_space_is_not_a_heading() {
        assert!(markdown_heading("#tag").is_none());
        assert_eq!(markdown_heading("### Fees ###"), Some((3, "Fees".into())));
    }

    #[test]
    fn openapi_json_splits_per_path() {
        let spec =
            r#"{"info":{"title":"x"},"paths":{"/v1/orders":{"get":{}},"/v1/returns":{"post":{}}}}"#;
        let headings: Vec<String> = split_json(spec).into_iter().map(|(h, _)| h).collect();
        assert_eq!(
            headings,
            ["info", "paths > /v1/orders", "paths > /v1/returns"]
        );
    }

    #[test]
    fn openapi_yaml_splits_per_path() {
        let spec = "openapi: 3.0.0\ninfo:\n  title: x\npaths:\n  /v1/orders:\n    get:\n      summary: list\n  '/v1/returns':\n    post: {}\n";
        let headings: Vec<String> = split_yaml(spec).into_iter().map(|(h, _)| h).collect();
        assert_eq!(
            headings,
            [
                "openapi",
                "info",
                "paths",
                "paths > /v1/orders",
                "paths > /v1/returns"
            ]
        );
    }
}
