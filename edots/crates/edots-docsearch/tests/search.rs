#![cfg(feature = "tantivy")]

use std::path::PathBuf;

use edots_docsearch::{DocsIndex, DocsSearchError, DocsSearchInput};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn ask(index: &DocsIndex, query: &str, source: Option<&str>) -> edots_docsearch::DocsSearchOutput {
    index
        .search(&DocsSearchInput {
            query: query.into(),
            limit: Some(3),
            source: source.map(Into::into),
        })
        .expect("search")
}

#[test]
fn finds_an_api_path_as_one_word() {
    let index = DocsIndex::build_in_ram(&[fixtures()]).expect("ok");
    let out = ask(&index, "/v2/orders/search", None);
    let top = &out.hits[0];
    assert_eq!(top.source, "myntra-partner");
    assert_eq!(
        top.heading,
        "Myntra partner portal (made-up test page) > Orders"
    );
    assert_eq!(top.path, "myntra-partner.md");
    assert!(
        top.snippet.contains("**"),
        "snippet marks matches: {}",
        top.snippet
    );
}

#[test]
fn finds_a_field_name_and_a_spec_path() {
    let index = DocsIndex::build_in_ram(&[fixtures()]).expect("ok");
    assert_eq!(
        ask(&index, "settlement_value", None).hits[0].heading,
        "seller.flipkart.com (made-up test page) > Payments"
    );
    let spf = ask(&index, "SPF claim", None);
    assert_eq!(spf.hits[0].source, "ajio-openapi");
    assert_eq!(spf.hits[0].heading, "paths > /rtv/claims");
}

#[test]
fn source_filter_keeps_one_portal() {
    let index = DocsIndex::build_in_ram(&[fixtures()]).expect("ok");
    let out = ask(&index, "sku", Some("flipkart"));
    assert!(!out.hits.is_empty());
    assert!(out.hits.iter().all(|h| h.source == "seller.flipkart.com"));
    assert!(out.sections_indexed >= 8);
}

#[test]
fn nothing_found_is_an_empty_list_and_an_empty_query_an_error() {
    let index = DocsIndex::build_in_ram(&[fixtures()]).expect("ok");
    assert!(ask(&index, "zzqqxx", None).hits.is_empty());
    let err = index
        .search(&DocsSearchInput {
            query: " ::: ".into(),
            limit: None,
            source: None,
        })
        .expect_err("err");
    assert!(matches!(err, DocsSearchError::EmptyQuery));
}

#[test]
fn an_index_kept_on_disk_opens_again() {
    let dir = tempfile::tempdir().expect("ok");
    let path = dir.path().join("idx");
    let built = DocsIndex::build_in_dir(&path, &[fixtures()]).expect("ok");
    let n = built.len();
    drop(built);
    let opened = DocsIndex::open(&path).expect("ok");
    assert_eq!(opened.len(), n);
    assert_eq!(
        ask(&opened, "neft_id", None).hits[0].source,
        "seller.flipkart.com"
    );
}

#[test]
fn input_schema_comes_from_the_type() {
    let schema = serde_json::to_value(schemars::schema_for!(DocsSearchInput)).expect("ok");
    assert_eq!(schema["required"], serde_json::json!(["query"]));
    let unknown =
        serde_json::from_value::<DocsSearchInput>(serde_json::json!({"query": "x", "extra": 1}));
    assert!(unknown.is_err(), "unknown fields are refused");
}

#[test]
fn indexes_the_repo_knowledge_pages() {
    // docs/knowledge/ of this repo, when the tests run from a checkout
    let knowledge = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../docs/knowledge");
    if !knowledge.exists() {
        return;
    }
    let index = DocsIndex::build_in_ram(&[knowledge]).expect("ok");
    assert!(index.len() > 20);
    assert!(!ask(&index, "orders", None).hits.is_empty());
}

mod tool {
    use std::path::Path;
    use std::sync::Arc;

    use edots_core::{EdotsConfig, MemStore};
    use edots_docsearch::DocsSearch;
    use edots_tools::{FakeOps, Tool, ToolCtx};

    fn ctx(dir: &Path) -> ToolCtx {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        ToolCtx {
            cfg: Arc::new(EdotsConfig::load(&root).expect("agent.toml")),
            store: Arc::new(MemStore::new()),
            ops: Arc::new(FakeOps::default()),
            task_id: "t1".into(),
            agent: "coordinator".into(),
            profile: None,
            chat: "42".into(),
            workdir: dir.to_path_buf(),
        }
    }

    #[tokio::test]
    async fn the_tool_answers_with_source_heading_and_snippet() {
        let dir = tempfile::tempdir().expect("dir");
        let tool = DocsSearch::with_roots(vec![super::fixtures()]);
        assert_eq!(tool.name(), "docs_search");
        assert_eq!(tool.parameters()["type"], "object");
        let out = tool
            .call(&ctx(dir.path()), serde_json::json!({"query": "neft_id"}))
            .await
            .expect("call");
        assert!(
            out.text.starts_with("[seller.flipkart.com > "),
            "{}",
            out.text
        );
        let none = tool
            .call(&ctx(dir.path()), serde_json::json!({"query": "zzqqxx"}))
            .await
            .expect("call");
        assert!(none.text.starts_with("nothing found"));
        assert!(
            tool.call(&ctx(dir.path()), serde_json::json!({"q": "x"}))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_tool_reads_the_repo_docs_by_default() {
        let dir = tempfile::tempdir().expect("dir");
        let out = DocsSearch::new()
            .call(
                &ctx(dir.path()),
                serde_json::json!({"query": "myntra orders", "limit": 2}),
            )
            .await
            .expect("call");
        assert!(!out.text.starts_with("nothing found"), "{}", out.text);
    }
}
