# eDots status

What is built, per phase of [plan.md](plan.md). Updated with every change.

| Phase | What | Status |
|---|---|---|
| 0 | Plan, tech stack and architecture docs in the repo | Done (20 Dec 2026) |
| 1 | Agent core (coordinator, task loop, self-check), AI router, task board (D1), Telegram, files | In progress: workspace, task board types and store, AI router (9 providers, owner order, fallbacks, budget), tools (runners, approvals, files, knowledge, memory) built and tested; D1 migration `0016_edots.sql` and the worker's `/api/edots/*` routes (`worker/edots.js`, tests in `services/app_api/test/edots.test.ts`) written |
| 2 | Sub-agents as data, API registry and recipes, docs search, web search and reader, Scrapling job, DuckDB analyst | In progress: `docs_search`, `web_read`, `web_search` and the Scrapling job (`edots-scrape.yml`) built ([tools.md](tools.md)) |
| 3 | Approvals tied to tasks, browser, Gmail, eDots MCP server | Not started |
| 4 | Flutter app screens: chat, tasks, task page, approvals, AI priority, agents | Screens built on a sample (mock) client; app API contract in [app-api.md](app-api.md); live once the app API routes exist (`--dart-define=EDOTS_API=live`) |

## Needs the owner

- Apply D1 migration `0016_edots.sql` to the `ultron` database and deploy the Telegram worker, so the `/api/edots/*` routes go live.
