//! eDots's AI router (docs/edots/architecture.md, AI router).

pub mod chat;
pub mod providers;
pub mod router;
pub mod script;

pub use chat::{ChatRequest, ChatResponse, FunctionCall, Message, ToolCall, ToolSpec};
pub use router::{HttpTransport, Key, Keys, Reply, Router, Transport};
pub use script::Scripted;

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use edots_core::{EdotsConfig, MemStore, Priority, ProviderSwitch, Store, Tier};
    use serde_json::json;

    use super::*;

    fn cfg(extra: &str) -> Arc<EdotsConfig> {
        Arc::new(EdotsConfig::parse(Path::new("."), extra).expect("cfg"))
    }

    fn keys(providers: &[&str]) -> Keys {
        let mut k = Keys::default();
        for p in providers {
            k.by_provider.insert(
                (*p).into(),
                vec![
                    Key {
                        id: format!("{p}:1"),
                        secret: "s".into(),
                    },
                    Key {
                        id: format!("{p}:2"),
                        secret: "t".into(),
                    },
                ],
            );
        }
        k
    }

    fn ok(text: &str) -> Reply {
        Reply::Http(
            200,
            json!({"choices": [{"message": {"role": "assistant", "content": text}}],
                   "usage": {"prompt_tokens": 10, "completion_tokens": 5}}),
        )
    }

    fn req(tier: Tier) -> ChatRequest {
        ChatRequest::new(tier, vec![Message::user("hi")]).for_task("t1", "coordinator")
    }

    #[tokio::test]
    async fn follows_the_order_and_skips_providers_without_a_key() {
        let script = Arc::new(Scripted::new(vec![ok("from google")]));
        let store = Arc::new(MemStore::new());
        let r = Router::new(cfg(""), store.clone(), script.clone(), keys(&["google"]));
        let a = r.complete(&req(Tier::Fast)).await.expect("answer");
        assert_eq!(a.provider, "google");
        assert_eq!(a.message.text(), "from google");
        assert!(script.urls()[0].starts_with("https://generativelanguage.googleapis.com/"));
        assert_eq!(store.calls().len(), 1);
    }

    #[tokio::test]
    async fn a_rate_limit_moves_to_the_next_key_then_the_next_provider() {
        let script = Arc::new(Scripted::new(vec![
            Reply::Http(429, json!({"error": {"message": "slow down"}})),
            Reply::Http(429, json!({})),
            ok("nvidia here"),
        ]));
        let store = Arc::new(MemStore::new());
        let r = Router::new(
            cfg(""),
            store.clone(),
            script.clone(),
            keys(&["groq", "nvidia"]),
        );
        let a = r.complete(&req(Tier::Fast)).await.expect("answer");
        assert_eq!(a.provider, "nvidia");
        let outcomes: Vec<String> = store.calls().iter().map(|c| c.outcome.clone()).collect();
        assert_eq!(outcomes, vec!["rate_limited", "rate_limited", "ok"]);
        // the resting groq keys are skipped on the next call
        script.push(ok("again"));
        let b = r.complete(&req(Tier::Fast)).await.expect("answer");
        assert_eq!(b.provider, "nvidia");
        assert_eq!(script.urls().len(), 4);
    }

    #[tokio::test]
    async fn a_server_error_is_retried_once_a_timeout_rests_the_provider() {
        let script = Arc::new(Scripted::new(vec![
            Reply::Http(500, json!({})),
            ok("second try"),
        ]));
        let r = Router::new(
            cfg(""),
            Arc::new(MemStore::new()),
            script.clone(),
            keys(&["groq"]),
        );
        assert_eq!(
            r.complete(&req(Tier::Fast))
                .await
                .expect("ok")
                .message
                .text(),
            "second try"
        );
        // a timeout is not tried again on the same provider, and the provider rests at once
        let before = script.urls().len();
        script.push(Reply::Timeout);
        let e = r.complete(&req(Tier::Fast)).await.expect_err("timeout");
        assert!(e.to_string().contains("timeout"), "{e}");
        assert_eq!(script.urls().len(), before + 1);
        // resting, still the only one: the last resort answers rather than nothing
        script.push(ok("late"));
        assert_eq!(
            r.complete(&req(Tier::Fast))
                .await
                .expect("ok")
                .message
                .text(),
            "late"
        );
    }

    #[tokio::test]
    async fn paid_providers_need_a_budget() {
        let script = Arc::new(Scripted::new(vec![ok("paid")]));
        let store = Arc::new(MemStore::new());
        let r = Router::new(cfg(""), store.clone(), script.clone(), keys(&["anthropic"]));
        assert!(r.complete(&req(Tier::Smart)).await.is_err());
        let r = Router::new(
            cfg(
                "[edots.limits]\ndaily_budget_usd = 1.0\n[edots.model.prices]\n\"claude-sonnet-5-5\" = [3.0, 15.0]\n",
            ),
            store,
            script,
            keys(&["anthropic"]),
        );
        let a = r.complete(&req(Tier::Smart)).await.expect("paid");
        assert_eq!(a.provider, "anthropic");
        assert!(a.cost_usd > 0.0);
    }

    #[tokio::test]
    async fn the_owners_saved_order_wins_and_switched_off_ones_are_skipped() {
        let script = Arc::new(Scripted::new(vec![ok("or")]));
        let store = Arc::new(MemStore::new());
        store
            .put_priority(&Priority {
                tier: Tier::Fast,
                providers: vec![
                    ProviderSwitch {
                        name: "groq".into(),
                        on: false,
                    },
                    ProviderSwitch {
                        name: "openrouter".into(),
                        on: true,
                    },
                ],
                revision: 0,
            })
            .await
            .expect("save");
        let r = Router::new(cfg(""), store, script, keys(&["groq", "openrouter"]));
        let a = r.complete(&req(Tier::Fast)).await.expect("answer");
        assert_eq!(a.provider, "openrouter");
    }

    #[tokio::test]
    async fn broken_tool_arguments_get_one_repair_try_and_avoid_is_honoured() {
        let bad = Reply::Http(
            200,
            json!({"choices": [{"message": {"role": "assistant", "content": null,
                "tool_calls": [{"id": "a", "type": "function", "function": {"name": "x", "arguments": "{oops"}}]}}]}),
        );
        let good = Reply::Http(
            200,
            json!({"choices": [{"message": {"role": "assistant",
                "tool_calls": [{"type": "function", "function": {"name": "x", "arguments": "{\"a\":1}"}}]}}]}),
        );
        let script = Arc::new(Scripted::new(vec![bad, good]));
        let r = Router::new(
            cfg(""),
            Arc::new(MemStore::new()),
            script,
            keys(&["groq", "google"]),
        );
        let spec = ToolSpec {
            name: "x".into(),
            description: "x".into(),
            parameters: json!({"type": "object"}),
        };
        let a = r
            .complete(&req(Tier::Fast).tools(vec![spec]).avoid(Some("groq".into())))
            .await
            .expect("answer");
        assert_eq!(a.provider, "google");
        assert_eq!(a.message.tool_calls[0].id, "call_0");
    }

    #[tokio::test]
    async fn a_tool_call_message_is_sent_with_an_empty_text() {
        let script = Arc::new(Scripted::new(vec![ok("done")]));
        let r = Router::new(
            cfg(""),
            Arc::new(MemStore::new()),
            script.clone(),
            keys(&["groq"]),
        );
        let mut m = Message::assistant("");
        m.content = None;
        m.tool_calls = vec![ToolCall {
            id: "c".into(),
            kind: "function".into(),
            function: FunctionCall {
                name: "x".into(),
                arguments: "{}".into(),
            },
            extra_content: None,
        }];
        let req = ChatRequest::new(
            Tier::Fast,
            vec![Message::user("hi"), m, Message::tool("c", "r")],
        );
        r.complete(&req).await.expect("answer");
        assert_eq!(script.bodies()[0]["messages"][1]["content"], "");
    }

    #[tokio::test]
    async fn too_long_for_groq_goes_elsewhere() {
        let script = Arc::new(Scripted::new(vec![ok("long ok")]));
        let r = Router::new(
            cfg(""),
            Arc::new(MemStore::new()),
            script,
            keys(&["groq", "google"]),
        );
        let long = ChatRequest::new(Tier::Fast, vec![Message::user("x".repeat(40_000))]);
        assert_eq!(r.complete(&long).await.expect("ok").provider, "google");
    }
}
