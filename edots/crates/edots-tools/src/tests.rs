use std::path::Path;
use std::sync::Arc;

use edots_core::{EdotsConfig, MemStore, Store};
use serde_json::json;

use super::*;

fn ctx(agent: Option<&str>, ops: Arc<dyn Ops>, store: Arc<MemStore>, dir: &Path) -> ToolCtx {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let cfg = Arc::new(EdotsConfig::load(&root).expect("agent.toml"));
    let profile = agent.and_then(|a| cfg.agent(a).cloned());
    ToolCtx {
        cfg,
        store,
        ops,
        task_id: "t1".into(),
        agent: agent.unwrap_or("coordinator").into(),
        profile,
        chat: "42".into(),
        workdir: dir.to_path_buf(),
    }
}

#[tokio::test]
async fn start_runner_runs_only_auto_actions_of_the_agents_own_list() {
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(FakeOps::default());
    let store = Arc::new(MemStore::new());
    let c = ctx(Some("reports"), ops.clone(), store.clone(), dir.path());
    let r = Registry::builtin();
    let out = r
        .call(
            &c,
            "start_runner",
            r#"{"action":"sale","inputs":{"today":"1"}}"#,
        )
        .await;
    assert!(out.text.starts_with("started sale"), "{}", out.text);
    assert_eq!(
        ops.done(),
        vec![Done::Run("sale".into(), json!({"today": "1"}))]
    );
    assert!(store.task("t1").await.is_err());
    // not its action
    let out = r.call(&c, "start_runner", r#"{"action":"ajiospf"}"#).await;
    assert!(out.text.contains("not one of yours"), "{}", out.text);
    // an input the action does not take
    let out = r
        .call(
            &c,
            "start_runner",
            r#"{"action":"sale","inputs":{"rm":"-rf"}}"#,
        )
        .await;
    assert!(out.text.contains("not allowed"), "{}", out.text);
    // a tool the profile does not have
    let out = r
        .call(&c, "remember", r#"{"kind":"fact","text":"x"}"#)
        .await;
    assert!(out.text.contains("not one of yours"), "{}", out.text);
}

#[tokio::test]
async fn edots_own_actions_start_their_workflow_directly() {
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(FakeOps::default());
    let c = ctx(
        Some("analyst"),
        ops.clone(),
        Arc::new(MemStore::new()),
        dir.path(),
    );
    let out = Registry::builtin()
        .call(
            &c,
            "start_runner",
            r#"{"action":"scrape","inputs":{"recipe":"example.json"}}"#,
        )
        .await;
    assert!(out.text.starts_with("started scrape"), "{}", out.text);
    assert_eq!(
        ops.done(),
        vec![Done::Run(
            "edots-scrape.yml".into(),
            json!({"recipe": "example.json"})
        )]
    );
}

#[tokio::test]
async fn outward_actions_only_go_through_propose() {
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(FakeOps::default());
    let store = Arc::new(MemStore::new());
    let c = ctx(Some("ajio"), ops.clone(), store.clone(), dir.path());
    let r = Registry::builtin();
    let out = r.call(&c, "start_runner", r#"{"action":"ajiospf"}"#).await;
    assert!(out.text.contains("use propose"), "{}", out.text);
    assert!(ops.done().is_empty());
    let out = r
        .call(
            &c,
            "propose",
            r#"{"action":"ajiospf","inputs":{"dry_run":"1"},"summary":"AJIO SPF test run"}"#,
        )
        .await;
    assert!(
        out.text
            .contains("nothing runs until the owner taps Approve"),
        "{}",
        out.text
    );
    assert_eq!(store.approvals("pending").await.expect("list").len(), 1);
}

#[tokio::test]
async fn shadow_ops_start_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(ShadowOps::new(None));
    let c = ctx(None, ops.clone(), Arc::new(MemStore::new()), dir.path());
    let out = Registry::builtin()
        .call(&c, "start_runner", r#"{"action":"vms"}"#)
        .await;
    assert!(out.text.contains("was not started"), "{}", out.text);
    assert_eq!(ops.done().len(), 1);
}

#[tokio::test]
async fn wait_run_returns_when_the_run_finishes() {
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(FakeOps::with_runs(vec![RunInfo {
        id: 7,
        workflow: "sale.yml".into(),
        status: "completed".into(),
        conclusion: Some("success".into()),
        created_at: "2099-01-01T00:00:00Z".into(),
        event: "workflow_dispatch".into(),
    }]));
    let c = ctx(Some("reports"), ops, Arc::new(MemStore::new()), dir.path());
    let out = Registry::builtin()
        .call(&c, "wait_run", r#"{"workflow":"sale"}"#)
        .await;
    assert!(
        out.text
            .starts_with("finished: run 7 of sale.yml: completed, success"),
        "{}",
        out.text
    );
    assert_eq!(runners::iso_to_unix("1970-01-02T00:00:00Z"), Some(86_400));
}

#[tokio::test]
async fn files_stay_inside_the_task_folder_and_round_trip() {
    let dir = tempfile::tempdir().expect("dir");
    let c = ctx(
        Some("reports"),
        Arc::new(FakeOps::default()),
        Arc::new(MemStore::new()),
        dir.path(),
    );
    let r = Registry::builtin();
    let out = r
        .call(
            &c,
            "write_xlsx",
            r#"{"name":"r.xlsx","sheets":[{"name":"S","rows":[["style","orders"],["A1",12],["B2",3.5]]}]}"#,
        )
        .await;
    assert_eq!(out.text, "wrote r.xlsx (2 rows)");
    let out = r.call(&c, "read_file", r#"{"path":"r.xlsx"}"#).await;
    assert!(out.text.contains("2 rows after the header"), "{}", out.text);
    assert!(out.text.contains("A1 | 12"), "{}", out.text);
    let out = r.call(&c, "read_file", r#"{"path":"../etc/passwd"}"#).await;
    assert!(
        out.text
            .starts_with("error: only files of this task's folder"),
        "{}",
        out.text
    );
    assert_eq!(
        files::split_csv(r#"a,"b,c","d""e""#),
        vec!["a", "b,c", "d\"e"]
    );
}

#[tokio::test]
async fn knowledge_search_finds_portal_docs_and_memory_is_coordinator_only() {
    let dir = tempfile::tempdir().expect("dir");
    let store = Arc::new(MemStore::new());
    let c = ctx(
        None,
        Arc::new(FakeOps::default()),
        store.clone(),
        dir.path(),
    );
    let r = Registry::builtin();
    let out = r
        .call(&c, "knowledge_search", r#"{"query":"myntra seller api"}"#)
        .await;
    assert!(out.text.starts_with('['), "{}", out.text);
    let out = r
        .call(
            &c,
            "remember",
            r#"{"kind":"fact","text":"MAIN account ships from Surat"}"#,
        )
        .await;
    assert!(out.text.starts_with("noted"), "{}", out.text);
    let out = r.call(&c, "recall", r#"{"query":"surat"}"#).await;
    assert_eq!(out.text, "(fact) MAIN account ships from Surat");
}

#[test]
fn every_schema_is_an_object() {
    for t in Registry::builtin().names() {
        let s = Registry::builtin().get(t).expect("tool").parameters();
        assert_eq!(s["type"], "object", "{t}: {s}");
        assert!(s.get("properties").is_some(), "{t}: {s}");
    }
}

#[tokio::test]
async fn a_recipe_is_saved_and_runs_its_steps_again() {
    let dir = tempfile::tempdir().expect("dir");
    let ops = Arc::new(FakeOps::default());
    let store = Arc::new(MemStore::new());
    let c = ctx(None, ops.clone(), store.clone(), dir.path());
    let r = recipes::with_recipes(Registry::builtin());
    let out = r
        .call(&c, "save_recipe", r#"{"name":"sale_now","about":"today's sale report","steps":[{"tool":"start_runner","args":{"action":"sale","inputs":{"today":"1"}}}]}"#)
        .await;
    assert_eq!(out.text, "saved recipe sale_now (1 steps)");
    let out = r
        .call(
            &c,
            "save_recipe",
            r#"{"name":"bad","about":"x","steps":[{"tool":"remember","args":{}}]}"#,
        )
        .await;
    assert!(out.text.contains("cannot be in a recipe"), "{}", out.text);
    let out = r.call(&c, "list_recipes", "{}").await;
    assert_eq!(out.text, "sale_now: today's sale report (start_runner)");
    let out = r.call(&c, "run_recipe", r#"{"name":"sale_now"}"#).await;
    assert!(
        out.text.contains("step 1 (start_runner): started sale"),
        "{}",
        out.text
    );
    assert_eq!(
        ops.done(),
        vec![Done::Run("sale".into(), json!({"today": "1"}))]
    );
}

#[test]
fn app_chats_name_their_request_and_person() {
    let chat = "app:user_1:0f8fad5b-d9cb-469f-a165-70867728950e";
    assert_eq!(
        crate::app_request(chat),
        Some("0f8fad5b-d9cb-469f-a165-70867728950e")
    );
    assert_eq!(crate::conversation(chat), "app:user_1");
    assert_eq!(
        crate::conversation(&format!("edots-shadow:{chat}")),
        "edots-shadow:app:user_1"
    );
    assert_eq!(crate::app_request("123456"), None);
    assert_eq!(crate::conversation("123456"), "123456");
    assert_eq!(crate::app_request("app:user_1:short"), None);
}

#[test]
fn excel_dates_read_as_dates() {
    assert_eq!(
        crate::files::excel_date(46357.0).as_deref(),
        Some("2026-12-01")
    );
    assert_eq!(crate::files::excel_date(25569.0), None);
    let mut rows = vec![
        vec!["46357".to_string()],
        vec!["Date".to_string(), "MYNTRA".to_string()],
        vec!["46358".to_string(), "212".to_string()],
    ];
    crate::files::dates_readable(&mut rows);
    assert_eq!(rows[2][0], "2026-12-02");
    assert_eq!(rows[2][1], "212");
}

#[test]
fn quoted_numbers_and_drive_paths_are_understood() {
    #[derive(serde::Deserialize)]
    struct A {
        limit: usize,
    }
    let a: A = crate::args(serde_json::json!({"limit": "5"})).expect("quoted number");
    assert_eq!(a.limit, 5);
    let dir = std::env::temp_dir().join("edots-saved-test");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("SALE REPORT.xlsx"), b"x").expect("file");
    let p = crate::files::saved(&dir, "AGENT WORK/DAILY REPORTING/SALE REPORT.xlsx").expect("path");
    assert_eq!(p, dir.join("SALE REPORT.xlsx"));
}
