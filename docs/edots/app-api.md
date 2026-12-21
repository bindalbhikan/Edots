# eDots app API (contract for the Flutter screens)

The eDots app's eDots screens (phase 4) talk to these routes. They sit on the app API base (`ultron-app-api`,
the same base and the same `Authorization: Bearer <app session token>` as every other app route) under
`/api/edots/`. The app API (`services/app_api/src/edots.ts`) checks the user's permissions and forwards, through the
`OPS` service binding with the worker's token, to the Telegram worker's D1-backed `/api/edots/*` routes
([interfaces.md](interfaces.md), `worker/edots.js`) and to its private app chat and approval routes
(`worker/agent.js` `/api/app/chat`, `/api/app/chat/history`, `/api/app/decide`). Once the eDots core is hosted
(`edots-cli serve`), routes that need it move there.

The Rust core thread owns the server side. If a route here and the core's own routes differ, the core wins and
this page, `services/app_api/src/edots.ts` and `apps/edots_app/lib/src/edots/http_client.dart` are updated to match.

The app uses the real routes by default. The in-memory sample client
(`apps/edots_app/lib/src/edots/mock_client.dart`) is used only when the app is built with
`--dart-define=EDOTS_API=mock` (for working on the screens without a server). Tests: `services/app_api/test/edots_app.test.ts`
(the app API against the worker's real eDots routes on a local D1).

## Conventions

- The app API forwards to the worker routes of [interfaces.md](interfaces.md) (`/api/edots/tasks`, `approvals`,
  `profiles`, `priority/<tier>`) with the service binding, and passes the core's JSON through unchanged where it can:
  field names are the Rust field names of `edots_core::model` (`Task`, `Step`, `RunRecord`, `Approval`,
  `AgentProfile`, `Priority`). The objects below show the fields the app reads; it also accepts the alternatives noted.
- JSON in and out, `snake_case` keys. Times are Unix seconds (the core's `i64`); ISO 8601 strings are accepted too.
- Errors: a non-2xx status with `{"error": "<plain sentence for the user>"}`.
- `409` with `{"error": ..., "revision": <current>}` when a write carries a stale `revision`.
- Permissions (app roles; `edots.read` and `edots.manage` are accepted next to the older ones):
  - chat (`GET`/`POST /api/edots/chat`): `agent.chat` (the private app chat allows nothing else);
  - tasks, task page: `agent.chat`, `edots.read` or `edots.manage`; stopping a task: `agent.chat` or `edots.manage`;
  - approvals list: `agent.chat`, `edots.read`, `edots.manage`, `approvals.read` or `approvals.decide`;
    a decision: `approvals.decide` (the worker checks the role again);
  - reads of AI priority and agents: `agent.chat`, `edots.read`, `edots.manage` or `agent.manage`;
  - AI priority and agent profile writes, agent test: `agent.manage` or `edots.manage`.
- The worker's Telegram chat id (`chat` on a task) is not passed to the app.

## Objects

```jsonc
// Message
{"id": "m_1", "role": "user" | "edots", "text": "...", "at": "2026-12-20T15:00:00Z",
 "task_id": "t_1" | null, "approval_ids": ["a_1"]}

// Task (core Task; "agents" is an app extra the app API may add from the steps)
{"id": "t_1", "title": "Nov P&L by portal", "source": "app" | "telegram" | "schedule" | "mcp" | "cli",
 "status": "working" | "waiting_you" | "waiting_run" | "done" | "failed" | "stopped",
 "created": 1766200000, "updated": 1766200600, "result": "" , "tokens": 1234, "cost_usd": 0.002,
 "agents": ["reports", "analyst"]}

// Step (core Step; no id needed)
{"task_id": "t_1", "agent": "coordinator", "kind": "plan" | "thought" | "tool_call" | "report" | "check" | "answer" | "error",
 "text": "...", "at": 1766200100}

// Run (core RunRecord; "workflow" falls back to "action"; "files" is an app extra)
{"id": "r_1", "task_id": "t_1", "action": "business-report", "workflow": "business-report.yml",
 "status": "queued" | "running" | "success" | "failure", "github_run_id": 123 | null,
 "started": 1766200100, "finished": null, "files": ["P&L.xlsx"]}

// Approval (an outward step waiting for the owner)
{"id": "a_1", "task_id": "t_1", "action": "ajio-pickup-tickets", "summary": "Raise 12 AJIO pickup tickets",
 "inputs": {"orders": "12"}, "status": "pending" | "approved" | "rejected" | "expired",
 "expires": "...", "decided_by": "Bhikan" | null}

// Provider (AI router catalogue; built by the app API from the router's provider list and the key table, no key values)
{"id": "groq", "name": "Groq", "free": true, "has_key": true, "resting_until": "..." | null}

// AgentProfile (core AgentProfile: "name" is its key, so "id" is "name"; "approval_rules", "daily_runs"
// and "revision" are app extras kept in the worker's profile row; the core does not act on them yet)
{"name": "ajio", "role": "TAT, SPF claims, pickup tickets ...", "builtin": true, "enabled": true,
 "tools": ["start_runner", "run_log"], "actions": ["ajio-tat"], "portals": ["ajio"],
 "tier": "tiny" | "fast" | "smart" | "strong", "daily_calls": 200,
 "approval_rules": "Raising tickets needs my yes", "daily_runs": 20, "revision": 3}

// Tool (catalogue entry for the New agent screen)
{"id": "portal_call", "name": "Portal call", "description": "...", "outward": false}
```

## Routes

| Method and path | Body | Answer |
|---|---|---|
| `GET /api/edots/chat?after=<message id>` | | `{"messages": [Message], "approvals": [Approval]}` (approvals referenced by the messages) |
| `POST /api/edots/chat` | `{"text": "...", "task_id": "t_1" \| null}` | `202 {"message": Message, "task": Task \| null}`; eDots' answer arrives on the next `GET` |
| `GET /api/edots/tasks?status=<optional>` | | `{"tasks": [Task]}`, newest updated first |
| `GET /api/edots/tasks/{id}` | | `{"task": Task, "steps": [Step], "runs": [Run], "approvals": [Approval]}` |
| `POST /api/edots/tasks/{id}/stop` | | `{"task": Task}` |
| `GET /api/edots/approvals?status=pending` | | `{"approvals": [Approval]}` |
| `POST /api/edots/approvals/{id}` | `{"decision": "approve" \| "reject"}` | `{"approval": Approval}`; `410` when expired or already used |
| `GET /api/edots/ai-priority` | | `{"providers": [Provider], "tiers": {"fast": [{"name": "groq", "on": true}, ...], "smart": [...], "strong": [...], "tiny": [...]}, "revisions": {"fast": 1, "smart": 0, "strong": 0, "tiny": 0}, "revision": 1}` (a tier may also be a plain list of ids) |
| `PUT /api/edots/ai-priority` | `{"tier": "fast", "providers": [{"name": "google", "on": true}, ...], "revision": 1}` (the core's `Priority`, with the tier's own revision from `revisions`; forwarded to `PUT priority/<tier>`) | the same shape as `GET`, with the new revisions; `409` with the tier's current revision when it changed |
| `GET /api/edots/agents` | | `{"agents": [AgentProfile], "tools": [Tool], "portals": ["ajio", "myntra", "flipkart"], "actions": ["ajio-tat", ...]}` |
| `POST /api/edots/agents` | AgentProfile without `id`, `builtin`, `revision` | `201 {"agent": AgentProfile}` |
| `PUT /api/edots/agents/{id}` | AgentProfile with `revision` | `{"agent": AgentProfile}` |
| `DELETE /api/edots/agents/{id}` | | `{"deleted": true}`; built-in agents can only be switched off, not deleted (`400`) |
| `POST /api/edots/agents/{id}/test` | `{"question": "..."}` | `{"answer": "...", "steps": [Step]}`; read-only, no runner or outward step. Not served yet: `501` until the eDots core is hosted |

## How the app API serves each route (20 Dec 2026)

- **Chat** is the private app chat: `POST` forwards `{userId, text}` to the worker's `/api/app/chat` and answers
  `202` with the user's message (id `<request id>:q`); `GET` reads `/api/app/chat/history` and turns each request
  into a `user` message and, once answered, an `edots` message (id `<request id>:a`, with the answer's `files` as an
  extra the screens do not show yet). A message's `task_id` and `approval_ids` are filled when eDots made a task for
  that request (task `chat` = `app:<user>:<request id>`) and its pending approvals. `after` returns the messages after that
  id (all when the id is unknown). The worker follows `EDOTS_MODE`: in shadow the Python agent (`agent-chat.yml`)
  answers and eDots's shadow task is not linked (its chat starts `edots-shadow:`); in live eDots answers and its task
  is linked. `task_id` in the `POST` body is
  accepted but not passed on (the app chat has no task thread yet).
- **Tasks**: `GET tasks` lists up to 100 (worker `GET tasks?status=&limit=100`); the task page adds `agents` (the
  sub-agents that wrote steps, without `coordinator`), `files: []` on each run and `decided_by: null` on each approval.
- **Stop** puts the task to `stopped` (worker `PUT tasks/<id>`) with a step "Stopped in the eDots app by <name>"
  and answers the task; a task that is not open is answered as it is. eDots reads the board before every model step
  and while it waits on a run: its agents stop there, it cancels the GitHub runs the task started, and the task ends
  `stopped` with "Stopped, as you asked."
- **Approvals**: the list is the worker's `GET approvals?status=`. A decision reuses the app's own approval flow
  (worker `/api/app/decide`, the same as Approvals in the app, which starts the run and tells the Telegram chat) and
  then marks the board's copy `approved` or `rejected` (or `expired` when the worker says so). `410` when it is not
  pending, past its `expires`, already decided or not a real approval card (a shadow id); `404` when it is not on the
  board. `decided_by` is the deciding user's name in the answer only (the board does not keep it).
- **AI priority**: `GET` reads the worker's `priority/<tier>` for each tier; a tier with none saved shows the core's
  default order (`edots-core` `default_priority`: `tiny` local first, `strong` only deepseek, openai, anthropic).
  Besides `revision` (the sum of the tiers' revisions, which changes whenever any tier changes) the answer has
  `revisions: {"fast": 1, "smart": 0, ...}`; `PUT` must carry the tier's own revision from `revisions`, the one the
  worker checks (`409` with `revision` = that tier's current one). At least one provider must stay on. Providers:
  openrouter, cloudflare, groq, nvidia, deepseek, openai, anthropic, local, google (the default order); `free` for groq, google,
  openrouter, cloudflare, nvidia and local. `has_key` is true when the app's key table (`api_key`) holds a key for it
  that was not refused, and always for cloudflare (Workers AI through the worker) and local (the laptop's
  llama-server), which need none; keys kept only as GitHub secrets (openrouter, deepseek) are not seen here, so
  they show `has_key: false`. `resting_until`: when every usable key of the provider is resting, the earliest end.
- **Agents**: `GET` lists the 7 built-in sub-agents (`edots-core` `builtin_agents`, copied in `src/edots.ts`; a test
  checks the names) with the owner's saved rows (worker `GET profiles`) on top, then the owner's own agents; `tools`
  is the sub-agent tool registry, `portals` ajio, myntra, flipkart, omsguru, `actions` the actions of `agent.toml`.
  `POST` makes the key from the name (lower case, other characters to `_`, 2 to 32 characters, starting with a
  letter), `409` when it is taken (a built-in name too), and saves it with revision 0. `PUT` saves over the
  revision that was read (`409` with the current one otherwise); a built-in agent can be edited (its row then
  holds the owner's settings) but not renamed (`400`, the name is the key). `DELETE` removes the owner's own agent
  (worker `DELETE profiles/<name>`); a built-in one answers `400`. Tools, actions and portals must come from the
  lists above.
- **Agent test** (`POST agents/{id}/test`) answers `501`: a read-only trial of one agent needs the eDots core's own
  API, which is not hosted yet.

The default provider order, for a fresh install, is Groq, Gemini (`google`), OpenRouter, Cloudflare Workers AI, then
NVIDIA, DeepSeek, OpenAI, Anthropic, local (`edots-core` `DEFAULT_PRIORITY`; `agent.toml` [edots.model] `priority`
can change it). The owner's order replaces it per tier.
