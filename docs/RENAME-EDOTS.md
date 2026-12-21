# Ultron → eDots: the rename and the few names that still wait

Owner, 20 Dec 2026: the system is **eDots - Ecommerce Manager**. Owner, 21 Dec 2026: no Ultron name anywhere, the
app id included. This page lists what was renamed and the names that still need a step outside the code.

## Renamed

| What | Now |
|---|---|
| The app (launcher, notifications, window titles, web title, About page) | eDots |
| App id | `com.bindal.edots` (Android, iOS, macOS, Linux); Kotlin package `com.bindal.edots`; Dart package `edots_app` in `apps/edots_app/`; method channels `edots/*`; a new signing key in Drive `AGENT WORK/EDOTS APP KEY`; builds in `AGENT WORK/EDOTS APP` |
| App release files | `eDots.apk`, `eDots-Windows.zip`, `eDots-macOS.zip`, `eDots-Linux.tar.gz` |
| Telegram menu, alerts, report notes, agent prompts | eDots |
| Python package | `src/edots/` (`from edots ...`); its command is `edots-py` (`edots` is the Rust eDots binary) |
| Rust workings | crates `rust/crates/ops-*` (`ops_core`, `ops_portals` ...); the binary is `edots-ops` (`edots-ops run <bot>`), released as `edots-ops-<target>.zip` |
| Variables | every `ULTRON_*` is `EDOTS_*` (`EDOTS_RUST`, `EDOTS_RUST_LIVE`, `EDOTS_OUTPUT`, `EDOTS_ROOT` ...) |
| Data folder on a PC | `%LOCALAPPDATA%\eDots` (`setup_pc.ps1` builds the venv there; an old `Ultron\output` moves over by itself once) |
| App API sign-in name, internal account addresses | eDots, `<username>@users.edots.invalid` (D1 migration 0019) |
| Docs, comments, Serena project | eDots |

## Still says ultron, and the step that moves it

| Name | Why it is still there | Step |
|---|---|---|
| GitHub repo `bindalbhikan/Ultron` | Only the repo's admin can rename it | **Owner:** GitHub → repo Settings → General → Repository name → `eDots` → Rename. GitHub forwards the old address. Then the code's repo name (`REPO` in `worker/src/worker.js`, `agent.toml` `repo`, links in the docs) changes and the worker is deployed again. On each PC: `git remote set-url origin https://github.com/bindalbhikan/eDots.git` |
| Cloudflare worker `ultron-app-api` (address `ultron-app-api.bhikan-serein.workers.dev`) | Cloudflare cannot rename a worker. A new worker `edots-app-api` needs this worker's secrets (`AUTH_SECRET`, `KEYS_SECRET`, `WORKER_TOKEN` and the rest), and their values cannot be read back | **Owner:** put the same secret values on a new worker `edots-app-api` (`KEYS_SECRET` must equal the Telegram worker's). Then the code switches the app, the Telegram worker's binding and the release upload to it, and the old worker is deleted once the app has updated |
| D1 database `ultron` | Cloudflare cannot rename a D1 database; the workers reach it by id, so the name is only a label | Stays. A new database would mean copying every table |
| R2 bucket `ultron-app-releases` | R2 cannot rename a bucket | Stays, or a new `edots-app-releases` bucket with a later app build |
| Drive folders `AGENT\AGENT-ULTRON-BINDAL` (the PC checkout), `AGENT-PRIVATE\ULTRON`, `AGENT-MEMORY\AGENT-ULTRON-BINDAL`, `AGENT WORK\ULTRON PHONE`, `AGENT WORK\ULTRON APP` | Real folders on the owner's Drive and PCs | **Owner:** rename the first three in Google Drive (`AGENT-EDOTS-BINDAL`, `AGENT-PRIVATE\EDOTS`, `AGENT-MEMORY\AGENT-EDOTS-BINDAL`); then the code's paths change and `setup_pc.ps1` runs again on each PC. `ULTRON PHONE` and `ULTRON APP` can be deleted once the new app is installed |
| The old Android app `com.bindal.ultronphone` on phones | A new app id is a new app | **Owner:** install eDots, sign in, turn SMS only / Agent mode on again, then uninstall the old app |
| SMS sheet row mark `ULTRON app` (`services/sms_sheet/Code.gs`) | Rows already in the sheet carry it; the script finds the agent's rows by it | Stays until the sheet's old rows no longer matter |
| Applied D1 migration files, history records (`docs/BUG-REPORT-*`, `docs/Ultron-SOP.pdf`) | A migration never changes after it ran; the reports are records of their day | Stay |
| `src/edots/core/paths.py`, `rust/crates/ops-core/src/paths.rs` | Name the old data folder once, to move its output over | Can go after every PC has run once |
