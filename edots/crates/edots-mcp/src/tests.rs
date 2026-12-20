use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use edots_core::{EdotsConfig, MemStore};
use edots_router::{Keys, Router as ModelRouter, Scripted};
use edots_tools::{Done, FakeOps, Registry};
use tower::ServiceExt;

use super::*;

fn engine(ops: Arc<FakeOps>, store: Arc<MemStore>) -> Arc<Engine> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let cfg = Arc::new(EdotsConfig::load(&root).expect("cfg"));
    Arc::new(Engine {
        router: Arc::new(ModelRouter::new(
            cfg.clone(),
            store.clone(),
            Arc::new(Scripted::default()),
            Keys::default(),
        )),
        cfg,
        store,
        tools: Arc::new(Registry::builtin()),
        ops,
        workroot: std::env::temp_dir().join("edots-mcp-test"),
    })
}

fn text_of(r: &CallToolResponse) -> String {
    format!("{r:?}")
}

#[tokio::test]
async fn scopes_decide_what_a_caller_may_do() {
    let ops = Arc::new(FakeOps::default());
    let mcp = EdotsMcp {
        engine: engine(ops.clone(), Arc::new(MemStore::new())),
        owner_chat: "42".into(),
    };
    let reader = Caller {
        client: "ravan".into(),
        scopes: vec!["read".into()],
    };
    let r = mcp
        .run(&reader, "run_report", json!({"action": "sale"}))
        .await;
    assert!(text_of(&r).contains("no run_auto scope"), "{}", text_of(&r));
    assert!(text_of(&mcp.run(&reader, "list_actions", json!({})).await).contains("sale [auto]"));

    let runner = Caller {
        client: "ravan".into(),
        scopes: vec!["run_auto".into(), "propose".into()],
    };
    let r = mcp
        .run(&runner, "run_report", json!({"action": "ajiospf"}))
        .await;
    assert!(
        text_of(&r).contains("not an auto action"),
        "{}",
        text_of(&r)
    );
    let r = mcp
        .run(
            &runner,
            "run_report",
            json!({"action": "sale", "inputs": {"today": "1"}}),
        )
        .await;
    assert!(text_of(&r).contains("started sale"), "{}", text_of(&r));
    let r = mcp
        .run(
            &runner,
            "propose_action",
            json!({"action": "ajiospf", "summary": "SPF claims"}),
        )
        .await;
    assert!(
        text_of(&r).contains("nothing runs until the owner taps Approve"),
        "{}",
        text_of(&r)
    );
    let done = ops.done();
    assert_eq!(done[0], Done::Run("sale".into(), json!({"today": "1"})));
    assert!(
        matches!(&done[1], Done::Proposed(a, _, s) if a == "ajiospf" && s.ends_with("(asked by ravan)"))
    );
}

#[tokio::test]
async fn the_endpoint_needs_a_known_token() {
    let store = Arc::new(MemStore::new());
    store.add_mcp_token("a-long-enough-token-for-mcp-tests", "ravan", &["read"]);
    let app = router(
        engine(Arc::new(FakeOps::default()), store),
        "42".into(),
        &[],
    );
    let res = app
        .clone()
        .oneshot(Request::post("/mcp").body(Body::empty()).expect("req"))
        .await
        .expect("res");
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", "Bearer an-unknown-token-of-enough-length")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
    let res = app
        .oneshot(
            Request::post("/mcp")
                .header("authorization", "Bearer a-long-enough-token-for-mcp-tests")
                .header("host", "localhost")
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .body(Body::from(init.to_string()))
                .expect("req"),
        )
        .await
        .expect("res");
    let status = res.status();
    let body = axum::body::to_bytes(res.into_body(), 100_000)
        .await
        .expect("body");
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
}
