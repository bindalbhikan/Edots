//! The tantivy index behind `docs_search`.

use std::fs;
use std::path::Path;

use tantivy::collector::TopDocs;
use tantivy::query::QueryParser;
use tantivy::schema::{
    Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions, Value,
};
use tantivy::snippet::SnippetGenerator;
use tantivy::tokenizer::{LowerCaser, RegexTokenizer, RemoveLongFilter, TextAnalyzer};
use tantivy::{Index, IndexReader, TantivyDocument, doc};

use crate::{
    DEFAULT_LIMIT, DocsHit, DocsSearchError, DocsSearchInput, DocsSearchOutput, MAX_LIMIT,
    SNIPPET_CHARS, Section, collapse_ws, collect_sections,
};

#[derive(Clone, Copy)]
struct Fields {
    source: Field,
    path: Field,
    heading: Field,
    body: Field,
    ident: Field,
}

const IDENT_TOKENIZER: &str = "edots_ident";

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let words = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer("default")
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
        .set_stored();
    let idents = TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer(IDENT_TOKENIZER)
            .set_index_option(IndexRecordOption::WithFreqs),
    );
    let fields = Fields {
        source: b.add_text_field("source", STRING | STORED),
        path: b.add_text_field("path", STRING | STORED),
        heading: b.add_text_field("heading", words.clone()),
        body: b.add_text_field("body", words),
        ident: b.add_text_field("ident", idents),
    };
    (b.build(), fields)
}

fn register_tokenizers(index: &Index) {
    // Identifiers kept whole: letters, digits and _ . / - : (API paths, field names, hosts)
    let ident = TextAnalyzer::builder(
        RegexTokenizer::new(r"[A-Za-z0-9_][A-Za-z0-9_./:\-]*[A-Za-z0-9_]|[A-Za-z0-9_]")
            .expect("valid regex"),
    )
    .filter(RemoveLongFilter::limit(120))
    .filter(LowerCaser)
    .build();
    index.tokenizers().register(IDENT_TOKENIZER, ident);
}

/// The docs index: built from files once, then searched many times.
pub struct DocsIndex {
    index: Index,
    reader: IndexReader,
    fields: Fields,
}

impl DocsIndex {
    /// Index every supported file under `roots` (folders are walked, files taken as they are), in memory.
    pub fn build_in_ram<P: AsRef<Path>>(roots: &[P]) -> Result<Self, DocsSearchError> {
        let sections = collect_sections(roots)?;
        Self::from_sections(Index::create_in_ram(schema().0), &sections)
    }

