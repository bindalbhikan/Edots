# Ultron → eDots: what is renamed and what still says ultron

Owner, 20 Dec 2026: the system is now **eDots - Ecommerce Manager**. Everything a person sees was renamed the same
night. Names that running jobs, links or installed apps depend on still say `ultron`; each row says what renaming it
would break and the safe way to move it.

## Renamed (20 Dec 2026)

| What | Now |
|---|---|
| The app (Android launcher, notifications, window titles, web title, About page) | eDots |
| App release files | `eDots.apk`, `eDots-Windows.zip` (`eDots.exe`), `eDots-macOS.zip` (`eDots.app`), `eDots-Linux.tar.gz` (`bundle/eDots`). The app API serves update files under both the old `ULTRON*` and the new `eDots*` names |
| Telegram build message | "eDots app <version> built" / "build failed" |
| Telegram menu, help, greetings, Approve / Reject notes | eDots - Ecommerce Manager, "Ask eDots" |
| Run watcher alerts | "eDots: <workflow>" |
| The note under the morning, evening, weekly, AJIO TAT and dead stock reports | "eDots' take" (Python, Rust and the golden files alike) |
| The agent prompts (chat, watch) | "You are eDots" |
| App API sign-in name and set-up message | eDots |
| README, AGENTS.md and the docs' prose | eDots |

## Kept on purpose (nothing breaks)

| Name | Why it stays | How to move it, and whose step |
|---|---|---|
| Android app id `com.bindal.ultronphone` | A new id makes phones install a second app instead of updating, and loses the SMS / Agent mode setup | **Keep for good.** The launcher already shows eDots; nobody sees the id |
| Kotlin package `com.ultron.ultron_app`, iOS / macOS bundle id `com.ultron.ultronApp`, Dart package `ultron_app`, method channels `ultron/*`, saved session keys | Not seen by anyone; a change signs users out or breaks the native bridge | Keep |
| GitHub repo `bindalbhikan/Ultron` | Every workflow, the worker (`REPO` in `worker/src/worker.js`), `agent.toml` `repo`, the app API and the PC checkouts point at it | Owner's step (repo admin): GitHub → repo Settings → General → Repository name → `eDots` → Rename. GitHub redirects the old address. Then Claude changes `REPO`, `agent.toml` and the docs and runs the Cloudflare deploy workflow (worker). PCs: `git remote set-url origin https://github.com/bindalbhikan/eDots.git` |
| Cloudflare worker `ultron-app-api` (address `ultron-app-api.bhikan-serein.workers.dev`) | Installed apps call this address; a new worker name is a new address | Deploy a second copy named `edots-app-api` (same code, same D1 and R2), make it the app's default address, keep the old one until every phone has updated, then delete it. Can be done by Claude through the Cloudflare deploy workflow once the owner says go |
| Workers `bindal-dashboard`, `bindal-telegram-bot`, `samantha-tg-bot` | Do not say ultron | Nothing to do |
| D1 database `ultron` (id `8b95a6a1-…`) | Cloudflare has no rename; the workers bind it by id, so the name is only a label | Keep. A new database would mean copying all data |
| R2 bucket `ultron-app-releases` | No rename in R2; the app API binds it | Keep |
| Python package `ultron` (`src/ultron/`, `from ultron …`, the `ultron` command) | Thousands of imports; every bot workflow runs it; the other threads are editing it now | A later, quiet-day job: rename to `edots` in one commit, keep an `ultron` shim that imports `edots`, then drop the shim |
| Rust crates `ultron-*` and `ultron run <bot>` | The production runners and `engine.conf` call `ultron run`; the separate `edots/` workspace already uses `edots-*` names | Same as the Python package, after the Rust switch settles |
| Variables `ULTRON_RUST`, `ULTRON_RUST_LIVE`, `ULTRON_OUTPUT`, `ULTRON_SPEC`, `ULTRON_ROOT`, `ULTRON_API_URL`, `ULTRON_WORKER`, `ULTRON_SANDBOX_*`, `ULTRON_SHADOW_KEEP` | Set in GitHub variables, `.env` and builds | Read `EDOTS_*` first and fall back to `ULTRON_*`, then move the values. Later |
| Drive folders `AGENT WORK/ULTRON APP`, `AGENT WORK/ULTRON PHONE`, `AGENT-PRIVATE/ULTRON`, `AGENT-MEMORY/AGENT-ULTRON-BINDAL`, the checkout `AGENT-ULTRON-BINDAL` | The code finds them by name; renaming one in Drive alone makes the code create a new empty folder | Change the code to the new name and rename the folder in Drive in the same hour. Owner's step for the Drive rename |
| Output folder `%LOCALAPPDATA%\Ultron` on the PCs | Holds the venv and every run's files | Keep, or move with `setup_pc.ps1` later |
| The SMS sheet's row mark `ULTRON app` (`services/sms_sheet/Code.gs`) | Rows already written carry it; the script finds the agent's rows by it | Keep |
| Applied D1 migrations | A migration file never changes after it runs | Keep |
| `docs/edots/`, `edots/` | Written by the eDots build; they already say eDots, and "Ultron" there means this system | Tidied with the next eDots change |
