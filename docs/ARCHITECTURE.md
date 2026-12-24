# Architecture — BINDAL EXPORTS report bots

How the system is put together, and the checklist for adding a new working. Bot by bot detail
is in `docs/bots/`, the outside systems in `docs/PORTALS.md`.

## The moving parts

```
 Telegram (@bindal_exports_bot)            Cloudflare
 ┌──────────────┐  commands / buttons  ┌──────────────────────────────┐
 │ you, Vipul   │ ───────────────────▶ │ worker  bindal-telegram-bot  │──┐ KV "DASH": dashboard
 └──────────────┘ ◀── reports, alerts  │  * cron triggers (5 max)     │  │ numbers, Myntra
        ▲                              │  * /commands, menu buttons   │  │ sessions
        │                              │  * /api/push, /api/myntra-…  │◀─┘
        │                              └──────────────┬───────────────┘
        │                                 workflow_dispatch (GITHUB_TOKEN)
        │                                             ▼
        │                              GitHub Actions  bindalbhikan/Ultron (public)
        │                              one workflow per bot → scripts/github/ci_run.sh → run.py <bot>
        │                                             │
        └──────────── Telegram API ◀──────────────────┤
                                                      ├──▶ portals: Myntra, AJIO, Flipkart,
                                                      │    SRM, OMSGuru, ERP, couriers, VMS
                                                      └──▶ Google Drive: workbooks (service
                                                           account; new files via OAuth)    
 Dashboard worker  bindal-dashboard  the owner's page: numbers from KV "DASH"; everything else (runs, approvals,
   chat, schedule, code changes, settings) through the app API as the signed-in person -> the Telegram worker
```

* **Scheduler = the Telegram worker** (`worker/`). Its cron triggers start GitHub workflows
  (`SCHEDULE` in `worker/src/worker.js`); GitHub's own `schedule:` is not used (it skipped
  runs). The Cloudflare free plan allows **5 cron triggers**, so monthly / weekly runs ride on a
  daily trigger with a `day` (IST day of month) or `weekdays` (IST, 0 = Sunday) filter.
* **Runner = GitHub Actions**, one `workflow_dispatch` workflow per bot. The repo is public
  (unlimited minutes), so every workflow runs its bot through `scripts/github/ci_run.sh`: the public
  log shows only the exit code; the log and `output/` are uploaded AES-encrypted
  (`ARTIFACT_KEY`); read them with `python scripts/github/run_output.py <run id>`.
* **Storage = Google Drive.** Each working keeps its workbook / folder on Drive and updates it
  in place (Drive keeps old versions). The Google service account can update files but **cannot
  create files** in a personal Drive; with the Drive owner's OAuth refresh token
  (`GOOGLE_OAUTH_CLIENT_ID` / `_SECRET` / `_REFRESH_TOKEN`, made by `scripts/google/oauth_token.py`)
  every Drive call runs as the owner, so `DriveFolder.put()` creates new files directly.
* **Telegram** gets every report, failure (`core/app.py` sends the error) and alert.
* **Dashboard**: every run posts its numbers to the worker (`/api/push/<key>`, `DASHBOARD_TOKEN`);
  the key must be listed in `DASH_KEYS` in `worker/src/worker.js`. The page itself (`docs/apps/dashboard.md`) shows them
  and is where the owner starts, stops, approves, schedules and changes things, code included.

## Code layout