    /// As [`DocsIndex::build_in_ram`], but kept in `dir` (emptied first) so a later run can [`DocsIndex::open`] it.
    pub fn build_in_dir<P: AsRef<Path>>(dir: &Path, roots: &[P]) -> Result<Self, DocsSearchError> {
        let sections = collect_sections(roots)?;
        if dir.exists() {
            fs::remove_dir_all(dir).map_err(|source| DocsSearchError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        fs::create_dir_all(dir).map_err(|source| DocsSearchError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let index = Index::create_in_dir(dir, schema().0)?;
        Self::from_sections(index, &sections)
    }

    /// Open an index kept by [`DocsIndex::build_in_dir`].
    pub fn open(dir: &Path) -> Result<Self, DocsSearchError> {
        let index = Index::open_in_dir(dir)?;
        register_tokenizers(&index);
        let fields = schema().1;
        let reader = index.reader()?;
        Ok(Self {
            index,
            reader,
            fields,
        })
    }

    /// Index sections made elsewhere (tests, the API registry), in memory.
    pub fn from_sections_in_ram(sections: &[Section]) -> Result<Self, DocsSearchError> {
        Self::from_sections(Index::create_in_ram(schema().0), sections)
    }

    fn from_sections(index: Index, sections: &[Section]) -> Result<Self, DocsSearchError> {
        register_tokenizers(&index);
        let fields = schema().1;
        let mut writer = index.writer::<TantivyDocument>(30_000_000)?;
        for s in sections {
            writer.add_document(doc!(
                fields.source => s.source.as_str(),
                fields.path => s.path.as_str(),
                fields.heading => s.heading.as_str(),
                fields.body => s.body.as_str(),
                fields.ident => format!("{} {} {}", s.heading, s.body, s.source),
            ))?;
        }
        writer.commit()?;
        let reader = index.reader()?;
        reader.reload()?;
        Ok(Self {
            index,
            reader,
            fields,
        })
    }

    /// Sections in the index.
    pub fn len(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The tool call.
    pub fn search(&self, input: &DocsSearchInput) -> Result<DocsSearchOutput, DocsSearchError> {
        let query_text = clean_query(&input.query);
        if query_text.is_empty() {
            return Err(DocsSearchError::EmptyQuery);
        }
        let limit = input.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let source_filter = input
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let searcher = self.reader.searcher();
        let f = self.fields;
        let mut parser = QueryParser::for_index(&self.index, vec![f.heading, f.body, f.ident]);
        parser.set_field_boost(f.heading, 2.0);
        parser.set_field_boost(f.ident, 1.5);
        // Any word may match (OR); sections with more of them score higher.
        let (query, _errors) = parser.parse_query_lenient(&query_text);
        // Fetch more than asked when filtering by source, then cut.
        let fetch = if source_filter.is_some() {
            limit * 10
        } else {
            limit
        };
        let top = searcher.search(&query, &TopDocs::with_limit(fetch).order_by_score())?;
        let mut snippets = SnippetGenerator::create(&searcher, &*query, f.body)?;
        snippets.set_max_num_chars(SNIPPET_CHARS);
        let mut hits = Vec::with_capacity(limit);
        for (score, addr) in top {
            let doc: TantivyDocument = searcher.doc(addr)?;
            let text = |field: Field| {
                doc.get_first(field)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string()
            };
            let source = text(f.source);
            if let Some(want) = &source_filter
                && !source.to_lowercase().contains(want.as_str())
            {
                continue;
            }
            let snippet = snippets.snippet_from_doc(&doc);
            let mut snippet_text = mark_snippet(snippet.fragment(), snippet.highlighted());
            if snippet_text.trim().is_empty() {
                snippet_text = text(f.body).chars().take(SNIPPET_CHARS).collect();
            }
            hits.push(DocsHit {
                source,
                path: text(f.path),
                heading: text(f.heading),
                snippet: collapse_ws(&snippet_text),
                score,
            });
            if hits.len() == limit {
                break;
            }
        }
        Ok(DocsSearchOutput {
            hits,
            sections_indexed: searcher.num_docs(),
        })
    }
}

/// Query syntax characters a model would not mean as syntax are made plain, so `/v2/orders:search` or `a+b`
/// search as words. Quotes are kept for phrases.
fn clean_query(q: &str) -> String {
    let cleaned: String = q
        .chars()
        .map(|c| match c {
            '+' | '-' | '^' | '`' | ':' | '{' | '}' | '[' | ']' | '(' | ')' | '~' | '!' | '\\'
            | '*' | '?' | '<' | '>' | '=' => ' ',
            c => c,
        })
        .collect();
    collapse_ws(&cleaned)
}

fn mark_snippet(fragment: &str, ranges: &[std::ops::Range<usize>]) -> String {
    let mut out = String::with_capacity(fragment.len() + ranges.len() * 4);
    let mut at = 0;
    for r in ranges {
        let (start, end) = (r.start, r.end);
        if start < at
            || end > fragment.len()
            || !fragment.is_char_boundary(start)
            || !fragment.is_char_boundary(end)
        {
            continue;
        }
        out.push_str(&fragment[at..start]);
        out.push_str("**");
        out.push_str(&fragment[start..end]);
        out.push_str("**");
        at = end;
    }
    out.push_str(&fragment[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_syntax_is_made_plain() {
        assert_eq!(
            clean_query("  /v2/orders:search +status "),
            "/v2/orders search status"
        );
    }

    #[test]
    fn snippet_marks_matches() {
        let r = std::slice::from_ref(&(4..9));
        assert_eq!(mark_snippet("the order id", r), "the **order** id");
    }
}
