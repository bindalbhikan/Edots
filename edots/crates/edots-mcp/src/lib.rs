//! eDots's own MCP server (docs/edots/plan.md, eDots MCP server): any agent the owner allows (RAVAN or another) can
//! use eDots's workings as tools, with its own token, while eDots keeps control of everything outward. It is the
//! only link between eDots and other agents; eDots itself calls no other agent.
//!
//! Transport: Streamable HTTP at `/mcp` (rmcp), mounted by `edots serve`. Auth: `Authorization: Bearer <token>`;
//! the token's SHA-256 is looked up in D1 (`edots_mcp_token`, revocable in the app) with its client name and scopes.
//!
//! | Tool | Scope |
//! |---|---|
//! | `list_actions`, `run_status`, `task_status`, `list_approvals` | read |
//! | `run_report` (an `auto` action: only makes a report) | run_auto |
//! | `propose_action` (any other action: the owner's Approve card; the caller gets "waiting for approval") | propose |
//! | `create_task` (a whole job for the coordinator) | task |
//!
//! Never exposed: approving, rules or settings, memory writes, secrets, logins. Text a caller sends is data.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use edots_agent::{Engine, Incoming};
use edots_core::Source;
use edots_tools::ToolCtx;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{Value, json};

/// Who is calling: put on the request by the auth layer.
#[derive(Clone, Debug)]
pub struct Caller {
    pub client: String,
    pub scopes: Vec<String>,
}

/// The MCP tools, with the scope each needs.
pub const TOOLS: [(&str, &str, &str); 7] = [
    (
        "list_actions",
        "read",
        "The actions (workings) eDots can run, their inputs and whether they run at once (auto).",
    ),
    (
        "run_status",
        "read",
        "State of recent runs of a workflow or action (or one run by run_id).",
    ),
    (
        "task_status",
        "read",
        "A task's state, result and steps, by task_id.",
    ),
    (
        "list_approvals",
        "read",
        "What is waiting for the owner's yes (read only).",
    ),
    (
        "run_report",
        "run_auto",
        "Start an action marked auto (it only makes a report); returns at once.",
    ),
    (
        "propose_action",
        "propose",
        "Ask for any other action: the owner gets an Approve / Reject card; you get 'waiting for approval'.",
    ),
    (
        "create_task",
        "task",
        "Hand a whole job to eDots's coordinator; returns its answer and the task id.",
    ),
];

fn schema(name: &str) -> JsonObject {
    let v = match name {
        "run_status" => json!({"type": "object", "properties": {
            "workflow": {"type": "string"}, "run_id": {"type": "integer"}, "limit": {"type": "integer"}}}),
        "task_status" => {
            json!({"type": "object", "properties": {"task_id": {"type": "string"}}, "required": ["task_id"]})
        }
        "run_report" => json!({"type": "object", "properties": {
            "action": {"type": "string"}, "inputs": {"type": "object", "additionalProperties": {"type": "string"}}},
            "required": ["action"]}),
        "propose_action" => json!({"type": "object", "properties": {
            "action": {"type": "string"}, "inputs": {"type": "object", "additionalProperties": {"type": "string"}},
            "summary": {"type": "string"}}, "required": ["action", "summary"]}),
        "create_task" => {
            json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]})
        }
        _ => json!({"type": "object", "properties": {}}),
    };
    v.as_object().cloned().unwrap_or_default()
}

/// The server: one per session (rmcp makes it with the factory), all sharing the engine.
#[derive(Clone)]
pub struct EdotsMcp {
    pub engine: Arc<Engine>,
    /// The owner's chat: approval cards and MCP tasks answer there (EDOTS_OWNER_CHAT).
    pub owner_chat: String,
}

fn caller(ctx: &RequestContext<RoleServer>) -> Option<Caller> {
    ctx.extensions
        .get::<http::request::Parts>()
        .and_then(|p| p.extensions.get::<Caller>().cloned())
}

fn text(t: impl Into<String>) -> CallToolResponse {
    CallToolResult::success(vec![ContentBlock::text(t.into())]).into()
}

fn fail(t: impl Into<String>) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(t.into())]).into()
}

impl EdotsMcp {
    fn tool_ctx(&self, client: &str) -> ToolCtx {
        ToolCtx {
            cfg: self.engine.cfg.clone(),
            store: self.engine.store.clone(),
            ops: self.engine.ops.clone(),
            task_id: format!("mcp-{client}"),
            agent: format!("mcp:{client}"),
            profile: None,
            chat: self.owner_chat.clone(),
            workdir: self.engine.workroot.join(format!("mcp-{client}")),
        }
    }

