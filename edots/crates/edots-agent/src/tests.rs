//! Golden runs of the whole loop on a scripted model: the model's replies are fixed, so what the loop does with
//! them (tools called, steps saved, the check, the task's state) is what is tested.

use std::path::Path;
use std::sync::Arc;

use edots_core::{EdotsConfig, MemStore, Source, StepKind, Store, TaskStatus};
use edots_router::{Key, Keys, Reply, Router, Scripted};
use edots_tools::{Done, FakeOps, Registry, RunInfo};
use serde_json::{Value, json};

use super::*;

fn say(text: &str) -> Reply {
    Reply::Http(
        200,
        json!({"choices": [{"message": {"role": "assistant", "content": text}}],
                            "usage": {"prompt_tokens": 100, "completion_tokens": 20}}),
    )
}

fn call(name: &str, args: Value) -> Reply {
    Reply::Http(
        200,
        json!({"choices": [{"message": {"role": "assistant", "content": null,
        "tool_calls": [{"id": "c1", "type": "function", "function": {"name": name, "arguments": args.to_string()}}]}}]}),
    )
}

struct Rig {
    engine: Engine,
    store: Arc<MemStore>,
    ops: Arc<FakeOps>,
    script: Arc<Scripted>,
    _dir: tempfile::TempDir,
}

fn rig(extra_toml: &str, replies: Vec<Reply>) -> Rig {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let text = std::fs::read_to_string(root.join("agent.toml")).expect("agent.toml") + extra_toml;
    let cfg = Arc::new(EdotsConfig::parse(&root, &text).expect("cfg"));
    let store = Arc::new(MemStore::new());
    let script = Arc::new(Scripted::new(replies));
    let mut keys = Keys::default();
    keys.by_provider.insert(
        "groq".into(),
        vec![Key {
            id: "g".into(),
            secret: "x".into(),
        }],
    );
    keys.by_provider.insert(
        "google".into(),
        vec![Key {
            id: "o".into(),
            secret: "y".into(),
        }],
    );
    let router = Arc::new(Router::new(
        cfg.clone(),
        store.clone(),
        script.clone(),
        keys,
    ));
    let ops = Arc::new(FakeOps::with_runs(vec![RunInfo {
        id: 77,
        workflow: "sale.yml".into(),
        status: "completed".into(),
        conclusion: Some("success".into()),
        created_at: "2099-01-01T00:00:00Z".into(),
        event: "workflow_dispatch".into(),
    }]));
    let dir = tempfile::tempdir().expect("dir");
    let engine = Engine {
        cfg,
        store: store.clone(),
        router,
        tools: Arc::new(Registry::builtin()),
        ops: ops.clone(),
        workroot: dir.path().to_path_buf(),
    };
    Rig {
        engine,
        store,
        ops,
        script,
        _dir: dir,
    }
}

fn msg(text: &str) -> Incoming {
    Incoming {
        text: text.into(),
        source: Source::Telegram,
        chat: "42".into(),
        task_id: None,
    }
}

#[tokio::test]
async fn a_report_task_plans_delegates_runs_waits_and_answers() {
    let r = rig(
        "",
        vec![
            say(
                r#"{"title":"Sale report today","subtasks":[{"agent":"reports","brief":"Make today's sale report","result":"run id and result"}]}"#,
            ),
            call(
                "start_runner",
                json!({"action": "sale", "inputs": {"today": "1"}}),
            ),
            call("wait_run", json!({"workflow": "sale"})),
            say("The sale report run 77 finished with success."),
            say("Aaj ka sale report ban gaya (run 77, success)."),
        ],
    );
    let a = r
        .engine
        .handle(msg("aaj ka sale report bana do"))
        .await
        .expect("answer");
    assert_eq!(a.status, TaskStatus::Done);
    assert_eq!(a.text, "Aaj ka sale report ban gaya (run 77, success).");
    assert_eq!(
        r.ops.done(),
        vec![Done::Run("sale".into(), json!({"today": "1"}))]
    );
    let page = r.store.task(&a.task_id).await.expect("page");
    assert_eq!(page.task.title, "Sale report today");
    assert_eq!(page.runs.len(), 1);
    let kinds: Vec<StepKind> = page.steps.iter().map(|s| s.kind).collect();
    assert_eq!(kinds.first(), Some(&StepKind::Plan));
    assert!(kinds.contains(&StepKind::ToolCall) && kinds.contains(&StepKind::Report));
    assert_eq!(kinds.last(), Some(&StepKind::Answer));
    assert!(page.task.tokens > 0);
    // the sub-agent got only its own tools; the planner asked for JSON
    let bodies = r.script.bodies();
    assert_eq!(bodies[0]["response_format"]["type"], "json_object");
    let tools: Vec<&str> = bodies[1]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap_or(""))
        .collect();
    assert!(
        tools.contains(&"start_runner")
            && !tools.contains(&"remember")
            && !tools.contains(&"send_file")
    );
    assert_eq!(r.store.turns("42", 5).await.expect("turns").len(), 1);
}

