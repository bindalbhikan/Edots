# AGENTS.md — read first, every agent, every session

This repo (`bindalbhikan/Ultron`, **public**) is **eDots - Ecommerce Manager**: report bots ("workings")
for BINDAL EXPORTS on GitHub Actions, a Cloudflare Telegram worker + dashboard, and the eDots agent
(`src/edots/`, seller-neutral, sellable). Any coding agent (Claude Code, Gemini CLI, the "Agent - AI fix on failure (opens a PR)"
workflow, Codex, Cursor, …) follows this file. `CLAUDE.md` imports it.

<!-- AUTO:synced -->Last synced with the code: 2026-12-24.<!-- /AUTO:synced -->

> **Name (owner, 20-21 Dec 2026):** the system is **eDots - Ecommerce Manager** (it was called Ultron), and no Ultron
> name is left in the code: Python package `edots`, Rust workings `edots-ops`, app `com.bindal.edots`, variables
> `EDOTS_*`. The few outside names that still say ultron (the GitHub repo, the `ultron-app-api` worker, D1 and R2
> names, Drive folders) and the step that moves each are in `docs/RENAME-EDOTS.md`.

## Read next

1. `docs/CONTEXT.md` — the workings (generated table), Drive folders, rules, secrets.
2. `docs/ARCHITECTURE.md` — how it fits together + the checklist for a new working.
3. `docs/PORTALS.md` — every outside system, its API and limits.
4. `docs/bots/<bot>.md` — one page per working (the watcher feeds it to the model on a failure).
5. `docs/plan.md` — what is built and what is still open; `docs/SCALING.md` — the roadmap.
6. `docs/edots/` — **eDots**, the multi-agent harness (coordinator + sub-agents, AI router, task board, MCP server):
   its plan, tech stack, architecture and build status. Its code is the separate Cargo workspace `edots/`.
7. `docs/knowledge/` — **eDots' brain**: every portal API call seen (what it is for, read-only or
   changes something). Look here before saying a portal cannot give some data; the agent reads it
   with its `knowledge_search` / `knowledge_read` tools.

Keep PROJECT_CONTEXT.md current with the active task and verified state.

## TOKEN OPTIMIZATION RULES

1. Do not scan the entire repository unnecessarily.
2. Read only task-relevant files.
3. Prefer targeted edits over full file rewrites.
4. Keep responses concise.
5. Do not repeat existing code.
6. Avoid unnecessary tool calls and repeated file reads.
7. Maintain project context in PROJECT_CONTEXT.md.
8. Exclude irrelevant logs, build files and dependencies.
9. Use higher reasoning only for complex tasks.
10. Prioritize correctness and minimize token usage.

## Hard rules

- **English only** in everything written: code, comments, logs, docs, commits, PRs, Telegram texts.
- **Public repo**: never commit or print logins, cookies, tokens, customer data, Drive/chat ids.
  Bots run through `scripts/github/ci_run.sh` (encrypted output). `.env`, `service_account.json`,
  `myntra_session*.json` stay local (ignored). A run's files never go inside the source code: the output folder is
  the user's data folder (`%LOCALAPPDATA%\eDots\output` on Windows; `EDOTS_OUTPUT` overrides it, GitHub's runner
  uses the checkout's `output/` that `ci_run.sh` encrypts), `edots/core/paths.py`.
