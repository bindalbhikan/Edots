# eDots architecture (as built)

The plan is [plan.md](plan.md); this page is what the code does and where it lives. Status per phase:
[status.md](status.md).

## Where the code lives

eDots is its own Cargo workspace, `edots/`, next to `rust/` (the workings). It is kept apart on purpose:

- The runners stay in `rust/` and are started the way every working starts, as a GitHub Actions run of an action in
  `agent.toml` [actions]. eDots never links the runner code, so its build stays small (no Polars) and the two
  workspaces never fight over one `Cargo.lock`.
- eDots shares nothing with RAVAN.

| Crate | What it holds |
|---|---|
| `edots-core` | Types (task, step, approval, rule, agent profile, model call), the `Store` trait with an in-memory store (tests, `--offline`) and the worker store (D1 through the Telegram worker's `/api/edots/*` routes), settings from `agent.toml` [edots] |
| `edots-router` | The AI router: providers, the owner's priority per tier, key rotation, fallbacks, circuit breaker, budgets, the call log |
| `edots-tools` | The tool registry (JSON schema from each tool's Rust type) and the tools: runners, files, knowledge search, web, memory, approvals |
| `edots-agent` | The coordinator, sub-agents defined as data, the task loop and the self-check |
| `edots-mcp` | eDots' MCP server (`rmcp`), bearer token per client with scopes |
| `edots-docsearch` | `docs_search`: tantivy keyword search over the portal docs (feature `tantivy`); [tools.md](tools.md) |
| `edots-webread` | `web_read`: one public page's readable text, with the address and refusal rules of [tools.md](tools.md) |
| `edots-websearch` | `web_search`: SearXNG, then Brave Search API; refuses queries with customer data ([tools.md](tools.md)) |
| `edots/scrape/` | The Scrapling job for public pages (Python, `edots-scrape.yml`), stops on a refusal or CAPTCHA ([tools.md](tools.md)) |
| `edots-gmail` | `gmail_search`, `gmail_read`, `gmail_draft` on the owner's Gmail (coordinator only); a draft is saved, never sent ([tools.md](tools.md)) |
| `edots-browser` | `browser_read`: a JavaScript page read in headless Chrome, read-only, empty profile and environment ([tools.md](tools.md)) |
| `edots-cli` | The `edots` binary: `ask` (one message, as a GitHub Actions run), `serve` (axum API + MCP), `agents`, `check` |

## How one message runs

```
Telegram / app ──> worker (bindal-telegram-bot) ──> GitHub Actions: edots-chat.yml ──> edots ask
                     │  D1 ultron (agent_task, agent_step ...)  <── /api/edots/* ──┘      │
                     │                                                                    ├─ coordinator: plan
                     │                                                                    ├─ sub-agents (≤4 at once)
                     │                                                                    │    └─ tools ─> start_runner ─> agent.toml action
                     │                                                                    ├─ self-check (numbers from tools only)
                     └─ /api/approval (Approve / Reject card) <── propose ────────────────┘    └─ answer
```

1. **Understand.** A known command skips the model. Otherwise the coordinator reads the message, the last turns and
   the owner's rules.
2. **Open a task** (`agent_task`), then **plan** (the first step), **delegate** to sub-agents (a stand-alone brief
   each), let them **work** (every tool call is an `agent_step`), take their **reports**, **check** and **answer**.
3. A step that changes anything outside eDots goes through `propose`, which calls the worker's existing
   `/api/approval` (Approve / Reject card, one use, 24 hours) and records the approval on the task. Only the owner's
   tap starts it.

## Sub-agents are data

The 7 built-in sub-agents (AJIO, Myntra, Flipkart, Reports, Stock, Runs, Analyst) are defaults in `agent.toml`
[edots.agents.*]. New agents and edits are rows of `agent_profile` in D1, read at the start of every task. Fixed
limits, whatever a profile says: one level deep, at most 4 sub-agents at once per task and 8 in total, a step cap
and a token cap per sub-agent; a sub-agent cannot write memory, message the owner or approve.

## AI router

Default order (edots-core `DEFAULT_PRIORITY`, owner 21 Dec 2026): OpenRouter, Cloudflare Workers AI, Groq, NVIDIA,
then any paid provider with a key, Gemini last, and the local llama.cpp server for the tiny tier. The owner's order per tier is a row of
`agent_ai_priority` (revision checked on save; older ones in `agent_ai_priority_history`). A provider without a key
is skipped. On 429 / 402 the next key, then the next provider; 401 / 403 marks the key refused; 5xx or timeout one
retry then the next provider; three failures in 5 minutes rest the provider for 10 minutes; a daily budget drops to
free providers only. Every call is a row of `agent_llm_call`.

## D1 tables (migration `0016_edots.sql`)

`edots_task`, `edots_step`, `edots_run`, `edots_approval`, `edots_rule`, `edots_quota`, `edots_profile`,
`edots_ai_priority`, `edots_ai_priority_history`, `edots_llm_call`, `edots_mcp_token`, `edots_recipe`,
`edots_reminder` (prefixed `edots_` because D1 already has an `agent_approval` table). The existing `agent_note`, `agent_turn`, `agent_setting` and `agent_control_event` stay as they are.

## Switches

| Switch | Where | Values |
|---|---|---|
| `EDOTS_MODE` | worker var and repo variable | `off` (default), `shadow` (eDots answers next to the Python agent; only the Python agent replies), `live` (eDots replies) |
| `EDOTS_APP_MODE` | worker var | The same values for the app chat alone; unset = `EDOTS_MODE` (`shadow` since 21 Dec 2026, while Telegram is `live`) |
| MCP token hashes | D1 `edots_mcp_token` | One per MCP client, with scopes; revocable |
| `daily_budget_usd` | agent.toml [edots.limits] | 0 (default): paid providers are never used; above 0 they are, until the day's spend reaches it |
| Known commands | agent.toml [[edots.commands]] | Words that go straight to an action, no model |

Production is not touched while `EDOTS_MODE` is `off` or `shadow`.

## Workflows

| Workflow | What |
|---|---|
| `edots.yml` | fmt, clippy, tests on every change to `edots/` |
| `edots-release.yml` | Builds `edots` (every feature) on a push to main, kept as the run's artifact `edots-linux` |
| `edots-chat.yml` | One message: downloads the newest `edots` and runs `edots ask --mode shadow|live`; only the task id and status reach the public log |

## Trying it on a PC

```
cd edots
cargo run --bin edots -- agents          # the sub-agents in use
GROQ_API_KEY=... cargo run --bin edots -- ask --text "which reports can you make?"   # offline: memory only, acts on nothing
cargo run --bin edots -- check           # providers with a key, whether the worker answers
```

`--mode shadow` and `--mode live` need `DASHBOARD_URL` and `DASHBOARD_TOKEN` (as the Python agent);
`edots serve` needs `EDOTS_API_TOKEN` (at least 24 characters).

## MCP server (`edots-mcp`)

`edots serve` serves the eDots MCP server at `/mcp` (rmcp, Streamable HTTP, JSON answers). A caller sends
`Authorization: Bearer <token>`; the token's SHA-256 is checked in D1 (`edots_mcp_token`) for its client name and
scopes, at most 200 calls a client a day.

| Tool | Scope |
|---|---|
| `list_actions`, `run_status`, `task_status`, `list_approvals` | read |
| `run_report` (an `auto` action) | run_auto |
| `propose_action` (the owner's Approve card; "(asked by <client>)" on it) | propose |
| `create_task` (a job for the coordinator) | task |

Make a token: `edots mcp-token --client ravan --scopes read,run_auto` (shown once); revoke:
`edots mcp-token --client ravan --revoke`. `EDOTS_OWNER_CHAT` is the chat approval cards and MCP tasks go to;
`EDOTS_MCP_HOSTS` the host names the server is reached at (loopback is always allowed). Until the core is hosted,
the MCP server runs where `edots serve` runs (the laptop, for example).

## App chat and Stop

- **App chat** (worker `/api/app/chat`) follows `EDOTS_APP_MODE`, else `EDOTS_MODE`, like Telegram. Shadow: the Python agent answers and
  `edots-chat.yml` runs next to it with chat `app:<user>:<request>` (eDots saves its task, sends nothing). Live:
  the request is saved as running and only eDots runs; `LiveOps` saves the answer with
  `PUT /api/app/chat/job/<request>` (files first, `PUT .../file`), or a failed answer when eDots errors. One
  conversation per person (`app:<user>`).
- **Stop** (app API `POST /api/edots/tasks/<id>/stop`) sets the task `stopped` on the board. eDots reads it before
  every model step of every agent and while `wait_run` waits; the agents stop, `cancel_runs` cancels the GitHub
  runs the task started and still has going, and the task ends `stopped`.

## Approvals tied to tasks

`propose` saves the approval on its task (`edots_approval`); the owner's Approve / Reject tap in Telegram or the app
(`resolveApproval` in `worker/agent.js`) sets it to approved or rejected, so the task page shows the decision.
