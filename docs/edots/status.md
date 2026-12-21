# eDots status

What is built, per phase of [plan.md](plan.md). Updated with every change.

| Phase | What | Status |
|---|---|---|
| 0 | Plan, tech stack and architecture docs in the repo | Done (20 Dec 2026) |
| 1 | Agent core (coordinator, task loop, self-check), AI router, task board (D1), Telegram, files | Built (20 Dec 2026): coordinator + 7 sub-agents as data (`edots-agent`, golden tests), AI router (9 providers, owner order, fallbacks, budget), tools (runners, approvals, files, knowledge, memory), D1 migration `0016_edots.sql` + worker `/api/edots/*`, the `edots` binary (`ask`, `serve`, `agents`, `check`), Telegram replies in live mode, `edots-chat.yml` and `edots-release.yml`, the worker switch `EDOTS_MODE` (off / shadow / live). Off until the owner deploys and switches it |
| 2 | Sub-agents as data, API registry and recipes, docs search, web search and reader, Scrapling job, DuckDB analyst | In progress: `docs_search`, `web_read`, `web_search`, the Scrapling job (`edots-scrape.yml`, eDots's own `scrape` action), the API registry (`api_search`, `edots-registry`) and `run_query` (DuckDB, `edots-analyst`) built; recipes (`save_recipe`, `list_recipes`, `run_recipe`; worker `/api/edots/recipes`, live after the next worker deploy) built; `portal_call` (`edots-ops portal-call`, live mode only) built; `read_file` reads PDF text. Phase 2 done |
| 3 | Approvals tied to tasks, browser, Gmail, eDots MCP server | Built (20 Dec 2026): eDots MCP server (`edots-mcp`, `/mcp` in `edots serve`, tokens with scopes and a daily cap), approvals tied to tasks, Gmail (`gmail_search`, `gmail_read`, `gmail_draft`; drafts only, never sends; needs the owner's Gmail token), read-only browser (`browser_read`, headless Chrome on the runner) |
| 4 | Flutter app screens: chat, tasks, task page, approvals, AI priority, agents | Screens built; the app API serves `/api/edots/*` ([app-api.md](app-api.md), `services/app_api/src/edots.ts`) over the worker's eDots, app chat and approval routes. The app uses the live client by default once the app API and the Telegram worker are deployed (the sample client only with `--dart-define=EDOTS_API=mock`). Not served yet: the agent test (needs the hosted core); app chat goes through eDots behind the same `EDOTS_MODE` switch as Telegram (shadow: eDots runs next to the Python agent, which answers; live: eDots answers the app request itself); Stop cancels the work (agents stop at their next step, started runs are cancelled) |

## Live state

- 20 Dec 2026, 17:03 UTC: deployed (owner said deploy): D1 migration 0016, the Telegram worker and the app API; the
  worker ran `EDOTS_MODE = "live"` on 21 Dec 2026 from 7:57 to about 9:00 PM IST (owner's yes), then back to
  `"shadow"`: live it answered "Nov-26 portal wise GMV" with unit counts called GMV and wrong columns (Flipkart's
  cancels, SJIT as Snapdeal), and its answers, minutes late, read as answers to the next question. While live: eDots answers Telegram messages, and the Python
  agent answers when an eDots run fails or its task ends failed (nothing is sent then); the app chat stays
  `EDOTS_APP_MODE = "shadow"`. First live answer (21 Dec): a free model answered the reports agent with an empty
  text, so the task failed; now an empty answer is asked again of another provider, and Gemini gets a thought
  signature on tool calls other providers made (its 400 "missing a thought_signature"). The second live answer
  stopped on the reports agent's 200 model calls a day, all used by the day's shadow tests: shadow runs now count
  under `shadow:agent:<name>` in `edots_quota`, and the Answer step runs with pipefail so a failed task really
  starts the Python agent. Each live answer replies to the owner's own message (`reply_to` -> `EDOTS_REPLY_TO`),
  since answers take minutes and can arrive after the next question (owner, 21 Dec: "kuch puch raha hu o kya jawab
  de raha he"). Default model order since 21 Dec (owner): OpenRouter, Workers AI, Groq, NVIDIA, Gemini last. Before that it ran shadow:
  eDots answered each Telegram message in `edots-chat.yml` next to the Python
  agent and only saves its task; the Python agent still replies.
- A shadow run never uses Gemini or Workers AI (`EDOTS_SHADOW_SKIP`, default `google,cloudflare`): those are the free
  models the Python agent answers with, and a second agent must not use up their daily quota. So shadow runs need
  a Groq or OpenRouter key.

## Production readiness (21 Dec 2026, morning)

- Checked: CI and the release build green; D1 migrations 0016 and 0018 applied; worker in `EDOTS_MODE = "shadow"`;
  approvals guard (only `auto` actions start, everything else is a card); Stop cancels the work.
- Found and fixed: NVIDIA retired `openai/gpt-oss-120b` (HTTP 410 since 3 Sep 2026), so every shadow run failed
  (Gemini and Workers AI are kept for the Python agent in shadow). NVIDIA now uses
  `nvidia/nemotron-3.5-super-vl-120b-a12b` (`google/gemma-4-31b-it` for tiny); Google's smart tier uses Flash (Pro
  answers 429 at once on a free key); the planner's, answer's and check's model calls are counted on the task.
- Report results: the test answers had no numbers because eDots could not open the files the workings save in
  Drive. `drive_files` / `drive_read` (`edots-drive`) read them now, and `portal_logins` the last login check.
  Retest in shadow (21 Dec, NVIDIA only): the login answer matched the saved check; the portal-wise sale of 19 Dec
  matched PORTAL SALE REPORT.xlsx for every channel it named, but it left out FBF and SJIT. NVIDIA's free model
  takes up to 100 s on a long report; a second free key (OpenRouter) gives shadow runs another model.
- Live safety net: when `edots-chat.yml` fails in live mode on a Telegram message (no binary, a crash, a 12-minute
  step timeout), it starts `agent-chat.yml` so the Python agent answers. An app request gets eDots's own "could not
  answer" instead.
- Way back from live: set `EDOTS_MODE = "shadow"` (or `"off"`) in `worker/wrangler.toml` and run Cloudflare deploy
  with targets `worker` (a few minutes). The Python agent answers again from the next message.
- Model names: agent.toml `[edots.models]` (`nvidia = { fast = "...", smart = "..." }`) changes a provider's model
  without a new build, for the next retirement.

## Retest with the Groq and OpenRouter keys (21 Dec 2026, evening)

- Groq answers the short steps (plans, about 1 second); its 8,000-token limit keeps it off report-sized steps.
- OpenRouter's single free models were retired (404), so it goes through the `openrouter/free` router: steps of
  11,000-17,000 tokens take about 15-35 seconds, a few run to the 120-second limit and fall to the next provider.
- Fixed on the way: drive_read `find` and `sheet`, every value named by its column, formula cells (NET, Total rows,
  MONTHLY SUMMARY) worked out, the self-check no longer drops checked figures, quoted numbers and Drive paths accepted.
- Answers (shadow, checked against PORTAL SALE REPORT.xlsx): 20 Dec sale Myntra 245, AJIO 89, Flipkart 204, Amazon 2,
  Meesho 40, Nykaa 18, COCOBLU 0 (right; FBF and SJIT not named in the answer); December Myntra gross 5,342,
  return 761, cancel 729 (right); logins right.
- Speed in shadow: 4-9 minutes a report question, 2-5 minutes for logins. Shadow skips Gemini and Workers AI to save
  the Python agent's quota; live uses them too.

## Needs the owner

- Done 21 Dec 2026: `GROQ_API_KEY` and `OPENROUTER_API_KEY` are GitHub secrets (no Cloudflare secret is needed: the router calls both from the Actions job).
  Without one of them the shadow runs have no model and every shadow task ends failed (the Python agent is not
  affected). Optional: `BRAVE_SEARCH_API_KEY` as a web search fallback.
- For Gmail: a refresh token of the owner's Google account with the `gmail.readonly` and `gmail.compose` scopes, as
  the GitHub secret `EDOTS_GMAIL_REFRESH_TOKEN` (with the existing `GOOGLE_OAUTH_CLIENT_ID` /
  `GOOGLE_OAUTH_CLIENT_SECRET`). Without it the Gmail tools answer "not connected".
- 21 Dec 2026: Telegram live for an hour, then back to shadow (wrong GMV answer). After the fixes (c787696, 4cc0667) shadow answered right: Nov-26 GMV in rupees from NOVEMBER 2026 BUSINESS REPORT.xlsx (EXIM left out), 20 Dec sale with FBF and SJIT (765 total); 9-10 minutes each. Live again is the owner's call. Open: run_query cannot load DuckDB's excel extension on the runner.
- Speed (21 Dec, Nov-26 GMV in shadow, 10.5 min): about 5 of them went to slow free-model calls that gave no answer (90-120 s each, and a timeout was tried again). Now a call has 60 s, a timeout is not retried, and one slow failure rests that provider for 10 minutes, so the rest of the task goes to the next provider; a resting provider is still tried last when every other one has failed. Shadow retest (33f7a4c): Nov-26 GMV right in 5.8 min (Myntra 51,86,728 with EXIM, sums flagged as not checked), 20 Dec sale failed in 4 min (OpenRouter and NVIDIA both timed out; shadow has no Gemini or Workers AI). Not built yet: an always-on eDots host and precomputed report numbers. GitHub's start took under 30 s.