```
run.py                      entry point: python run.py <bot> [options]  (BOTS map)
src/edots/workings/
  core/                     shared by every bot
    config.py                 env() / flag() / num(); one .env locally, secrets on GitHub
    app.py                    run_bot(): args, logging, Telegram on failure, dashboard run status
    drive.py                  DriveFile (one workbook, change-checked upload, 3 tries), DriveFolder
                              (list / download / put by name; resumable upload, 3 tries)
    telegram.py, dashboard.py, snapshot.py (sheet pictures), files.py, gauth.py
  portals/                  one client per outside system (docs/PORTALS.md)
    myntra.py  flipkart.py  ajio.py  srm.py  erp.py  omsguru.py  omsguru_returns.py
                              (omsguru.py re-exports edots.portals.omsguru)
  awb_tracker/              courier tracking (BlueDart, Delhivery, Ekart, Shadowfax, Valmo, XpressBees)
  sale/  vms/  ajio_tat/  ajio_spf/  return_analysis/  myntra_spf/  ajio_ads/
                            one package per working: pipeline.py (run + main) and its own logic;
                            a working that came from a hand-run tool keeps that tool unchanged
                            as engine.py and only feeds it inputs (return_analysis, myntra_spf,
                            ajio_ads, ajio_spf's master_engine.py)
(eDots)                    the ops agent, the same for every seller: its own repo
                            github.com/bindalbhikan/Ultron (local: AGENT\AGENT-ULTRON-BINDAL),
                            installed at a pinned release from requirements.txt (Python) and
                            worker/package.json (its worker routes)
agent.toml                  this seller's agent setup: company, channel names, actions, tools
scripts/                    manual tools, one folder per job, each with a README (scripts/README.md):
  myntra/                     myntra_session.py: save a Myntra login by hand (the usual way is Connect on the dashboard)
  github/                     ci_run.sh (every workflow), run_output.py (read a run's encrypted log)
  google/                     oauth_token.py: the Drive owner's OAuth refresh token
  local/                      run_local.bat: run a bot on this PC
worker/                     Telegram bot + scheduler (Cloudflare); control.js (shared controls), changes.js (code changes)
services/app_api/           the app API: users, roles, D1 migrations;  apps/edots_app/  the Android app: the dashboard's page + the phone's own duties
dashboard/                  the dashboard: web/ the page (React, Vite), src/index.js its server
docs/                       this file, PORTALS.md, bots/<bot>.md
```


## How a working is built

1. **Inputs from the portals**, never hand-dropped files where an API exists. Reuse a report
   already generated for the same dates; if an old one will not download, ask for a new one,
   wait, carry on. Respect each portal's limits (Myntra: same report again only after 15 min).
2. **The hand-run tool's rules unchanged** (`engine.py`), fed through a work folder laid out the
   way the tool expects. Verify the port: same inputs → same output as the tool, file by file.
3. **Drive**: download the previous workbook, update, upload in place (change-checked).
4. **Telegram**: a short phone-width table (≤ 28 characters per `<pre>` line,
   `telegram.PHONE_WIDTH`), then the file if useful. A list of AWBs / orders / SKUs is a
   `telegram.Listing` sent with `telegram.send_report`: inline when the whole message fits in one
   Telegram message, otherwise the message keeps the titles and counts and every row comes in one
   attached Excel (a sheet per list). Text from the model goes through `telegram.md`.
   A source that fails is left out and named in the notes; never shown as zero.
5. **Data must never be wrong.** A month or portal whose source data is incomplete is left out
   with a note (e.g. Flipkart returns older than ~4 months), not reported as real numbers.

## Dynamic workings (the agent writes the code)

When no working, action or tool gives what the owner asks for, the agent does the work itself, the same from
Telegram and the app (25 Nov 2026):

1. **Find the data**: `run_files` (a run's output), `drive_files` (Drive AGENT WORK, read-only), `master` (the SKU
   master through `workings/core/master_sheet.py`).
