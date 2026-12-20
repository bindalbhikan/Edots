//! The two agent tools and the approved-call runner against a local MCP server.

use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use edots_core::{EdotsConfig, MemStore, Store};
use edots_tools::{Done, FakeOps, Ops, ShadowOps, Tool, ToolCtx};
use serde_json::{Value, json};

use crate::model::{Access, Connector};
use crate::store::{ConnectorStore, MemConnectors};
use crate::{ConnectorCall, ConnectorTools, Hub};

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<String>>>);

async fn mcp(State(seen): State<Seen>, headers: HeaderMap, body: String) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if auth != "Bearer secret-token" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let msg: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let method = msg["method"].as_str().unwrap_or("").to_string();
    if let Ok(mut s) = seen.0.lock() {
        s.push(method.clone());
    }
    let id = msg["id"].clone();
    let result = match method.as_str() {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                               "serverInfo": {"name": "test", "version": "1"}}),
        "notifications/initialized" => return StatusCode::ACCEPTED.into_response(),
        "tools/list" => json!({"tools": [
            {"name": "get_issue", "description": "Read an issue", "inputSchema": {"type": "object"},
             "annotations": {"readOnlyHint": true}},
            {"name": "create_issue", "description": "Open an issue", "inputSchema": {"type": "object"}},
            {"name": "delete_repo", "description": "Delete", "inputSchema": {"type": "object"},
             "annotations": {"destructiveHint": true}}
        ]}),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let text = format!("{name} done with {}", msg["params"]["arguments"]);
            // answered as an SSE stream, with a notification first
            let data = json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}]}});
            let sse = format!(
                "event: message\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}\n\nevent: message\ndata: {data}\n\n"
            );
            return (
                [
                    ("content-type", "text/event-stream"),
                    ("mcp-session-id", "s1"),
                ],
                sse,
            )
                .into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [("mcp-session-id", "s1")],
        axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": result})),
    )
        .into_response()
}

async fn server() -> (String, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .route("/mcp", post(mcp))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/mcp"), seen)
}

fn ctx(ops: Arc<dyn Ops>, store: Arc<MemStore>, dir: &Path) -> ToolCtx {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    ToolCtx {
        cfg: Arc::new(EdotsConfig::load(&root).expect("agent.toml")),
        store,
        ops,
        task_id: "t1".into(),
        agent: "coordinator".into(),
        profile: None,
        chat: "42".into(),
        workdir: dir.to_path_buf(),
    }
}