#[tokio::test]
async fn a_figure_no_tool_gave_is_rewritten_by_another_provider_or_flagged() {
    let r = rig(
        "",
        vec![
            say(
                r#"{"title":"Sale","subtasks":[{"agent":"reports","brief":"today's sale","result":"orders"}]}"#,
            ),
            say("I could not run anything."),
            say("Aaj 1,500 orders aaye."),
            // the rewrite (google, not groq which wrote the answer) still invents a figure: it is flagged
            say("Aaj 1,450 orders aaye."),
        ],
    );
    let a = r
        .engine
        .handle(msg("aaj kitne orders aaye"))
        .await
        .expect("answer");
    assert!(
        a.text
            .ends_with("(Not checked against a tool result: 1,450)"),
        "{}",
        a.text
    );
    let urls = r.script.urls();
    assert!(urls[3].contains("generativelanguage"), "{urls:?}");
    let checks: Vec<String> = r
        .store
        .steps_of(&a.task_id)
        .into_iter()
        .filter(|s| s.kind == StepKind::Check)
        .map(|s| s.text)
        .collect();
    assert_eq!(checks[0], "figures not in any tool result: 1,500");
}

#[tokio::test]
async fn an_outward_step_waits_for_the_owner() {
    let r = rig(
        "",
        vec![
            say(
                r#"{"title":"AJIO SPF claims","subtasks":[{"agent":"ajio","brief":"Raise this week's AJIO SPF claims","result":"what was asked"}]}"#,
            ),
            call(
                "propose",
                json!({"action": "ajiospf", "summary": "Raise this week's AJIO SPF claims"}),
            ),
            say("Approval card sent for ajiospf."),
            say("AJIO SPF claims ka approval card bheja hai; Approve dabane par hi chalega."),
        ],
    );
    let a = r
        .engine
        .handle(msg("AJIO SPF claims raise karo"))
        .await
        .expect("answer");
    assert_eq!(a.status, TaskStatus::WaitingYou);
    assert!(matches!(&r.ops.done()[0], Done::Proposed(action, _, _) if action == "ajiospf"));
    assert!(!r.ops.done().iter().any(|d| matches!(d, Done::Run(..))));
}

#[tokio::test]
async fn a_known_command_uses_no_model_and_a_question_waits() {
    let r = rig(
        "\n[[edots.commands]]\nwords = [\"sale today\"]\naction = \"sale\"\ninputs = { today = \"1\" }\n",
        vec![],
    );
    let a = r.engine.handle(msg("/sale today")).await.expect("answer");
    assert!(a.text.starts_with("started sale"), "{}", a.text);
    assert!(r.script.urls().is_empty());

    let r = rig(
        "",
        vec![say(
            r#"{"title":"Returns","question":"Kaunse mahine ke returns? Nov ya Dec?","subtasks":[]}"#,
        )],
    );
    let a = r
        .engine
        .handle(msg("returns dikhao"))
        .await
        .expect("answer");
    assert_eq!(a.status, TaskStatus::WaitingYou);
    assert_eq!(a.text, "Kaunse mahine ke returns? Nov ya Dec?");
}

#[tokio::test]
async fn a_plain_reply_needs_no_tools_and_no_model_means_a_failed_task() {
    let r = rig(
        "",
        vec![say(
            r#"{"title":"Hello","reply":"Namaste! Main eDots hoon.","subtasks":[]}"#,
        )],
    );
    let a = r.engine.handle(msg("hi")).await.expect("answer");
    assert_eq!(
        (a.status, a.text.as_str()),
        (TaskStatus::Done, "Namaste! Main eDots hoon.")
    );

    let r = rig("", vec![]);
    let a = r.engine.handle(msg("hi")).await.expect("answer");
    assert_eq!(a.status, TaskStatus::Failed);
    assert!(
        a.text.starts_with("I could not work on this right now"),
        "{}",
        a.text
    );
}

#[test]
fn plans_are_read_from_fenced_json_and_text_is_tidied() {
    let p = parse_plan(
        "```json\n{\"title\":\"x\",\"subtasks\":[{\"agent\":\"ajio\",\"brief\":\"b\"}]}\n```",
    )
    .expect("plan");
    assert_eq!(p.subtasks[0].agent, "ajio");
    assert_eq!(
        tidy("## Sale\n\n\n**1,234** orders \u{2014} done"),
        "Sale\n\n1,234 orders - done"
    );
}

#[tokio::test]
async fn a_stopped_task_stops_its_agents_and_says_so() {
    let r = rig(
        "",
        vec![say(
            r#"{"title":"Sale report today","subtasks":[{"agent":"reports","brief":"Make today's sale report","result":"run id"}]}"#,
        )],
    );
    // the owner pressed Stop on the board while the task was being planned
    let mut task = r
        .engine
        .new_task(&msg("aaj ka sale report bana do"), edots_core::now());
    task.status = TaskStatus::Stopped;
    r.store.create_task(&task).await.expect("create");
    let id = task.id.clone();
    let a = r
        .engine
        .handle(Incoming {
            task_id: Some(id.clone()),
            ..msg("aaj ka sale report bana do")
        })
        .await
        .expect("answer");
    assert_eq!(a.status, TaskStatus::Stopped);
    assert!(a.text.starts_with("Stopped"));
    assert!(r.ops.done().is_empty());
    // the planner's model call is counted on the task
    let page = r.store.task(&a.task_id).await.expect("page");
    assert!(page.task.tokens > 0);
}

#[test]
fn older_tool_results_are_cut() {
    use edots_router::Message;
    let long = "x".repeat(5000);
    let msgs = vec![
        Message::user("q"),
        Message::tool("1", long.clone()),
        Message::tool("2", long.clone()),
        Message::tool("3", long.clone()),
    ];
    let c = compact(&msgs);
    assert!(c[1].text().len() < 1700);
    assert_eq!(c[2].text().len(), 5000);
    assert_eq!(c[3].text().len(), 5000);
}