- **MasterSheet** = the owner's OMSGuru mapping tool same to same (`master_sheet/legacy.py`, owner 26 Nov 2026): a
  listing in OMSGuru's export stays in MASTER DATA, one not in it is kept and marked in REMARK: UNMAPPED (to be mapped), UNMANAGED
  (on OMSGuru's UnManaged tab) or INACTIVE (off on the portal); channels Disabled in OMSGuru get no new rows (3 Dec 2026); nothing else (no brand guessing). Change legacy.py only as the owner's tool changes; the owner's sheets keep their merged cells.
- **Data must never be wrong**: a failed or incomplete source is left out and named, never shown as 0.
- **Numbers that connect agree** (owner, 22 Nov 2026): when a report shows a figure another report also shows (the
  return analysis' sold / returned units and the business report's Delivered + Customer Return / Customer Return of
  the same order month and account, the dashboards, the yearly files), both come from the same order lines and are
  checked unit for unit before anything is published; a figure that differs is left out and named, never sent
  (`return_analysis/reconciled.check_against_business`). Rebuild reports from the saved PORTAL REPORTS, never from
  newly requested ones, so every report reads the same files.
- Daily Myntra return delivery workbook rows require that account's validated Orders report; a missing or
  stale Orders report leaves its existing rows unchanged, since cancellation/RTO classification needs it.
- **Drive folders by portal** (owner, 11 Dec 2026): a working of one portal keeps its files in that portal's folder,
  `AGENT WORK/<PORTAL>/<WORKING>` (`MYNTRA`, `FLIPKART`, `AJIO` ...; `agent_folder("MYNTRA", "MYNTRA ADS")`), never a new
  folder at the top of AGENT WORK. Only a working that spans portals (SPF CLAIMS, MASTER SHEET, BUSINESS REPORTING,
  STOCK UPDATE, AGENT LOGS ...) stays at the top.
- Seller specifics live in `agent.toml` and `src/edots/workings/`; `src/edots/` core never names Bindal.
- Free Cloudflare plan: at most **5 cron triggers** (`worker/wrangler.toml`); each `SCHEDULE` entry in
  `worker/src/worker.js` must use a time the triggers fire at.
- Flipkart calculator pricing uses the selected fulfilment profile’s national settlement. Mixed-listing settlement is a separate reference.
- Flipkart Final TP (bank settlement) updates run on request. Keep `fkprice` available in Telegram and outside the automatic schedule.
- Myntra: never bypass reCAPTCHA, never log out of the portal. AJIO SPF tickets / replies only Wed + Sat (India time, enforced in `ajio_spf/pipeline.run_mode`; the delivery disputes due go every day).
- **Browser**: Patchright only, opened through `edots.core.browser`; add no other browser or
  fallback. Use it only where no API gives the data. A CAPTCHA or bot check is reported, never solved.
- **Myntra buyer site (`www.myntra.com`)**: bots read it with Scrapy spiders only (`myntra_zero_td/spider.py`,
  `myntra_grouping/engine.py`), never a browser or another HTTP client. The one exception is the
  existing phone route (the eDots app's Agent mode), for when GitHub's runner gets 403.
- **Myntra SPF tickets**: never close one; a claim stays alive until the return is received or the SPF
  is paid (`docs/bots/myntra-spf.md`, disputes).
- Never merge to main by yourself from CI; propose a PR (`ci-fix.yml`). The one way in is the owner's own tap on the
  dashboard's Changes page (`change-live.yml`: the commit the owner looked at, every check passed); keep `change.live` /
  `change.undo` / `change.drop` / `rules.set` refused for the chat agent and extra chats (`own` in `worker/control.js`).
- **Best-in-class libraries, built for any seller's scale** (owner, 16 Nov 2026): eDots is sold to sellers
  far bigger than Bindal, so every library added or kept is the top choice for the job, not the familiar one.
  Tables: **Polars** only (pandas is out of the project since 22 Nov 2026: never add it back); Excel read with
  calamine (`pl.read_excel` through fastexcel, or python-calamine), written with xlsxwriter; no openpyxl in new code
  (owner, 22 Nov 2026: only the top libraries, built for big data and speed): a workbook that changes is read and
  written anew, not edited in place. No workaround either: the proper library way, from the root, even for small data.
  A switch never changes a number: the old and new code give the same output on the same input first.
  One page per library change, in order, with its status: `docs/libraries/` (run `python -m ruff check src tests run.py` before a commit).
  One exception (owner, 8 Dec 2026: "same to same"): the owner's Myntra calculator code runs as is in
  `workings/myntra_calc/v2/` with openpyxl; change it only as the owner's V2 tool changes (`docs/bots/myntra-calc.md`).
- **Centralise, do not copy**: a portal login comes from `workings/core/clients.py`, a retry from
  `edots/core/retry.py`, an AGENT WORK folder from `agent_folder()`, a new xlsx from `workings/core/xlsx.py`, any SKU / style / brand / design / portal id from the one SKU master (`AGENT WORK/MASTER SHEET/MasterSheet.xlsx`, read only through `workings/core/master_sheet.py`; the chat agent's `sku_lookup` / `master_sheet_query`; a working's own sheet may say which items to work on, never their SKU / brand: owner, 25 Nov 2026),
  a portal answer is checked in `workings/core/shapes.py`, ids / columns via `workings/core/tables.py`, the Myntra accounts from `portals/myntra.py` `SELLERS` / `ACCOUNTS` (a new account is added there only); what two workings both need goes into one shared place (`docs/CENTRALISE.md`).
- `netcap/` (raw browser captures) is local only: it holds cookies and customer data. Only names
  (paths, field names, meanings) go into `docs/knowledge/`, never values.

## Keep the docs up to date — part of every change, not a follow-up

The owner must never have to check the docs by hand. Every change you make includes its doc update
**in the same commit**:

| You changed | Update |
|---|---|
| a working's behaviour, inputs, outputs, sheet columns | its `docs/bots/<bot>.md` |
| a run time (the Drive reporting sheet rebuilds itself on push) | `worker/src/worker.js` `SCHEDULE` (+ `worker/wrangler.toml` triggers), `TASKS` / `WORK` in `src/edots/workings/work_schedule/pipeline.py`, the page's `**When**:` line, the `run.py` docstring |
| a new working | everything in the `docs/ARCHITECTURE.md` checklist (page, `run.py`, workflow, `agent-watch.yml` list, `TASKS`, `SCHEDULE`, dashboard tab) |
| a portal / API fact | `docs/PORTALS.md` (a working uses it) or `docs/knowledge/<portal>.md` (not used yet) |
| a new browser capture in `netcap/` | `python scripts/knowledge/learn_netcap.py`, then what the new calls are for in `docs/knowledge/<portal>.md` |
| a rule, Drive folder, secret name | the hand-written sections of `docs/CONTEXT.md` |
| built or dropped a planned item | the status tables of `docs/plan.md` |
| a fact every agent should know | this file |

Then run **`python scripts/docs/sync_docs.py`**: it rewrites the generated blocks
(`<!-- AUTO:… -->`) of `docs/CONTEXT.md` and this file from the code and lists the gaps below.
Do not edit inside those blocks by hand. Safety net: the **Docs sync** workflow
(`.github/workflows/docs-sync.yml`) runs it on every push to main and commits the result, so a
forgotten sync is caught within a minute; the hand-written parts are still yours to update.

## Gaps the sync found (fix them)

<!-- AUTO:gaps -->
- `dev-probe-myntra.yml` (Dev - Rust Myntra probe) belongs to no bot of `run.py`
- `edots-connector.yml` (Agent - eDots connector call) belongs to no bot of `run.py`
- `inv-retry.yml` (OMSGuru - Failed listing retry) belongs to no bot of `run.py`
- `phone-app.yml` (Dev - Phone app) belongs to no bot of `run.py`
- `dev-probe-myntra.yml` (Dev - Rust Myntra probe) has no Telegram command (`COMMANDS` in `worker/src/worker.js`)
- `edots-connector.yml` (Agent - eDots connector call) has no Telegram command (`COMMANDS` in `worker/src/worker.js`)
- `phone-app.yml` (Dev - Phone app) has no Telegram command (`COMMANDS` in `worker/src/worker.js`)
<!-- /AUTO:gaps -->

## Working on this machine (owner's Windows PC)

- **Serena**: activate the Drive checkout `G:\My Drive\BINDAL EXPORTS\AGENT\AGENT-ULTRON-BINDAL` (project `eDots`). Onboarding notes live in
  `.serena/memories/`; start with `core`. Commit shared config and reviewed memories; keep caches and
  `project.local.yml` ignored. Back up memories to Drive `AGENT-MEMORY/AGENT-ULTRON-BINDAL/serena/`
  after updating them. See `scripts/local/README.md` for the onboarding checks.

- The eDots app: `apps/edots_app/` (`docs/apps/edots-app.md`), live on the app API (`services/app_api`,
  username sign-in). The old Kotlin `android app/` was removed on 23 Nov 2026: SMS only and Agent mode live here.
  Owner rules (23 Nov 2026): a signed-in user stays signed in (session in the device key store, 30-day server
  sessions) and never sees the SMS only screen; SMS only is only for a phone with no one signed in, and opens by
  itself when it is on. SMS only and Agent mode keep running in the background (`KeepAlive.kt`).
- **One Worker calling another** (the app API -> the Telegram worker): a service binding (`OPS` in
  `services/app_api/wrangler.jsonc`), never its workers.dev URL: Cloudflare answers that fetch with its own 404
  (error 1042; the app showed "The operations service said 404", 23 Nov 2026).
- Daily OTP sheet (team sheet): the agent's rows show only the phone's user name in the name column, no
  `Agent ·` (owner, 23 Nov 2026); `services/sms_sheet/Code.gs` knows its rows by the note `eDots app` on that cell.
- App updates: docs/apps/app-updates.md. Never publish a manifest before upload completion or replace
  it with an older build. Android verifies size, digest, package and version before the system installer.
  R2 is enabled with Standard bucket ultron-app-releases. Owner rule (24 Nov): free allowance only.
  Keep app guards at 2 GB total storage reservations, 10,000 Class A / 100,000 Class B calls per UTC month.
  Counters are claimed in D1 before R2; stop at limits, no paid fallback. Never reset storage reservations
  blindly or expose public bucket URLs/custom domains. Full APK downloads must use HTTP 200;
  R2 full-object range metadata alone must not turn them into 206 responses. Cloudflare has no R2 billing cap; other account use
  is outside these app guards.
- **Dynamic workings** (owner, 25 Nov 2026: "root se fix", app and Telegram alike): the agent's own scripts run only
  through `run_adhoc` in `core/sandbox.py` (Docker, no network, no secrets, read-only data); never add a tool that
  runs model-written code any other way. Files reach a chat only through `send_file` / `core/attachments.py`, never
  as a GitHub artifact link (encrypted). Ad-hoc results stay out of reports, dashboard and Drive. A working worth
  keeping goes through the `codechange` action: a PR, never merged by CI. `docs/ARCHITECTURE.md` Dynamic workings.
- Approval decisions claim D1 before dispatch; ambiguous failures cannot dispatch again automatically.
  Phone jobs/results use independent D1 rows rather than a shared KV job slot.
- Dashboard (owner, 23 Dec 2026: "all changes from the dashboard", always live, one permanent link): `docs/apps/dashboard.md`.
  Never rename the worker `bindal-dashboard` or change its address. The page is `dashboard/web/`
  (React, built by the deploy, never in git), its server `dashboard/src/index.js` decides nothing: every request goes to the
  app API as the signed-in person. It has no secret of its own (its Telegram links are checked by `worker/link.js`), so a deploy
  alone makes it work; keep it so. No inline script or style (`web/public/_headers`), no raw HTML, unknown = a dash.
- **Portal logins** (owner, 23 Dec 2026: "direct from the dashboard"): `docs/apps/portal-logins.md`. A person signs in in their own
  browser (Connect on the dashboard + the eDots add-on); never a browser on GitHub, never a stored password, never a CAPTCHA
  answered. The state of a login comes only from the login check (D1 `portal_login`), "Connected" only after it used the login.
- App, dashboard and Telegram controls are central (owner, 24-25 Nov 2026): agent.toml generates worker/actions.json;
  The work-schedule job must receive DASHBOARD_URL and DASHBOARD_TOKEN for its shared history read.
  worker/control.js checks permissions and executes operations for both. Preview never starts or changes
  anything. Runtime schedules preserve revision history, which work-schedule reporting also reads.
- The run watcher uses Cloudflare Workers AI. App-requested daily sale summaries go to the requesting user's private app history.
- App chat stays private per user: app_chat_job in D1, agent-chat.yml dispatched with a request id only.
  It may use shared controls through that claimed job's current user permissions, never Telegram owner
  action tools or model-supplied identity/confirmation. Mutations require approval except permitted auto
  reports. App replies never go to Telegram. See docs/apps/shared-controls.md.
- Phone jobs share one reconnect/processing deadline: a stale heartbeat is polled within the existing
  wait budget, and work is queued only after the phone reconnects. Zero TD's retries share that original
  lookup budget too, so they cannot start another full wait past the workflow timeout. An offline phone
  never supplies zero data.

- The project lives on Google Drive at **`G:\My Drive\BINDAL EXPORTS\AGENT\AGENT-ULTRON-BINDAL`** (owner, 5 Dec
  2026: work there, not in `D:\ULTRON`). Drive puts `desktop.ini` files inside `.git`, which break Git refs: delete
  them before any git command (`find .git -name desktop.ini -delete`, or in PowerShell
  `Get-ChildItem .git -Recurse -Force -Filter desktop.ini | Remove-Item -Force`).
- **No PC is fixed** (owner, 22 Nov 2026): any PC may be the one in use, and any may be switched off for good,
  so nothing that matters lives only on a PC. Code history on GitHub (**push before leaving a PC**; never leave
  work only in local commits, stashes or branches); `.env`, `service_account.json`, `myntra_session*.json` copied
  to Drive `AGENT-PRIVATE/ULTRON` (`setup_pc.ps1 -Backup`); the coding agents' memory on Drive in
  `AGENT-MEMORY/`. On a new PC: let Google Drive for desktop sync the folder, run `scripts/local/setup_pc.ps1` (`scripts/local/README.md`).
- Python is **uv**: the venv in `%LOCALAPPDATA%\eDots\venv`, off Drive (the project folder holds source only, owner
  5 Dec 2026; `setup_pc.ps1` sets `UV_PROJECT_ENVIRONMENT`, pycache and ruff cache there), from `uv.lock` (`uv sync --all-extras --frozen --managed-python --python 3.12`,
  done by `setup_pc.ps1`: uv's own Python 3.12 as on GitHub, never the Microsoft Store one, which quietly moves
  `%LOCALAPPDATA%` writes into its package folder); run with `%LOCALAPPDATA%\eDots\venv\Scripts\python`. Not plain `uv run` (it drops the extras), no pip.
- Pull before you start (`git pull`): the Docs sync workflow may have committed on main.
- In bash heredocs `\\n` / `\\b` become real control characters; write regexes with the Edit/Write tools.
- Deploy without a PC: the **Cloudflare deploy** workflow (`cloudflare-deploy.yml`, Actions tab or the agent's `deploy`
  action after approval) applies the D1 migrations, then deploys the app API, worker and dashboard from main.
- Deploy the worker from `worker/`, the dashboard from `dashboard/` and the app API from `services/app_api/`
  (`npx wrangler deploy`; the dashboard first `npm ci` and `npm run build`); the repo root has no `wrangler.toml`. The SMS sheet's Apps Script (`services/sms_sheet/
  Code.gs`): clasp (`npx @google/clasp`), a new version of the same web app deployment so its URL stays (ids in the
  agent memory, not in this public repo); compare the live code with the repo before pushing.
- **`.env` = GitHub** (owner, 23 Nov 2026: "kabhi manual run karna hua to env hi kaam aayegi"): every repository
  variable has the same value in `.env`, live switches included (`SPF_DRY_RUN`, `MYNTRA_SPF_*`, `AJIO_PICKUP_FORM`), so a
  manual run on a PC acts like the GitHub run; after changing a GitHub variable, change `.env` and its Drive copy
  (`AGENT-PRIVATE/ULTRON`, `setup_pc.ps1 -Backup`). Secrets cannot be read back from GitHub: keep both in step by hand.
- Decrypt a run's log: `python scripts/github/run_output.py <run id>` (ARTIFACT_KEY from `.env`). When GitHub's
  artifact has expired, the same failure log is in Drive `AGENT WORK/AGENT LOGS/<MON-YY>/<dd-mm-yy>/`
  (`<BOT> <time> FAIL #<run id>.log`).
- **Every edit updates the docs and the memory** (owner, 23 Nov 2026): this file and the pages in the same commit,
  `python scripts/docs/sync_docs.py` before it, and the agent memory note right after (not only at the end).

- **Rust in production** (owner, 20 Dec 2026): `scripts/github/engine.conf` picks each bot's engine (python / rehearse / rust;
  the repo variable `RUST_ENGINE` overrides a line, the way back for one bot); `edots-ops run <bot>` is the whole Rust run,
  Python runs when it stops before sending anything (`rust/docs/production.md`). Last Python-only state: ae8c605.

OMSGuru failed inventory is warehouse-specific. Select a warehouse before reading its Failed queue.

Business reporting and monthly and yearly return analysis share the active Myntra account list, including for saved report filenames.