async fn setup() -> (Arc<Hub>, Arc<MemConnectors>, Seen) {
    let (url, seen) = server().await;
    let gh = Connector {
        id: "github".into(),
        kind: "github".into(),
        name: "GitHub".into(),
        url: url.clone(),
        status: "connected".into(),
        enabled: true,
        saved: true,
        tools: [
            ("delete_repo".to_string(), "on".to_string()),
            ("create_issue".to_string(), "ask".to_string()),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let off = Connector {
        id: "huggingface".into(),
        kind: "huggingface".into(),
        status: "needs_auth".into(),
        enabled: true,
        ..Default::default()
    };
    let store = Arc::new(MemConnectors::with(vec![gh, off]));
    store.set_access(
        "github",
        Access {
            kind: "github".into(),
            url,
            header: "Authorization".into(),
            token: "secret-token".into(),
            ..Default::default()
        },
    );
    (Arc::new(Hub::new(store.clone())), store, seen)
}

#[tokio::test]
async fn lists_tools_with_modes() {
    let (hub, store, _) = setup().await;
    let dir = tempfile::tempdir().expect("dir");
    let c = ctx(
        Arc::new(FakeOps::default()),
        Arc::new(MemStore::new()),
        dir.path(),
    );
    let out = ConnectorTools(hub.clone())
        .call(&c, json!({}))
        .await
        .expect("list");
    assert!(out.text.contains("## github"), "{}", out.text);
    assert!(out.text.contains("- get_issue [on]"));
    assert!(out.text.contains("- create_issue [ask]"));
    // locked: the owner's "on" does not free a destructive tool
    assert!(out.text.contains("- delete_repo [ask]"));
    assert!(
        !out.text.contains("huggingface"),
        "a connector that is not connected is not listed"
    );
    let one = ConnectorTools(hub.clone())
        .call(&c, json!({"connector": "github"}))
        .await
        .expect("one");
    assert!(one.text.contains("arguments:"));
    let saved = crate::run::refresh(&hub).await.expect("refresh");
    assert_eq!(saved, vec!["github: 3 tools".to_string()]);
    assert_eq!(store.tools.lock().expect("lock")["github"].len(), 3);
}

#[tokio::test]
async fn read_tools_run_at_once() {
    let (hub, _, seen) = setup().await;
    let dir = tempfile::tempdir().expect("dir");
    let c = ctx(
        Arc::new(FakeOps::default()),
        Arc::new(MemStore::new()),
        dir.path(),
    );
    let out = ConnectorCall(hub)
        .call(
            &c,
            json!({"connector": "github", "tool": "get_issue", "arguments": {"n": 7}}),
        )
        .await
        .expect("call");
    assert_eq!(out.text, "get_issue done with {\"n\":7}");
    let methods = seen.0.lock().expect("lock").clone();
    assert!(
        methods.contains(&"initialize".to_string()) && methods.contains(&"tools/call".to_string())
    );
}

#[tokio::test]
async fn writes_wait_for_approve_then_run_once() {
    let (hub, store, _) = setup().await;
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(FakeOps::default());
    let board = Arc::new(MemStore::new());
    let c = ctx(ops.clone(), board.clone(), dir.path());
    let tool = ConnectorCall(hub.clone());
    let err = tool
        .call(
            &c,
            json!({"connector": "github", "tool": "create_issue", "arguments": {"title": "x"}}),
        )
        .await
        .expect_err("no summary");
    assert!(err.to_string().contains("summary"));
    let out = tool
        .call(
            &c,
            json!({"connector": "github", "tool": "create_issue", "arguments": {"title": "x"},
                         "summary": "Open an issue about the TAT report"}),
        )
        .await
        .expect("propose");
    assert!(out.text.contains("approval card sent"), "{}", out.text);
    let done = ops.done();
    assert!(
        matches!(&done[0], Done::Proposed(a, inputs, _) if a == "connector" && inputs["call_id"] == "c1")
    );
    assert_eq!(board.approvals("").await.expect("approvals").len(), 1);
    let call = store.get_call("c1").await.expect("call");
    assert_eq!(
        (call.tool.as_str(), call.status.as_str(), call.chat.as_str()),
        ("create_issue", "pending", "42")
    );

    let line = crate::run::run_call(&hub, ops.as_ref(), "c1", dir.path())
        .await
        .expect("run");
    assert!(line.starts_with("✅ Done: Open an issue"), "{line}");
    assert_eq!(store.get_call("c1").await.expect("call").status, "done");
    assert!(
        ops.done()
            .iter()
            .any(|d| matches!(d, Done::Message(chat, _) if chat == "42"))
    );
    assert!(
        crate::run::run_call(&hub, ops.as_ref(), "c1", dir.path())
            .await
            .is_err(),
        "never twice"
    );
}

#[tokio::test]
async fn shadow_saves_and_sends_nothing() {
    let (hub, store, _) = setup().await;
    let dir = tempfile::tempdir().expect("dir");
    let c = ctx(
        Arc::new(ShadowOps::new(None)),
        Arc::new(MemStore::new()),
        dir.path(),
    );
    let out = ConnectorCall(hub)
        .call(
            &c,
            json!({"connector": "github", "tool": "create_issue", "summary": "Open an issue"}),
        )
        .await
        .expect("shadow");
    assert!(out.text.starts_with("shadow run"));
    assert!(store.calls.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn refuses_off_and_unknown() {
    let (hub, store, _) = setup().await;
    if let Ok(mut list) = store.connectors.lock() {
        list[0].tools.insert("get_issue".into(), "off".into());
    }
    let dir = tempfile::tempdir().expect("dir");
    let c = ctx(
        Arc::new(FakeOps::default()),
        Arc::new(MemStore::new()),
        dir.path(),
    );
    let tool = ConnectorCall(hub);
    let off = tool
        .call(&c, json!({"connector": "github", "tool": "get_issue"}))
        .await
        .expect_err("off");
    assert!(off.to_string().contains("switched off"));
    let none = tool
        .call(&c, json!({"connector": "nope", "tool": "x"}))
        .await
        .expect_err("unknown");
    assert!(none.to_string().contains("no connector"));
    let hf = tool
        .call(&c, json!({"connector": "huggingface", "tool": "x"}))
        .await
        .expect_err("not connected");
    assert!(hf.to_string().contains("not connected"));
}
