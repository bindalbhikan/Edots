//! `docs_search` as an `edots_tools::Tool`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use async_trait::async_trait;
use edots_tools::{Tool, ToolCtx, ToolOutput, args, schema};
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::{DESCRIPTION, DocsIndex, DocsSearchInput, DocsSearchOutput, NAME};

/// Folders searched besides agent.toml [knowledge] paths, relative to the repo root.
pub const EXTRA_PATHS: &[&str] = &["docs/bots", "docs/PORTALS.md"];

/// The tool. The index is built once per process, on the first call, from agent.toml [knowledge] paths plus
/// [`EXTRA_PATHS`] (a missing path is skipped), in memory: the docs are small and change with the repo.
#[derive(Default)]
pub struct DocsSearch {
    index: OnceCell<Arc<DocsIndex>>,
    /// Roots to index instead of the config's (tests, the API registry).
    roots: Option<Vec<PathBuf>>,
}

impl DocsSearch {
    pub fn new() -> Self {
        Self::default()
    }

    /// A tool over these files and folders only.
    pub fn with_roots(roots: Vec<PathBuf>) -> Self {
        Self {
            index: OnceCell::new(),
            roots: Some(roots),
        }
    }

    async fn index(&self, ctx: &ToolCtx) -> Result<Arc<DocsIndex>> {
        let roots = match &self.roots {
            Some(r) => r.clone(),
            None => {
                let root = &ctx.cfg.root;
                ctx.cfg
                    .knowledge_paths
                    .iter()
                    .map(String::as_str)
                    .chain(EXTRA_PATHS.iter().copied())
                    .map(|p| root.join(p))
                    .collect()
            }
        };
        let index = self
            .index
            .get_or_try_init(|| async move {
                let roots: Vec<PathBuf> = roots.into_iter().filter(|p| p.exists()).collect();
                tokio::task::spawn_blocking(move || DocsIndex::build_in_ram(&roots).map(Arc::new))
                    .await
                    .context("docs index build stopped")?
                    .context("building the docs index")
            })
            .await?;
        Ok(index.clone())
    }
}

#[async_trait]
impl Tool for DocsSearch {
    fn name(&self) -> &'static str {
        NAME
    }
    fn description(&self) -> &'static str {
        DESCRIPTION
    }
    fn parameters(&self) -> Value {
        schema::<DocsSearchInput>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let input: DocsSearchInput = args(v)?;
        let index = self.index(ctx).await?;
        let out =
            tokio::task::spawn_blocking(move || index.search(&input).map(|o| (o, input.query)))
                .await
                .context("docs search stopped")??;
        Ok(ToolOutput::text(render(&out.0, &out.1)))
    }
}

/// The text the model reads: one block per hit, best first.
pub fn render(out: &DocsSearchOutput, query: &str) -> String {
    if out.hits.is_empty() {
        return format!(
            "nothing found for {query:?} in {} doc sections",
            out.sections_indexed
        );
    }
    out.hits
        .iter()
        .map(|h| {
            let heading = if h.heading.is_empty() {
                String::new()
            } else {
                format!(" > {}", h.heading)
            };
            format!("[{}{}] ({})\n{}", h.source, heading, h.path, h.snippet)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}
