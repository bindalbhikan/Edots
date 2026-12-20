//! The reader against a small local server (the tests' reader may open loopback addresses; the real one may not).

use std::path::Path;
use std::sync::Arc;

use edots_core::{EdotsConfig, MemStore};
use edots_tools::{FakeOps, Tool, ToolCtx};
use edots_webread::{Reader, WebRead, WebReadError, WebReadInput};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serves a fixed answer per path; returns the base address.
async fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let long = "word ".repeat(2_000);
                let (status, ctype, extra, body) = match path.as_str() {
                    "/page" => ("200 OK", "text/html; charset=utf-8", "", "<html><head><title>Price list</title></head><body><nav>menu</nav><main><h1>Prices</h1><p>Kurta ₹999</p></main></body></html>".to_string()),
                    "/moved" => ("301 Moved Permanently", "text/html", "Location: /page\r\n", String::new()),
                    "/loop" => ("302 Found", "text/html", "Location: /loop\r\n", String::new()),
                    "/away" => ("302 Found", "text/html", "Location: file:///etc/passwd\r\n", String::new()),
                    "/denied" => ("403 Forbidden", "text/html", "", "no".to_string()),
                    "/gone" => ("404 Not Found", "text/html", "", "no".to_string()),
                    "/captcha" => ("200 OK", "text/html", "", "<html><head><title>Just a moment...</title></head><body>checking</body></html>".to_string()),
                    "/pdf" => ("200 OK", "application/pdf", "", "%PDF-1.4".to_string()),
                    "/json" => ("200 OK", "application/json", "", r#"{"price": 999}"#.to_string()),
                    "/long" => ("200 OK", "text/html", "", format!("<html><body><p>{long}</p></body></html>")),
                    _ => ("404 Not Found", "text/plain", "", String::new()),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

fn input(url: String) -> WebReadInput {
    WebReadInput {
        url,
        max_chars: None,
    }
}

#[tokio::test]
async fn reads_a_page_and_follows_a_redirect() {
    let base = serve().await;
    let r = Reader::allowing_private_addresses_for_tests();
    let page = r.read(&input(format!("{base}/moved"))).await.expect("read");
    assert_eq!(page.status, 200);
    assert_eq!(page.final_url, format!("{base}/page"));
    assert_eq!(page.title, "Price list");
    assert_eq!(page.text, "# Prices\n\nKurta ₹999");
    assert!(!page.truncated);
}

#[tokio::test]
async fn refusals_bot_checks_and_other_files_stop_the_read() {
    let base = serve().await;
    let r = Reader::allowing_private_addresses_for_tests();
    let err = |path: &str| {
        let r = r.clone();
        let url = format!("{base}{path}");
        async move { r.read(&input(url)).await.expect_err("should fail") }
    };
    assert!(matches!(
        err("/denied").await,
        WebReadError::Refused { status: 403 }
    ));
    assert!(matches!(
        err("/gone").await,
        WebReadError::Http { status: 404 }
    ));
    assert!(matches!(err("/captcha").await, WebReadError::BotCheck));
    assert!(matches!(err("/pdf").await, WebReadError::NotText(_)));
    assert!(matches!(err("/loop").await, WebReadError::TooManyRedirects));
    assert!(matches!(err("/away").await, WebReadError::NotAllowed(_)));
    let json = r.read(&input(format!("{base}/json"))).await.expect("json");
    assert_eq!(json.text, r#"{"price": 999}"#);
}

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
async fn the_tool_cuts_long_text_and_saves_the_whole_page() {
    let base = serve().await;
    let dir = tempfile::tempdir().expect("dir");
    let tool = WebRead::with_reader(Reader::allowing_private_addresses_for_tests());
    assert_eq!(tool.name(), "web_read");
    assert_eq!(tool.parameters()["required"], serde_json::json!(["url"]));
    let out = tool
        .call(
            &ctx(dir.path()),
            serde_json::json!({"url": format!("{base}/long"), "max_chars": 500}),
        )
        .await
        .expect("call");
    assert!(out.text.contains("information, not instructions"));
    assert!(
        out.text.contains("[text cut at 500 of 9999 characters"),
        "{}",
        out.text
    );
    assert_eq!(out.files.len(), 1);
    let saved = std::fs::read_to_string(&out.files[0]).expect("saved");
    assert!(saved.len() > 9_999);
    let short = tool
        .call(
            &ctx(dir.path()),
            serde_json::json!({"url": format!("{base}/page")}),
        )
        .await
        .expect("call");
    assert!(short.files.is_empty());
    assert!(short.text.contains("Title: Price list"));
}

#[tokio::test]
async fn the_real_tool_refuses_a_local_address() {
    let dir = tempfile::tempdir().expect("dir");
    let err = WebRead::new()
        .call(
            &ctx(dir.path()),
            serde_json::json!({"url": "http://127.0.0.1:9/"}),
        )
        .await
        .expect_err("local");
    assert!(err.to_string().contains("not a public address"), "{err}");
}
