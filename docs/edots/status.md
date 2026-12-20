# eDots status

What is built, per phase of [plan.md](plan.md). Updated with every change.

| Phase | What | Status |
|---|---|---|
| 0 | Plan, tech stack and architecture docs in the repo | Done (20 Dec 2026) |
| 1 | Agent core (coordinator, task loop, self-check), AI router, task board (D1), Telegram, files | Built (20 Dec 2026): coordinator + 7 sub-agents as data (`edots-agent`, golden tests), AI router (9 providers, owner order, fallbacks, budget), tools (runners, approvals, files, knowledge, memory), D1 migration `0016_edots.sql` + worker `/api/edots/*`, the `edots` binary (`ask`, `serve`, `agents`, `check`), Telegram replies in live mode, `edots-chat.yml` and `edots-release.yml`, the worker switch `EDOTS_MODE` (off / shadow / live). Off until the owner deploys and switches it |
| 2 | Sub-agents as data, API registry and recipes, docs search, web search and reader, Scrapling job, DuckDB analyst | In progress: `docs_search`, `web_read`, `web_search` and the Scrapling job (`edots-scrape.yml`) built ([tools.md](tools.md)) |
| 3 | Approvals tied to tasks, browser, Gmail, eDots MCP server | Not started |
| 4 | Flutter app screens: chat, tasks, task page, approvals, AI priority, agents | Screens built; the app API serves `/api/edots/*` ([app-api.md](app-api.md), `services/app_api/src/edots.ts`) over the worker's eDots, app chat and approval routes. The app uses the live client by default once the app API and the Telegram worker are deployed (the sample client only with `--dart-define=EDOTS_API=mock`). Not served yet: the agent test (needs the hosted core); app chat is still answered by the Python agent until it is routed to eDots |

## Needs the owner

1. Run the Cloudflare deploy workflow (all): it applies D1 migration `0016_edots.sql` and deploys the Telegram worker
   with the `/api/edots/*` routes. Nothing changes for the Python agent (`EDOTS_MODE = "off"`).
2. Optional, free: add `OPENROUTER_API_KEY` as a GitHub secret (Groq and Gemini keys are already used by the Python
   agent).
3. To start the shadow week: set `EDOTS_MODE = "shadow"` in `worker/wrangler.toml` (or the worker's settings) and
   deploy the worker. eDots then answers every message next to the Python agent and only saves its task; the
   Python agent still replies.
