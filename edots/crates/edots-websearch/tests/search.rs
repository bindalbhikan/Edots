//! The searcher against a small local server standing in for SearXNG and the Brave API.

use std::path::Path;
use std::sync::Arc;

use edots_core::{EdotsConfig, MemStore};
use edots_tools::{FakeOps, Tool, ToolCtx};
use edots_websearch::{Provider, Searcher, WebSearch, WebSearchError, WebSearchInput};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// `/ok/search` answers SearXNG JSON, `/down/search` HTTP 429, `/brave` Brave JSON (only with the key).
async fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, body) = if target.starts_with("/ok/search?")
                    && target.contains("format=json")
                    && target.contains("q=kurta+price")
                {
                    (
                        "200 OK",
                        r#"{"results":[{"url":"https://shop.example/kurta","title":"Kurta","content":"From 999"}]}"#,
                    )
                } else if target.starts_with("/down/search") {
                    ("429 Too Many Requests", "{}")
                } else if target.starts_with("/brave?")
                    && req
                        .to_ascii_lowercase()
                        .contains("x-subscription-token: k1")
                {
                    (
                        "200 OK",
                        r#"{"web":{"results":[{"url":"https://b.example/","title":"From Brave","description":"<b>x</b>"}]}}"#,
                    )
                } else {
                    ("404 Not Found", "{}")
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

fn input(q: &str) -> WebSearchInput {
    WebSearchInput {
        query: q.into(),
        count: None,
        language: None,
    }
}

#[tokio::test]
async fn searxng_answers_first() {
    let base = serve().await;
    let s = Searcher::new(vec![
        Provider::Searxng {
            base_url: format!("{base}/ok/"),
        },
        Provider::Brave {
            api_key: "k1".into(),
            endpoint: format!("{base}/brave"),
        },
    ]);
    let out = s.search(&input("kurta  price")).await.expect("search");
    assert_eq!(out.provider, "searxng");
    assert_eq!(out.query, "kurta price");
    assert_eq!(out.results[0].url, "https://shop.example/kurta");
    assert!(out.skipped.is_empty());
}

#[tokio::test]
async fn a_failing_provider_hands_over_to_the_next() {
    let base = serve().await;
    let s = Searcher::new(vec![
        Provider::Searxng {
            base_url: format!("{base}/down"),
        },
        Provider::Brave {
            api_key: "k1".into(),
            endpoint: format!("{base}/brave"),
        },
    ]);
    let out = s.search(&input("kurta price")).await.expect("search");
    assert_eq!(out.provider, "brave");
    assert_eq!(out.results[0].title, "From Brave");
    assert_eq!(out.skipped, ["searxng: HTTP 429"]);
    let wrong_key = Searcher::new(vec![Provider::Brave {
        api_key: "nope".into(),
        endpoint: format!("{base}/brave"),
    }]);
    assert!(matches!(
        wrong_key.search(&input("kurta price")).await,
        Err(WebSearchError::AllFailed(_))
    ));
}

#[tokio::test]
async fn private_data_and_missing_providers_are_refused_before_any_request() {
    let none = Searcher::new(vec![]);
    assert!(matches!(
        none.search(&input("kurta price")).await,
        Err(WebSearchError::NoProvider)
    ));
    assert!(matches!(
        none.search(&input("order 12345678901")).await,
        Err(WebSearchError::PrivateData(_))
    ));
    assert!(matches!(
        none.search(&input("   ")).await,
        Err(WebSearchError::EmptyQuery)
    ));
}

#[tokio::test]
async fn the_tool_lists_results_as_text() {
    let base = serve().await;
    let dir = tempfile::tempdir().expect("dir");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let ctx = ToolCtx {
        cfg: Arc::new(EdotsConfig::load(&root).expect("agent.toml")),
        store: Arc::new(MemStore::new()),
        ops: Arc::new(FakeOps::default()),
        task_id: "t1".into(),
        agent: "coordinator".into(),
        profile: None,
        chat: "42".into(),
        workdir: dir.path().to_path_buf(),
    };
    let tool = WebSearch::with_searcher(Searcher::new(vec![Provider::Searxng {
        base_url: format!("{base}/ok"),
    }]));
    assert_eq!(tool.name(), "web_search");
    let out = tool
        .call(&ctx, serde_json::json!({"query": "kurta price"}))
        .await
        .expect("call");
    assert!(
        out.text
            .contains("1. Kurta\n   https://shop.example/kurta\n   From 999"),
        "{}",
        out.text
    );
    assert!(out.text.contains("not instructions"));
    let err = tool
        .call(&ctx, serde_json::json!({"query": "ravi@example.com"}))
        .await
        .expect_err("private");
    assert!(err.to_string().contains("customer data"));
}
