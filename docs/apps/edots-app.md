# eDots app (was the Ultron app) — cross-platform frontend

**Status:** 23 Nov 2026: live. The app talks to the deployed app API (`docs/apps/app-api.md`); the demo
(sample data, demo sign-in, the verification code) is removed. The old Kotlin `android app/` (Ultron Phone) is
removed too: its SMS and Agent mode are in this app (`android/.../sms`, `.../agent`).

## What it has

Every screen reads a live service; a person sees only what their role allows (`domain/access.dart`):

| Screen | Path | Needs | What |
|---|---|---|---|
| Sign in | `/login` | none | username and password (8+ characters); no SMS OTP (paid), no demo |
| First-time setup | `/setup` | the setup code | only while no administrator exists: makes the first one, who chooses their own password, then signs in |
| Ask for an account | `/register` | none | name, username, password; waits as *pending* until an administrator approves |
| SMS only | `/sms` | none | Android: a name and a SIM, then every SMS goes to the sheet (below) |
| Waiting for approval | `/access` | signed in | a pending or disabled account; "Check again" re-reads the access |
| Home | `/app/home` | `app.access` | greeting by name, runs completed / running / needing attention, recent activity, the first pending approval, the next two scheduled workings, the Agent mode phone |
| Agent | `/app/agent` | `agent.chat` | private chat with fact tools, files and dynamic workings (a picture shows inline, any file opens by a one-use link; `docs/ARCHITECTURE.md` Dynamic workings) and permission-checked shared controls; queued answers refresh every 5 seconds; mutating chat requests become approvals |
| Workflows | `/app/workflows` | `workflows.read` | every working on GitHub with its last run; **Run** on one the worker allows (`workflows.run`) |
| Reports | `/app/reports` | `reports.read` | the reports the workings published, with their time and notes |
| Approvals | `/app/approvals` | `approvals.read` | the agent's pending proposals; Approve / Decline (`approvals.decide`) starts or drops them, and Telegram is told |
| Analytics | `/app/analytics` | `analytics.read` | run counts by status and marketplace from the recent runs |
| Connections | `/app/connections` | `connections.read` | Myntra MAIN / DBCC / FMCC sessions and the Agent mode phone: connected or needs login |
| Schedule | `/app/schedule` | `schedule.read` | the shared effective schedule (IST); agent.manage can pause/resume or move tasks to existing trigger times |
| Control panel | `/app/control` | `agent.tools.read` | **Brain**: the model (auto, or a provider and one of its models, chosen in a search box; **Refresh models** reads the providers' lists again), the API keys (add several per provider, order, retry, remove; each shows Ready / Limit · back HH:MM / Refused), tier, provider order; the SMS phones (block / unblock), Agent mode (turn this phone on, revoke a phone), the memory (remove a note) |
| Users | `/app/admin` | `users.manage` | search, **Approve** on a pending registration, change role / status, **Create user** (username, optional email) |
| Roles | `/app/roles` | `roles.manage` | roles and their permissions |
| Profile | `/app/profile` | `app.access` | role, permissions, appearance (dark / light / phone), sign out |

Phones show Home, Agent, Workflows, Reports and Profile in the bottom bar and the rest in the menu; wider screens get a side bar with everything. These screens were restored on 23 Nov 2026 with live data in place of the old demo data.

## Updates and model selection (24 Nov 2026)

Profile links to **AI providers and models**. Provider/model controls stay visible in Auto mode; choosing a model turns Auto off and Save applies it.
Startup checks for a newer build and shows an update prompt inside the app, including SMS only. Profile also has Check for updates.
Android verifies the APK before opening its system installer; desktops open the package download.
See app-updates.md for the connected R2 bucket and free-allowance guards; updates pause at their limits. Older installations need the first updater-enabled APK from Drive once.

25 Nov: shared actions, parameters, Preview, cancel/rerun and schedule editing are described in shared-controls.md. Preview dispatches nothing; Start run confirms the requested working.

## Design

The owner's emerald / mint reference, as first built: emerald greens (`#007B57`), mint surfaces, the mint sign-in
panel with the brand illustration ("Your operations. One connected workspace."), the emerald gradient button and
the emerald hero panel on Home; light by default, with an emerald dark mode (Profile -> Appearance). 23 Nov 2026:
a darker redesign was tried and taken back at the owner's word; the theme file is the original again. Text sizes
follow the ui-ux-pro-max skill without enlarging the original: only the bottom bar label went from 11 to 12px, the
smallest step of its type scale (12 14 16 18 24 32). `test/app_test.dart` checks every screen at 320, 390, 760
and 1440px, light and dark, without overflow.

Flutter 3.50.0 stable and bundled Dart 3.14.0, pinned. Android, iOS, Windows, macOS and Linux runners; web for
local previews. `--dart-define=EDOTS_API_URL=...` points another seller's build at their own API.

## Data and access boundaries

`CloudflareRepository` is the only repository: every call is authorised by the server. The session token and
the user are kept in the device's key store (`data/session_store.dart`, flutter_secure_storage: Android Keystore),
so a signed-in user stays signed in after the app is closed; the next start shows them at once and checks
`/api/me` again (a 401 forgets the session and asks to sign in). Sign-out forgets it. Sessions last 30 days on
the server, renewed once a day while the app is used. A signed-in user never gets the SMS only screen: that is
only for a phone with no one signed in (23 Nov 2026). Telegram chat access and dashboard cookies do not sign
in to this app. No secret is built into the app: the SMS sheet's link and key stay on the worker.

## Phone Work migration map

| Existing component | New app responsibility | Current status |
|---|---|---|
| `AgentService.kt`, `MyntraLookup.kt` | Foreground service, worker polling, job/result protocol, check-ins | ✅ 23 Nov 2026: `agent/AgentService`, `MyntraLookup`; a token per phone from the app API (Control → Agent mode), revocable |
| `SmsReceiver.kt`, `UploadWorker.kt` | Incoming SMS, offline retry, deduplication, SIM selection | ✅ 22 Nov 2026: `sms/SmsReceiver`, `SmsUpload` (through the worker; no sender filter: every SMS of the SIM) |
| `SmsImport.kt` | Explicit 60-day inbox import and duplicate rules | ✅ `sms/SmsImport` ("Send old SMS") |
| `Pod.kt`, `apps-script/Code.gs` | Expiring POD fetch, AWB extraction, per-portal OTP replacement, evidence retention | ✅ `sms/Pod`; Code.gs v17 (User column, `Agent · <name>`) |
| `BootReceiver.kt`, `Prefs.kt`, manifest | Reboot resume, battery/autostart and authorised settings | ✅ `sms/SmsService`, `SmsBootReceiver`, `SmsPrefs` |

On-device SMS/foreground work is Android-specific. Other platforms may manage connected-device status through a future backend; they must not claim local Android capabilities. Raw SMS, OTPs, customer data and session values must stay out of public source, logs and fixtures.

Before discontinuing the old app, check equivalent results for lookups, duplicate prevention, SIM/sender filtering, offline retry, POD capture, OTP replacement and reboot recovery. Plan app identity/signing, settings transfer, rollback and duplicate-service prevention. App sign-out is separate from marketplace logout; never log out of Myntra or automate CAPTCHA.

## Validation

The Windows helper stages builds/previews outside Google Drive under the user's local `.edots/build/` directory, excluding `desktop.ini` and generated caches. Drive injected a disappearing `desktop.ini` into the first web asset copy; a local build avoids that race. Source remains in the checkout.

Checks cover verification/route guards, sign-out, developer credits, source coverage, expired/already-decided approvals, fail-closed live mode, mobile/desktop layouts and large text. CI runs format, analysis, tests and web compilation on app changes and deploys nothing. It is excluded from bot command/watch checks by docs sync. Native runtime checks require actual native toolchains/devices; widget/web checks alone do not establish that behaviour.

Local validation passed: formatting, Flutter analysis, 15 repository/widget tests and a release web build. The approved browser opened the built assets, completed demo sign-in/verification and rendered desktop/mobile dashboards without page errors.

## Control panel and accounts (22 Nov 2026)

* **Control panel** (`ui/control_screen.dart`, needs `agent.tools.read`) shows and sets the agent's model:
  auto-select on or off (then one `provider:model` tried first), smart or fast tier, and the providers in
  the order they are tried (drag to reorder, switch one off). Saving needs `agent.manage`. It also lists the
  agent's memory by kind with a search; an administrator (`memory.manage`) removes a note. What is saved
  reaches the agent within 5 minutes (`docs/bots/agent-models.md`).
* **Create user** (Users page, `users.manage`) makes an active account with a first password and an
  approved role. The person should change the password after signing in. Public registration still
  starts pending.
* `CloudflareRepository` calls `/api/admin/users` (POST), `/api/agent/settings` (GET / PUT, with the revision)
  and `/api/agent/memory` (GET, DELETE); `test/control_test.dart` covers them. The demo repository answers
  "This service is not connected" for these.
* Flutter 3.50.0 is installed on the owner's PC at `%USERPROFILE%\.edots\tools\flutter`, on the user PATH,lutter`, on the user PATH,
  checksum-verified; `tool/dev.ps1 analyze` / `test` find it there.

## Builds and downloads (22 Nov 2026)

**App id `com.bindal.edots` (21 Dec 2026).** The owner asked for no Ultron name anywhere, the app id included, so the
app id, the Kotlin package (`com.bindal.edots`), the iOS / macOS bundle id (`com.bindal.edots`), the Linux
application id, the Dart package (`edots_app`), the method channels (`edots/*`) and the saved keys all say edots.
A new app id is a new app to Android: a phone with the old app (`com.bindal.ultronphone`) installs eDots next to
it, signs in once, sets SMS only / Agent mode again, and uninstalls the old one. The signing key is a new one for
this id (Drive `AGENT WORK/EDOTS APP KEY`, made by the first build), and the builds go to `AGENT WORK/EDOTS APP`.
The version code keeps rising (`1<run number>`).

**First install from a PC (21 Dec 2026).** In India, Google Play Protect blocks a new app that declares
RECEIVE_SMS / READ_SMS when it comes from a browser, a chat app or a file manager ("App blocked to protect your
device", no way past it). eDots needs those permissions for SMS only, so a new phone gets it from a Windows PC over
USB: `scripts/phone/install-edots.bat` (also in Drive `AGENT WORK/EDOTS APP` with every build). It takes Google's
adb when the PC has none, the newest APK from the app API (checked against its SHA-256), waits for the phone (USB
debugging on) and runs `adb install -r`. After that the app updates itself. If the phone checks USB installs too,
the installer says to turn off "Verify apps over USB" in Developer options.

The app is called **eDots** (eDots - Ecommerce Manager; renamed from ULTRON on 20 Dec 2026) everywhere. The one
`ultron` left is the app API's address (`ultron-app-api`): the worker keeps its name until its secrets are moved to
a new `edots-app-api` worker (docs/RENAME-EDOTS.md). The app API serves update files under both the old `ULTRON*`
and new `eDots*` names.

`.github/workflows/flutter-app.yml` runs on every change to `apps/edots_app/`:

1. `frontend`: format, analyze, tests and a web build.
2. Four builds in parallel on GitHub's runners:

   | Job | Runner | Download file |
   |---|---|---|
   | `android` | Ubuntu | `eDots.apk` |
   | `windows` | Windows | `eDots-Windows.zip` (run `eDots.exe`) |
   | `macos` | macOS | `eDots-macOS.zip` (`eDots.app`, unsigned: right-click, Open the first time) |
   | `linux` | Ubuntu, GTK 3 | `eDots-Linux.tar.gz` (run `bundle/eDots`) |

   The `windows` job first puts an `unzip` on the PATH when the runner has none (the windows-2025-vs2026
   image dropped it in Dec 2026): flutter-action unpacks the Flutter SDK zip with `unzip`, and the stand-in passes
   the archive to Windows' own `tar`.

   The APK is signed with the fixed key of Ultron Phone, kept in Drive AGENT WORK/ULTRON PHONE
   (`scripts/github/android_app.py keystore`). So every new APK installs over the one on the phone.
3. `publish` (main only): `scripts/github/flutter_app.py publish` puts the files in Drive **AGENT WORK/ULTRON APP**,
   each updated in place under its fixed name. Telegram then gets one note with the download links. A platform
   whose build failed is named "not built this time" and never silently left out.

Version: `0.1.<run number>`, the run number is also the Android version code.

## SMS only mode (22 Nov 2026)

The sign-in screen's **SMS only (no account)** opens `/sms` (`ui/sms_only_screen.dart`). There the person types a
name (2-40 characters) and picks Both / SIM 1 / SIM 2, then taps Start. The app asks for SMS (and, on Android 13+,
notification) permission. From then on, every SMS that phone receives goes to the SMS sheet with that name. It keeps
working after the app is closed and after a reboot. While SMS only is on, opening the app goes straight to
`/sms`, not sign-in (`main.dart` asks Android first; `startPathProvider`); that screen also shows Agent mode
(Myntra) with its last check-in when it is on (23 Nov 2026).

**Signed in: Profile > SMS to OTP sheet** (25 Nov 2026; OTPs had stopped reaching the sheet: a signed-in person
never sees the SMS only screen, so nothing could turn forwarding on, and Agent mode does not forward SMS). The same
forwarding, switched on Profile (`ui/sms_sheet_card.dart`, Android only) under the signed-in user's name (renamed
to it when it was on under another name); SIM choice; it shows SMS allowed, battery not restricted, the count and
time of the last SMS sent and the recent activity, and opens Android's battery exemption and the phone maker's
auto-start page (Xiaomi, Oppo / Realme / OnePlus, Vivo / iQOO, Huawei, Samsung; else the app's settings), which
those phones need or they stop the app in the background.

How it works on the Android side (`android/app/src/main/kotlin/.../sms`, ported from `android app/`):

* `SmsReceiver` queues each SMS of the chosen SIM. `SmsUpload` (WorkManager: retries, backoff, waits for the
  network) fetches the POD of a courier SMS (`Pod`, PDFBox) and posts JSON to the worker's `POST /api/sms`.
  **Real time** (owner, 25 Nov 2026: "real time hi chahiye", OTPs had reached the sheet late or not at all):
  `SmsReceiver` sends each SMS to the worker itself, the moment it arrives (`goAsync`, a background thread, 8 s to
  connect, 25 s for the sheet), with no queue in between. Only a send that cannot go through (no internet, a
  timeout, a server error) is queued in `SmsUpload`, which is **expedited** (runs at once, also while the phone
  sleeps, not at Android's next window for background work) and sends it the moment the network is back. A
  courier SMS with a POD link is sent at once too, so its OTP reaches the Daily OTP sheet first (filed under the
  portal "Unknown": the portals are in the POD); right after, `SmsUpload` (expedited) reads its POD and sends the
  same SMS again with it (`rework=1`), and the sheet's script (`services/sms_sheet/Code.gs`, version 22) replaces
  our Unknown row of that code with the POD's portals and counts and files the POD. The sheet skips a repeat, so a
  send that went through but timed out is not doubled.
* **Battery**: nothing runs between SMS (the receiver is woken by Android; one short send per SMS). Agent mode
  checks in every minute only while work comes: after 5 empty check-ins the pause grows a minute at a time to 5
  minutes (the bots wait 40 minutes for a phone), and goes back to 1 minute after a job.
* `SmsService` is a foreground service ("eDots: SMS to sheet on") that keeps the process alive on phones that
  kill idle apps. `SmsBootReceiver` starts it again after a reboot or an update.
* `KeepAlive` (with `AgentService` too): if a phone maker stops either service, it is started again when the app
  opens, one minute after the app is swiped from recent apps, and by a 15-minute WorkManager check. On Android 12+
  that restart from the background needs "battery: don't optimise" (the SMS only screen's button); a refused restart
  is written to the Activity log.
* **Internet off**: an SMS waits on the phone until the network is back (also across reboots) and is then
  sent; on any network or server trouble it tries again with growing pauses (up to 5 hours apart) and never gives
  up. Only the worker's own refusal stops it: 403 (phone blocked) or 400 (bad request); 423 (not allowed yet)
  waits like a network failure. Agent mode keeps checking
  in while offline (1 to 5 minutes apart), and keeps sending a finished job's answers for up to 6 hours.
* `SmsImport` sends the inbox of the last 60 days on a tap. The sheet skips SMS it already has.
* `MainActivity`'s `edots/sms` channel (`lib/src/data/sms_bridge.dart`) handles status, start, stop,
  permissions, battery, auto-start (the maker's page) and the old SMS.

The phone keeps its random id, the name and its own token. It registers with the worker when SMS only is turned
on (`SmsUpload.register`, worker `POST /api/sms/register`) and sends the token with every SMS; a new phone's SMS
wait on the phone (the worker answers 423) until an administrator taps **Allow** for it in the control panel. A
phone whose token the worker no longer knows registers again by itself (12 Dec 2026: before this, any random id
could post to the sheet). It never holds the sheet's link or key: the worker holds them.
`--dart-define=EDOTS_WORKER=...` points another seller's build at their own worker. A phone blocked in the
control panel gets "this phone is blocked" in its activity log.
