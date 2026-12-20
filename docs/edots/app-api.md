# eDots app API (contract for the Flutter screens)

The ULTRON app's eDots screens (phase 4) talk to these routes. They sit on the app API base (`ultron-app-api`,
the same base and the same `Authorization: Bearer <app session token>` as every other app route) under
`/api/edots/`. The app API checks the user's permissions and forwards to the eDots core (the axum API in
`edots-cli serve`) or, until the core is hosted, to the Telegram worker's D1-backed `/api/edots/*` routes.

The Rust core thread owns the server side. If a route here and the core's own routes differ, the core wins and
this page and `apps/ultron_app/lib/src/edots/http_client.dart` are updated to match.

Until the routes exist, the app runs on an in-memory mock client
(`apps/ultron_app/lib/src/edots/mock_client.dart`). Build with `--dart-define=EDOTS_API=live` to use the real routes.

## Conventions

- The app API forwards to the worker routes of [interfaces.md](interfaces.md) (`/api/edots/tasks`, `approvals`,
  `profiles`, `priority/<tier>`) with the service binding, and passes the core's JSON through unchanged where it can:
  field names are the Rust field names of `edots_core::model` (`Task`, `Step`, `RunRecord`, `Approval`,
  `AgentProfile`, `Priority`). The objects below show the fields the app reads; it also accepts the alternatives noted.
- JSON in and out, `snake_case` keys. Times are Unix seconds (the core's `i64`); ISO 8601 strings are accepted too.
- Errors: a non-2xx status with `{"error": "<plain sentence for the user>"}`.
- `409` with `{"error": ..., "revision": <current>}` when a write carries a stale `revision`.
- Permissions (existing app roles): chat, tasks and steps need `agent.chat`; approval decisions need
  `approvals.decide`; AI priority and agent profile writes need `agent.manage`. Reads of AI priority and agents
  need `agent.chat`.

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

// Provider (AI router catalogue; built by the app API from agent.toml and the key table, no key values)
{"id": "groq", "name": "Groq", "free": true, "has_key": true, "resting_until": "..." | null}

// AgentProfile (core AgentProfile: "name" is its key, so "id" defaults to "name"; "approval_rules", "daily_runs"
// and "revision" are app extras the core should add to the profile row)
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
| `GET /api/edots/ai-priority` | | `{"providers": [Provider], "tiers": {"fast": [{"name": "groq", "on": true}, ...], "smart": [...], "strong": [...], "tiny": [...]}, "revision": 4}` (a tier may also be a plain list of ids) |
| `PUT /api/edots/ai-priority` | `{"tier": "fast", "providers": [{"name": "gemini", "on": true}, ...], "revision": 4}` (the core's `Priority`; forwarded to `PUT priority/<tier>`) | the same shape as `GET`, with the new revision; `409` with the current revision when it changed |
| `GET /api/edots/agents` | | `{"agents": [AgentProfile], "tools": [Tool], "portals": ["ajio", "myntra", "flipkart"], "actions": ["ajio-tat", ...]}` |
| `POST /api/edots/agents` | AgentProfile without `id`, `builtin`, `revision` | `201 {"agent": AgentProfile}` |
| `PUT /api/edots/agents/{id}` | AgentProfile with `revision` | `{"agent": AgentProfile}` |
| `DELETE /api/edots/agents/{id}` | | `{"deleted": true}`; built-in agents can only be switched off, not deleted (`400`) |
| `POST /api/edots/agents/{id}/test` | `{"question": "..."}` | `{"answer": "...", "steps": [Step]}`; read-only, no runner or outward step |

`revision` in `GET /api/edots/ai-priority` is one number for the whole answer; the core keeps one per tier, so the
app API can send the tier's own revision instead as long as `PUT` checks the same one.

The default provider order, for a fresh install, is Groq, Gemini, OpenRouter, Cloudflare Workers AI
(`agent.toml` [edots.model] `priority`). The owner's order replaces it per tier.
