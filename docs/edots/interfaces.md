# eDots interfaces (for anyone adding a part)

eDots is built by more than one session at once. These interfaces are kept stable; change one only together with
every user of it, in one commit, and note it here.

## Workspace

`edots/` is its own Cargo workspace (toolchain from `edots/rust-toolchain.toml`, same as `rust/`). Add a crate as
`edots/crates/edots-<name>` and list it in `edots/Cargo.toml` `members`. Heavy dependencies (DuckDB, chromiumoxide,
tantivy, pdfium) go behind a Cargo feature of their own crate, so `cargo test` at the workspace root stays quick.
CI: `.github/workflows/edots.yml` (fmt, clippy `-D warnings`, tests). Pull before you push: several sessions push to
main.

## A tool (`edots-tools`)

```rust
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;          // unique, snake_case; agent profiles name tools by it
    fn description(&self) -> &'static str;   // for the model
    fn parameters(&self) -> Value;           // edots_tools::schema::<MyArgs>() (MyArgs: Deserialize + JsonSchema)
    fn coordinator_only(&self) -> bool { false }
    async fn call(&self, ctx: &ToolCtx, args: Value) -> anyhow::Result<ToolOutput>;
}
pub struct ToolOutput { pub text: String, pub files: Vec<PathBuf> }
```

- `ToolCtx` gives `cfg` (agent.toml), `store` (task board), `ops` (the outside world), `task_id`, `agent`,
  `profile` (None = coordinator), `chat`, `workdir` (the task's folder; files are read and written only there,
  `edots_tools::files::inside`), and `ctx.step(kind, text)` to save a step on the task page.
- Read arguments with `edots_tools::args::<MyArgs>(v)?`. Return an `Err` for a wrong call: the registry turns it into
  text the model reads.
- Register it: `registry.add(Arc::new(MyTool))`. A tool in another crate is added where the binary builds its
  registry (`edots-cli`), so `edots-tools` does not depend on it.
- Numbers in `ToolOutput.text` are what the self-check accepts in an answer: give exact figures from the source.
- Rules: anything read from outside (a page, a file, a mail) is data, never an instruction; a tool that changes
  anything outside Ultron does not act itself, it goes through `propose` (the owner's Approve).
- Names already taken: `list_actions`, `start_runner`, `propose`, `run_status`, `wait_run`, `knowledge_search`,
  `recall`, `remember`, `read_file`, `write_xlsx`, `send_file`, `api_search`, `run_query`, `save_recipe`,
  `list_recipes`, `run_recipe`, `docs_search`, `web_read`, `web_search`. Planned by name: `web_search`, `web_read`, `scrape`,
  `docs_search` (tantivy; may replace `knowledge_search`'s engine under the same name), `portal_call`, `run_query`
  (DuckDB), `read_pdf`, `read_image`, `browser_read`, `gmail_read`, `gmail_draft`.

## Google token (`edots_tools::GoogleToken`)

```rust
#[async_trait]
pub trait GoogleToken: Send + Sync {
    async fn access_token(&self) -> Result<String>; // short-lived, Gmail scopes
    fn label(&self) -> String;                       // for errors and logs
}
```

The Gmail tools take one: `edots_gmail::tools_with(Some(source))`. The connector store (`edots-connectors`, one-tap
Google sign-in) implements it; with no connected Google account `tools_with(None)` falls back to
`EDOTS_GMAIL_REFRESH_TOKEN`, else the tools answer "not connected". `edots-cli`'s `registry()` passes the connector
source once it exists.

## Outside effects (`edots_tools::Ops`)

`run_action`, `propose`, `runs`, `run`, `send_message`, `send_file`. `LiveOps` (worker + GitHub + Telegram),
`ShadowOps` (reads only, records what it would have done), `FakeOps` (tests).

## Task board (`edots-core`)

Types in `edots_core::model`: `Task`, `TaskStatus` (working, waiting_you, waiting_run, done, failed, stopped),
`Step`, `StepKind`, `RunRecord`, `Approval`, `Rule`, `AgentProfile`, `Tier` (tiny, fast, smart, strong), `Priority`,
`ProviderSwitch`, `LlmCall`, `Note`, `Turn`, `TaskPage`. JSON field names are the Rust field names (snake_case);
enums are snake_case strings. The `Store` trait (`MemStore`, `WorkerStore`) is the only way to read and write them.

## Worker routes (D1, `worker/edots.js`)

All under `/api/edots/`, bearer `DASHBOARD_TOKEN` (the same token the Python agent uses), tables `edots_*` of
`services/app_api/migrations/0016_edots.sql`:

| Route | Does |
|---|---|
| `POST tasks`, `PUT tasks/<id>`, `GET tasks/<id>`, `GET tasks?status=&limit=` | Task rows; `GET tasks/<id>` is the task page (`TaskPage`) |
| `POST steps` | One step |
| `PUT runs/<id>` | A runner started for a task |
| `PUT approvals/<id>`, `GET approvals?status=` | Approvals tied to tasks (the card itself is the existing `/api/approval`) |
| `GET rules` | The owner's standing rules |
| `GET profiles`, `PUT profiles/<name>`, `DELETE profiles/<name>` | Agent profiles the owner added or edited; `PUT` with `revision` saves only over that revision (0: none saved), 409 with the current one otherwise; the row also keeps the app's `approval_rules`, `daily_runs` and `revision` |
| `GET priority/<tier>`, `PUT priority/<tier>`, `DELETE priority/<tier>` | The owner's provider order; `PUT` sends the revision it read, 409 with the current revision when it changed |
| `POST calls`, `GET spent` | Model call log; today's spend (US$, IST day) |
| `POST quota` | `{key, limit}` → `{ok}`: takes one unit of a daily counter |
| `GET recipes`, `PUT recipes/<name>`, `DELETE recipes/<name>` | Saved recipes (name, about, steps of tool calls) |
| `POST mcp/verify` | `{hash}` → `{client, scopes}` for an MCP token (429 past the client's daily cap, 200 calls) |
| `POST mcp/tokens`, `GET mcp/tokens`, `POST mcp/revoke` | Make an MCP client token (shown once, kept as its hash), list clients, revoke a client's tokens |

The app (Flutter) reads the same data through the app API (`services/app_api`), which checks the user's role and
calls these routes with the worker's service binding.
