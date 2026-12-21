# Run a bot on this PC

Normally every bot runs on GitHub. To run one here (testing, or GitHub is down):

## Once

```
powershell -ExecutionPolicy Bypass -File scripts\local\setup_pc.ps1
```

(Private files, the memory link and the uv venv: see "No PC is fixed" below.)

`.env` (copy of `.env.example` with the logins) and `service_account.json` must be in the project
folder; the script restores them from Drive when they are missing.

## Run

```
%LOCALAPPDATA%\Ultron\venv\Scripts\python run.py <bot> [options]
```

Bots: `sale`, `vms`, `ajio-tat`, `ajio-spf`, `returns`, `myntra-spf`, `ajio-ads`.
`python run.py <bot> --help` lists the options. Useful ones for a safe test:

| Bot | Test without changing Drive / Telegram |
|---|---|
| returns, myntra-spf, ajio-ads | `--no-upload --no-telegram` |
| sale, vms, ajio-tat | `--no-drive --no-telegram` |
| ajio-spf | `--dry-run --no-upload --no-telegram` (posts nothing on AJIO) |

Results and the log go to `%LOCALAPPDATA%\Ultron\output\<bot>\` (outside the source code, `edots/core/paths.py`;
`ULTRON_OUTPUT` names another folder). It holds customer data: delete what you no longer need.

`run_local.bat <bot> [options]` does the same and appends the output to `%LOCALAPPDATA%\Ultron\output\local_run.log`
(for Windows Task Scheduler).

## Rules

### Serena onboarding

Activate project `ULTRON` at `G:\My Drive\BINDAL EXPORTS\AGENT\AGENT-ULTRON-BINDAL` through Serena. Read its initial instructions, then the
`core` memory; the onboarding notes cover shared rules, stack, commands, completion checks and the
workings, services and app boundaries. `.serena/project.yml` and reviewed `.serena/memories/` are
versioned; cache and local configuration are ignored. Never put credentials or business data in memories.

After memory updates, copy `.serena/memories/` to Drive
`AGENT-MEMORY/AGENT-ULTRON-BINDAL/serena/` as well. To check memory references, run
`serena memories check` from the project root if the Serena CLI is installed. A semantic lookup of
`src/edots/core/paths.py` should find `output_root`; this checks the Python language server.

### The project lives on Google Drive

Owner, 5 Dec 2026: work in the Drive checkout `G:\My Drive\BINDAL EXPORTS\AGENT\AGENT-ULTRON-BINDAL` (from 22 Nov to
5 Dec it was a separate clone at `D:\ULTRON`). Drive puts `desktop.ini` files inside `.git`, which break
Git refs: delete them before any git command:

```
Get-ChildItem .git -Recurse -Force -Filter desktop.ini | Remove-Item -Force
```

### No PC is fixed: `setup_pc.ps1`

Owner's rule (22 Nov 2026): any PC may be the one in use and any may be switched off for good, so nothing
that matters lives only on a PC:

* code history: GitHub, so **push before leaving a PC** (no work left only in local commits or stashes);
* private files (`.env`, `service_account.json`, `myntra_session*.json`): a copy on Drive in
  `AGENT\AGENT-PRIVATE\ULTRON`; run the script with `-Backup` after changing one;
* Claude Code's memory for this project: on Drive in `AGENT\AGENT-MEMORY\AGENT-ULTRON-BINDAL`, linked;
* the venv: `%LOCALAPPDATA%\Ultron\venv` on the PC (never in the Drive folder: source only), rebuilt by uv from `uv.lock`.

On a new PC, no admin:

```
# start Google Drive for desktop and let the folder sync, then:
powershell -ExecutionPolicy Bypass -File "G:\My Drive\BINDAL EXPORTS\AGENT\AGENT-ULTRON-BINDAL\scripts\local\setup_pc.ps1"
```

It restores the private files from Drive, links the memory folder (notes already on the PC are copied to
Drive first), installs uv if missing and builds the venv in `%LOCALAPPDATA%\Ultron\venv` (all extras, plus pytest, ruff, pyright),
setting `UV_PROJECT_ENVIRONMENT`, `PYTHONPYCACHEPREFIX` and `RUFF_CACHE_DIR` there for the user; an old `.venv`,
`.pytest_cache` or `.ruff_cache` in the project folder is removed. Safe to run again.

### Bot runs

* Do not run a Myntra bot here while the same bot runs on GitHub: Myntra refuses the same report
  twice within 15 minutes, so both runs lose reports.
* The local `FLIPKART_PASSWORD` was out of date on 18 Oct 2026 (the GitHub secret works): update
  `.env` before running Flipkart parts locally, and do not retry a failing Flipkart login.
