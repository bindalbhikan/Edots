# The eDots app for Android

**Since 24 Dec 2026 the app is the dashboard's own page plus what only a phone can do**, so app and dashboard are always the same:
a change of the page is in the app at once, without an update. `apps/edots_app/android/` (Kotlin, no other language) took the
place of the Flutter project (in git's history up to 837127d). The Windows, macOS and Linux programs ended with it: there the
dashboard's address is the app, and a browser can install it.

Same app id (`com.bindal.edots`) and signing key as before, so it installs over the Flutter app: SMS and Agent mode go on as they
were set (`edots_sms`, `edots_agent`); a person signs in once more.

## The parts

| Part | What it does |
|---|---|
| `MainActivity.kt` | The page in a WebView; back button, downloads with the person's sign-in, choosing a file, other sites in the browser, an own screen without internet that says what goes on by itself |
| `Bridge.kt` | `window.edotsPhone`: what the page may ask of the phone. Only the dashboard's address in the main frame gets it. The page's side is `dashboard/web/lib/phone.ts` |
| `Device.kt` | The device id (made from Android's own id for this app) and the code people see. The same after the app is removed and installed again, so a phone is one entry. The id works like a secret: only the code is shown; `worker/guard.js` `deviceOf` makes the same one |
| `PortalActivity.kt` | A portal's own sign-in page; the login goes back to the page as the Chrome add-on gives it (`portal-logins.md`) |
| `Speech.kt` | Writes down what is said, with the phone's own speech service |
| `AppUpdates.kt` | A newer app from the dashboard's `/api/app` and `/app` (`app-updates.md`) |
| `sms/`, `agent/`, `KeepAlive.kt` | SMS to the sheet and Agent mode, also when the app is closed |

## On the page, only in the app

- **Settings, This phone** (`dashboard/web/views/phone.tsx`): pass on SMS (name, SIM, only from chosen senders), a test SMS, the
  old SMS of 60 days, Agent mode, what Android allows, the app's version and update, the phone's code and what it did lately.
  When someone who may manage phones switches SMS on, the same press lets the phone in.
- **SMS only**, without an account: from the sign-in page, and by itself while SMS is on and nobody is signed in. Someone who is
  signed in never sees it.
- **A newer app is ready**, over every page. **Connect** opens the portal in the app. The microphone uses the phone.

In a browser too: **Ask for an account** (`/new-account`; it waits until an administrator gives it a role) and, while eDots has no
administrator, the first one with the setup code. Both go through the dashboard's `/api/account`.

## SMS

How it works (`kotlin/com/bindal/edots/sms`):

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
  that restart from the background needs "battery: don't optimise" ("Keep eDots awake" on This phone); a refused restart
  is written to the Activity log.
* **Internet off**: an SMS waits on the phone until the network is back (also across reboots) and is then
  sent; on any network or server trouble it tries again, each pause 30 seconds longer (before 24 Dec 2026 they doubled, up to 5 hours, so a phone let in late sent its waiting SMS hours later) and never gives
  up. Only the worker's own refusal stops it: 403 (phone blocked) or 400 (bad request); 423 (not allowed yet)
  waits like a network failure. Agent mode keeps checking
  in while offline (1 to 5 minutes apart), and keeps sending a finished job's answers for up to 6 hours.
* `SmsImport` sends the inbox of the last 60 days on a tap. The sheet skips SMS it already has.

The phone keeps its random id, the name and its own token. It registers with the worker when SMS only is turned
on (`SmsUpload.register`, worker `POST /api/sms/register`) and sends the token with every SMS; a new phone's SMS
wait on the phone (the worker answers 423) until an administrator lets it in (Settings, Phones). A
phone whose token the worker no longer knows registers again by itself (12 Dec 2026: before this, any random id
could post to the sheet). It never holds the sheet's link or key: the worker holds them.
A phone blocked in eDots says so on This phone and in its log.

**Agent mode**: `AgentService` asks the worker for work with a token of its own, made for this phone when it is switched on
(`POST /api/admin/phone-agents`), never shown; `MyntraLookup` reads public product pages. Revoked in Settings, Phones.

## Build, trial, publishing

`.github/workflows/phone-app.yml`, on every change of the app; there is no Android toolchain on the owner's PC.

1. `build`: unit tests, Android's lint, the APK. On main it is signed with the key from Drive `AGENT WORK/EDOTS APP KEY`
   (`scripts/github/android_app.py keystore`) and compared with the live app's: another key would not install over it.
2. `try`: `scripts/phone/try_app.mjs` uses the same minified build on an Android 15 emulator, with the real page, sample data and a
   stand-in worker: SMS with the app open, behind and closed, a phone waiting to be let in, the test SMS, Agent mode, SMS only,
   an update from one build to the next, the code after a new installation, no internet, dark. Pictures are the run's artifact.
3. `publish`, on main and only when both worked: `scripts/github/phone_app.py` (update, Drive `AGENT WORK/EDOTS APP`, Telegram).

Version `0.2.<run>`, build `1000 + run`: above every build of the Flutter app. Not tried there: a real portal's sign-in and the
makers' own auto-start pages, which need a real phone.

**First install from a PC.** In India, Google Play Protect blocks a new app that may read SMS when it comes from a browser, a chat
or a file manager. So a new phone gets it from a Windows PC over USB: `scripts/phone/install-edots.bat` (also in Drive with every
build). After that the app updates itself. If the phone checks USB installs too, turn off "Verify apps over USB" in Developer
options.

Raw SMS, OTPs, customer data and logins never go into the source, logs or samples. A Myntra login is never signed out, a CAPTCHA
is the person's own to do.