2. **Write and run a script**: `run_adhoc` (`src/edots/tools/adhoc.py`) copies the named files into `/data` and
   runs the model's Polars script in the sandbox (`src/edots/core/sandbox.py`): Docker with no network, an empty
   environment (no secrets), user `nobody`, every capability dropped, a read-only root, `/data` read-only, `/out`
   the only writable folder, 240 s, 3 GB, 256 processes; while it runs only the end of its output is kept, each
   file is capped at 60 MB and `/out` is measured every half second (over 60 MB or 500 files: stopped, nothing
   kept). The host's own Python is mounted read-only, so the script
   has exactly uv.lock's libraries (Polars, calamine, xlsxwriter, Pillow); the host's `LD_LIBRARY_PATH` goes in
   only for folders inside that mounted Python (setup-python's shared libpython), nothing else of the host's
   environment. A failed script shows its error; the agent fixes it and runs it again. GitHub's ubuntu runner
   only (a Windows PC answers that it cannot run there). The Tests workflow pulls the sandbox image and sets
   `EDOTS_SANDBOX_REQUIRED=1`, so `test_run_adhoc_end_to_end` runs a real script in Docker on every push
   (no network, no secrets, the result read back) instead of being skipped.
3. **Send the result**: `send_file` (`src/edots/tools/files.py`) attaches a file to the reply
   (`core/attachments.py`): Telegram sends it as a photo (+ full-size document) or document; the app stores it
   with the answer (D1 `app_chat_file`, migration 0012, at most 1.4 MB a file, 5 an answer, kept 30 days) and shows
   a picture inline, any file opening by a one-use 5-minute link. A run's file is sent the same way
   (`run:<run id>/<path>`): never a GitHub artifact link, those are encrypted.
4. **Make it permanent**: the `codechange` action (`code-change.yml`, approval first) has Claude Code (fallback
   Gemini CLI) build it as a real working with its page, tests and docs, and open a PR. The owner makes it live, takes it
   back or throws it away on the dashboard's Changes page (`docs/apps/dashboard.md`), or merges it on GitHub. A new working
   needs a workflow file, so the optional secret `CHANGE_TOKEN` (same page).
   The agent works in a job with a read-only token and no stored credentials; its change leaves that job only
   as a patch, and a second job that runs no repository code applies it, pushes only its own `ai-change/<run id>`
   branch and opens the PR (`ci-fix.yml` the same, with `ai-fix/...`). Git there ignores the checkout's
   fsmonitor and hooks. `ci-fix.yml` and `agent-watch.yml` act only on this repository's own runs, never a pull
   request's or a fork's.

An ad-hoc result is labelled "Ad-hoc result, not a checked report": it never goes into the reports, the
dashboard or Drive, so the rule that connected numbers agree is untouched.

## Adding a new working — checklist

1. `src/edots/workings/<name>/__init__.py`, `pipeline.py` with `run(args)` and
   `main(argv) -> run_bot("<Title>", parser, run, argv, key="<name>")`. Reuse `src/edots/workings/portals`
   clients; add a client there if the system is new (and its section in `docs/PORTALS.md`).
   If it comes from a hand-run tool: copy it as `engine.py`, make its folder settable by an env
   variable, change nothing else, and compare its output with the tool's.
2. `run.py`: add it to the docstring and to `BOTS`.
3. Settings: read with `env()` / `num()`; add to `.env.example` with its words for the dashboard (`#:`, see its top; a workflow's name without them fails the sync); Drive folder / file ids and
   logins as GitHub **secrets** (`gh secret set NAME`), tuning values as variables.
4. `.github/workflows/<name>.yml`: copy a recent one (`ajio-ads.yml`); `bash scripts/github/ci_run.sh
   <name> …`, upload only `secure/`, pass every secret it needs, sensible `timeout-minutes`.
5. Worker (`worker/src/worker.js`): a `COMMANDS` entry (`/command`, inputs, usual minutes), a
   menu button in `SCREENS` (every working can need a manual run; `sync_docs.py` names a workflow with no
   command and a command with no button), `SCHEDULE` entries on the **existing** cron triggers (add the UTC hour to a
   trigger's list; use `day` / `weekdays`), the same task in `TASKS`, the dashboard keys in `DASH_KEYS`; then `cd worker && npx wrangler deploy`
   (an undeployed change does not run).
6. Dashboard: a number page for what it pushes (`docs/apps/dashboard.md`, "A new working's numbers"); its runs, form and
   schedule appear by themselves. Deploy with the Cloudflare deploy workflow (it builds the page).
7. Docs: `docs/bots/<name>.md` (with a `**When**:` line), a row in `README.md`; then
   `python scripts/docs/sync_docs.py` (the `docs/CONTEXT.md` table and the gaps list in `AGENTS.md`).
9. Test run first: `--no-upload --no-telegram` locally or the workflow's test input, check the
   numbers against the hand-made result, then switch it on.

## Daily schedule (IST)

Every working's run times are in the generated table of `docs/CONTEXT.md` (from `TASKS` in
`src/edots/workings/work_schedule/pipeline.py`, which mirrors the worker's `SCHEDULE`). The worker
fires on four cron triggers (`worker/wrangler.toml`, the free plan allows 5): `:30` past a list of
UTC hours, `:00` past a list of UTC hours, `45 4` (Monday 10:15 AM IST) and `10 6` (11:40 AM IST). A new run time adds
its UTC hour to one of these lists instead of a new trigger.