    /// Runs one tool for a caller (also what the tests call).
    pub async fn run(&self, who: &Caller, name: &str, args: Value) -> CallToolResponse {
        let Some((_, scope, _)) = TOOLS.iter().find(|(n, _, _)| *n == name) else {
            return fail(format!("no tool {name}"));
        };
        if !who.scopes.iter().any(|s| s == scope) {
            return fail(format!("this token has no {scope} scope"));
        }
        tracing::info!("mcp {} calls {name}", who.client);
        let ctx = self.tool_ctx(&who.client);
        let tools = &self.engine.tools;
        let call = |tool: &'static str, a: Value| {
            let ctx = ctx.clone();
            async move {
                match tools.get(tool) {
                    Some(t) => match t.call(&ctx, a).await {
                        Ok(o) => text(o.text),
                        Err(e) => fail(e.to_string()),
                    },
                    None => fail(format!("{tool} is not in this build")),
                }
            }
        };
        match name {
            "list_actions" => call("list_actions", json!({})).await,
            "run_status" => call("run_status", args).await,
            "run_report" => {
                let action = args["action"].as_str().unwrap_or("");
                if !self.engine.cfg.actions.get(action).is_some_and(|a| a.auto) {
                    return fail(format!(
                        "{action} is not an auto action: use propose_action"
                    ));
                }
                call("start_runner", args).await
            }
            "propose_action" => {
                if self.owner_chat.is_empty() {
                    return fail(
                        "eDots has no owner chat set (EDOTS_OWNER_CHAT): nothing can be proposed",
                    );
                }
                let mut a = args;
                let summary = a["summary"].as_str().unwrap_or("").to_string();
                a["summary"] = json!(format!("{summary} (asked by {})", who.client));
                call("propose", a).await
            }
            "task_status" => {
                let id = args["task_id"].as_str().unwrap_or("");
                match self.engine.store.task(id).await {
                    Ok(p) => text(
                        json!({"task": p.task, "steps": p.steps.len(), "approvals": p.approvals, "runs": p.runs})
                            .to_string(),
                    ),
                    Err(e) => fail(e.to_string()),
                }
            }
            "list_approvals" => match self.engine.store.approvals("pending").await {
                Ok(list) => text(json!({"approvals": list}).to_string()),
                Err(e) => fail(e.to_string()),
            },
            "create_task" => {
                let t = args["text"].as_str().unwrap_or("").trim().to_string();
                if t.is_empty() || t.len() > 4000 {
                    return fail("give the job in 1 to 4,000 characters");
                }
                if self.owner_chat.is_empty() {
                    return fail(
                        "eDots has no owner chat set (EDOTS_OWNER_CHAT): no task can be made",
                    );
                }
                let msg = Incoming {
                    text: format!("(from the agent {}) {t}", who.client),
                    source: Source::Mcp,
                    chat: self.owner_chat.clone(),
                    task_id: None,
                };
                match self.engine.handle(msg).await {
                    Ok(a) => text(
                        json!({"task_id": a.task_id, "status": a.status, "answer": a.text})
                            .to_string(),
                    ),
                    Err(e) => fail(e.to_string()),
                }
            }
            _ => fail(format!("no tool {name}")),
        }
    }
}

impl ServerHandler for EdotsMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let scopes = caller(&context).map(|c| c.scopes).unwrap_or_default();
        let tools = TOOLS
            .iter()
            .filter(|(_, s, _)| scopes.iter().any(|x| x == s))
            .map(|(n, _, d)| Tool::new(*n, *d, Arc::new(schema(n))))
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let Some(who) = caller(&context) else {
            return Err(McpError::invalid_request("not signed in", None));
        };
        let args = Value::Object(request.arguments.unwrap_or_default());
        Ok(self.run(&who, &request.name, args).await)
    }
}

/// The auth layer: a bearer token whose hash D1 knows, not revoked; its client and scopes go on the request.
async fn auth(State(engine): State<Arc<Engine>>, mut req: Request, next: Next) -> Response {
    let token = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string();
    if token.len() < 24 {
        return (StatusCode::UNAUTHORIZED, "a bearer token is needed").into_response();
    }
    match engine
        .store
        .mcp_scopes(&edots_core::sha256_hex(&token))
        .await
    {
        Ok(Some((client, scopes))) => {
            req.extensions_mut().insert(Caller { client, scopes });
            next.run(req).await
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, "unknown or revoked token").into_response(),
        Err(e) => {
            tracing::warn!("mcp token not checked: {e}");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "the token could not be checked",
            )
                .into_response()
        }
    }
}

/// The `/mcp` route, behind the token check. `hosts`: the host names it is served at (Host header check against
/// DNS rebinding; loopback names are always allowed).
pub fn router(engine: Arc<Engine>, owner_chat: String, hosts: &[String]) -> axum::Router {
    let server = EdotsMcp {
        engine: engine.clone(),
        owner_chat,
    };
    let mut allowed: Vec<String> = ["localhost", "127.0.0.1", "::1"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    allowed.extend(hosts.iter().cloned());
    let config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(allowed)
        .with_json_response(true)
        .with_max_request_body_bytes(256 * 1024);
    let service: StreamableHttpService<EdotsMcp, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(engine, auth))
}

#[cfg(test)]
mod tests;
