//! `edots serve`: the core's own API (axum), for the app API to forward to once the core is hosted.
//! Every route but /health needs `Authorization: Bearer <EDOTS_API_TOKEN>`. `/mcp` is the eDots MCP server
//! (edots-mcp), with its own per-client tokens.

use std::sync::Arc;

use anyhow::{Result, bail};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use edots_agent::{Engine, Incoming};
use edots_core::Source;
use serde::Deserialize;
use serde_json::json;

#[derive(Clone)]
pub struct App {
    pub engine: Arc<Engine>,
    /// SHA-256 of the API token.
    pub token_hash: String,
}

fn authorised(app: &App, headers: &HeaderMap) -> bool {
    let Some(got) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    // compare hashes, so the comparison takes the same time whatever the token
    edots_core::sha256_hex(got) == app.token_hash
}

fn err(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({"error": why}))).into_response()
}

#[derive(Deserialize)]
struct AskBody {
    text: String,
    #[serde(default)]
    chat: String,
    #[serde(default)]
    task: Option<String>,
}

async fn ask(State(app): State<App>, headers: HeaderMap, Json(b): Json<AskBody>) -> Response {
    if !authorised(&app, &headers) {
        return err(StatusCode::FORBIDDEN, "forbidden");
    }
    if b.text.trim().is_empty() || b.text.len() > 4000 {
        return err(
            StatusCode::BAD_REQUEST,
            "write a message of 1 to 4,000 characters",
        );
    }
    let msg = Incoming {
        text: b.text,
        source: Source::App,
        chat: if b.chat.is_empty() {
            "app".into()
        } else {
            b.chat
        },
        task_id: b.task,
    };
    match app.engine.handle(msg).await {
        Ok(a) => {
            Json(json!({"task": a.task_id, "status": a.status, "text": a.text})).into_response()
        }
        Err(e) => err(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    status: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn tasks(State(app): State<App>, headers: HeaderMap, Query(q): Query<ListQuery>) -> Response {
    if !authorised(&app, &headers) {
        return err(StatusCode::FORBIDDEN, "forbidden");
    }
    match app
        .engine
        .store
        .tasks(&q.status, q.limit.unwrap_or(50).clamp(1, 200))
        .await
    {
        Ok(t) => Json(json!({"tasks": t})).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

async fn task(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !authorised(&app, &headers) {
        return err(StatusCode::FORBIDDEN, "forbidden");
    }
    match app.engine.store.task(&id).await {
        Ok(p) => Json(p).into_response(),
        Err(edots_core::StoreError::NotFound(_)) => err(StatusCode::NOT_FOUND, "no such task"),
        Err(e) => err(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

async fn agents(State(app): State<App>, headers: HeaderMap) -> Response {
    if !authorised(&app, &headers) {
        return err(StatusCode::FORBIDDEN, "forbidden");
    }
    Json(json!({"agents": app.engine.agents().await})).into_response()
}

async fn providers(State(app): State<App>, headers: HeaderMap) -> Response {
    if !authorised(&app, &headers) {
        return err(StatusCode::FORBIDDEN, "forbidden");
    }
    Json(json!({"providers": app.engine.router.status()})).into_response()
}

/// The routes, without the listener (tests call them directly).
pub fn routes(app: App) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/ask", post(ask))
        .route("/api/tasks", get(tasks))
        .route("/api/tasks/{id}", get(task))
        .route("/api/agents", get(agents))
        .route("/api/providers", get(providers))
        .with_state(app)
}

pub async fn run(engine: Arc<Engine>, port: u16) -> Result<()> {
    let token = std::env::var("EDOTS_API_TOKEN").unwrap_or_default();
    if token.len() < 24 {
        bail!("set EDOTS_API_TOKEN (at least 24 characters) before serving");
    }
    let app = App {
        engine,
        token_hash: edots_core::sha256_hex(&token),
    };
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("edots serving on port {port}");
    axum::serve(listener, routes(app)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use axum::body::Body;
    use axum::http::Request;
    use edots_core::{EdotsConfig, MemStore};
    use edots_router::{Keys, Router as ModelRouter, Scripted};
    use edots_tools::{Registry, ShadowOps};
    use tower::ServiceExt;

    use super::*;

    fn app() -> axum::Router {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let cfg = Arc::new(EdotsConfig::load(&root).expect("cfg"));
        let store = Arc::new(MemStore::new());
        let engine = Engine {
            router: Arc::new(ModelRouter::new(
                cfg.clone(),
                store.clone(),
                Arc::new(Scripted::default()),
                Keys::default(),
            )),
            cfg,
            store,
            tools: Arc::new(Registry::builtin()),
            ops: Arc::new(ShadowOps::new(None)),
            workroot: std::env::temp_dir().join("edots-serve-test"),
        };
        routes(App {
            engine: Arc::new(engine),
            token_hash: edots_core::sha256_hex("secret-token"),
        })
    }

    #[tokio::test]
    async fn routes_need_the_token() {
        let res = app()
            .oneshot(Request::get("/health").body(Body::empty()).expect("req"))
            .await
            .expect("res");
        assert_eq!(res.status(), StatusCode::OK);
        let res = app()
            .oneshot(
                Request::get("/api/agents")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("res");
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let req = Request::get("/api/agents")
            .header("authorization", "Bearer secret-token")
            .body(Body::empty())
            .expect("req");
        let res = app().oneshot(req).await.expect("res");
        assert_eq!(res.status(), StatusCode::OK);
        let req = Request::get("/api/tasks/nope")
            .header("authorization", "Bearer secret-token")
            .body(Body::empty())
            .expect("req");
        assert_eq!(
            app().oneshot(req).await.expect("res").status(),
            StatusCode::NOT_FOUND
        );
    }
}
