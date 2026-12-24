# Next parts: the new phone app, the rest of the old app

Decided on 23 Dec 2026 from the owner's requests, **not built yet**. A section goes away once its part is live and its own page
(`dashboard.md`, `edots-app.md`, `portal-logins.md`) tells how it works. Build in this order. Each part ends with its tests, its
docs in the same commit, a deploy and a look at the page.

Already live: the redesign, one entry per phone, every portal login's true state and Connect (`portal-logins.md`), GitHub's keys
(`dashboard.md`).

## 1. One phone app: the dashboard, plus what only a phone can do

**Where it stands (24 Dec 2026), on the branch `phone-app`, nothing of it on main or on a phone:** the native app is written and
builds on GitHub (`phone-app.yml`: tests, lint, debug and release build; it publishes nothing): the page in a WebView, `Bridge.kt`,
`Device.kt`, `PortalActivity.kt`, updates from `/api/app` and `/app`, the sender filter, the test SMS. Never run on a phone yet.
**Next, in order:** `web/lib/phone.ts` and the page's parts below; `/api/releases` stays as it is; the emulator run; the publishing
workflow and taking the Flutter project away; then main.

Owner: change the mobile APK the same way, with SMS and the old app's functions; Flutter may go, but it has to be proper and the
same in both places.

**The app** is a small native Kotlin app in `apps/edots_app/` in place of the Flutter project: the dashboard's own page in a
WebView, so page and app are always the same, and native code for the phone's duties. Same application id (`com.bindal.edots`) and
signing key, so it installs over the present app and the SMS and Agent mode settings stay; people sign in once more. The Windows,
macOS and Linux Flutter builds end; there the page itself can be installed from the browser.

- `MainActivity.kt` (WebView on the dashboard address, a build property), `Bridge.kt`, `Device.kt`, `AppUpdates.kt`,
  `KeepAlive.kt`, `sms/`, `agent/`, and an activity for a portal's sign-in. Reuse the Kotlin that is there
  (`apps/edots_app/android/app/src/main/kotlin/com/bindal/edots/`), its preference files `edots_sms` and `edots_agent`, the proguard
  rules, permissions and receivers. `SmsUpload.NOTE_ID` and Agent mode's notification both use id 8: give them different ones.
- **Bridge** `window.edotsPhone` through `WebViewCompat.addWebMessageListener`, for the dashboard's own address and the main frame
  only; never `addJavascriptInterface`. Messages are JSON `{id, do, ...}` answered with `{id, ok, value | error}`, plus events.
  It covers: the state (device code, app version, SMS on / name / SIM / senders / sent / last / access / log, Agent mode on / last
  poll / last job / log, permissions, battery), SMS start / stop / old SMS / test SMS, Agent mode start / stop, the phone's app
  settings, battery and auto-start, update check and install, the colours of the system bars, speech, and a portal's sign-in.
- **Native duties**: safe areas, the back button, downloads with the page's cookie, choosing a file, other sites open in the
  browser, and an own screen without internet that still shows what the phone is doing, with Try again.
- **Device id**: the first 32 hex digits of SHA-256(`"edots-device:"` + `Settings.Secure.ANDROID_ID`), a kept random id when there
  is none. It works like a secret: only the code made from it is shown, and the app must make the same code as `deviceOf` in
  `worker/guard.js`. It goes along with SMS registration and state, `/api/phone/next` and `POST /api/admin/phone-agents`; that ends
  the double entries for good.
- **Portal sign-in on the phone**: the portal's real page in its own WebView, the login read with `CookieManager`, the same
  `window` facts and the same `/session` route as the add-on, with `from: 'phone'`. No add-on is needed there. `wayIn()` in
  `web/lib/connect.ts` then answers with the bridge instead of `'phone'`.
- **SMS keeps everything it has** (`edots-app.md`): SMS only without an account, opening by itself when it is on and nobody is
  signed in; SIM choice; old SMS of the last 60 days; battery; the activity log. Back from the very first phone app (removed in
  da01377, readable with `git show "da01377^:android app/..."`): **forward only SMS from chosen senders** (words separated by
  commas, any of them in the sender, capitals ignored, empty = all), **send a test SMS**, and a button to the **phone's settings
  for this app**.
- **On the page**: `web/lib/phone.ts`; "This phone" in Settings (only inside the app); `/sms` without an account; ask for an account
  (`POST /api/auth/sign-up/email`, waits as pending); the first-time setup (`/api/setup`, passed on without a session, with the
  client's address); "A newer app is ready"; and when an administrator switches SMS on, the same tap lets the phone in.
- **Build and release**: on GitHub (`flutter-app.yml` makes way for a new workflow). The build number must stay above the live one
  (155): e.g. `1000 + run number`, version `0.2.<run>`; `app-updates.md` has the rules for publishing. First a build from a branch
  on GitHub's emulator with a debug address (the page with sample data and a stand-in worker): an SMS arrives, a reinstall keeps the
  device code, the page is driven through the WebView's debug port, and pictures are looked at. Publish only when everything the
  present app has is there. A new workflow file cannot go live from the Changes page without the `CHANGE_TOKEN` secret.
- Also to follow: `AGENTS.md`, `edots-app.md`, `app-updates.md`, `app-api.md`, `shared-controls.md`, `portal-logins.md`,
  `docs/bots/worker-and-dashboard.md`, `docs/edots/{app-api,connectors,status}.md`, the `PLUMBING` list in `worker/agent.js`, and the
  app API tests that name the Flutter app.

## 2. What the present app has and the page does not

Nothing the app can do may be lost. Still missing on the page:

- the list of reports, and **real** run statistics (the app's Analytics screen shows invented sample figures; never carry those over);
- eDots tasks (`/api/edots/tasks`, stop), the helpers (`/api/edots/agents`) and which model each kind of work uses
  (`/api/edots/ai-priority`);
- the other connectors in Settings > Connections (Google, GitHub, Hugging Face, MCP servers, Amazon, Shopify: one-tap sign-in);
- the SMS card, Agent mode for this phone and the check for updates: they come with part 1.

Shapes: `docs/edots/app-api.md`, `docs/edots/connectors.md`, `apps/edots_app/lib/src/edots/`.

## 3. Still to look at on the live page

The redesign was looked at with real numbers on Today, Sale, VMS, AJIO TAT, Phones and Connections. Not yet: AJIO SPF, Myntra SPF,
Returns, Ads, Workings, Schedule, Changes, the other parts of Settings, the side sheets, dark, and a 1707 px wide screen.
`ws.reports` is in the live data and shown nowhere.

## Trying things out

`scripts/dashboard/` (its README): pictures of every page with sample data, and Connect with the real add-on in a real browser
against a made-up portal.
