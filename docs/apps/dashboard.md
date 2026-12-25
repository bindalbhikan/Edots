# The dashboard: eDots in the browser

The owner's page for everything eDots does (owner, 23 Dec 2026: "like Claude Duet, always live, and every change from the
dashboard"). It runs on Cloudflare (`bindal-dashboard`), so it is up day and night with no PC. `/dashboard` in Telegram
opens it or, with its second button, shows the numbers without signing in.

**One permanent link** (owner, 23 Dec 2026): <https://bindal-dashboard.bhikan-serein.workers.dev>. It never expires and never
changes: the worker keeps its name and `workers_dev` stays on (a test checks both). A domain of the owner's may be added
beside it, never instead. On a phone, "Add to Home screen" makes it open like an app.

## Signing in

| Who | How | Sees |
|---|---|---|
| a person | the eDots app's **username and password** (`docs/apps/app-api.md`); stays signed in until 30 days without a visit | what their role allows; the app API checks every single request |
| a Telegram chat | "Numbers only" of `/dashboard` (10 minutes, once), then 30 days on that device | the numbers only |

A new account waits until an administrator gives it a role (Settings > People), the same as in the app.

The page's server has **no secret of its own**: everything it needs is in `dashboard/wrangler.toml`, so a deploy alone makes it
work. The Telegram worker makes the links and says what one is worth (`worker/link.js`, asked over the service binding `BOT`),
since it holds the key and the list of chats. Until 23 Dec 2026 the dashboard had its own copy of that list; it was never
filled in, so the page answered "Dashboard sign-in is not set up yet" to everyone and nobody was told.

## The pages

| Page | What it is for |
|---|---|
| **Today** | the day so far as dots on a clock (done, failed, running, still to come), what **needs you** (approvals, changes ready to go live, a working that failed or did not start and has not run since (a run that was run again keeps its planned time), a login that ended), the headline numbers, and one conversation with eDots, typed or spoken. Its close button gives the page the whole width; the device remembers that, and Ask eDots or `Ctrl K` brings it back. Then the numbers of the day (`views/day.tsx`): the morning brief, **The day so far** (sale up to now against last week's same hours, orders due and late; **Refresh** reads them anew in about 3 minutes, `docs/bots/sla.md`; the block and its button are always there: from midnight to the day's first run it says that today's orders are not read yet and when they come, never yesterday's figures), **Worth a look** (what stands out, by the rules in `lib/insights.ts`; a rule without its figures says nothing), the channels' month against the last one, and the styles running out of stock |
| **Numbers** | what each working brought: sale, stuck orders (`order-recon`), the orders master (the yearly summary of each portal by month with its workbooks, `orders-master`), VMS, AJIO TAT, AJIO SPF, Myntra SPF, returns, payments (what each portal still owes, the claims still in time with their last date (`claims-due`, daily) and those too late, a payout missing from its reports, the orders and the claim file, and the fees it charged against the calculator's rates), the bank match (each payout against the Tally bank file, `bank-match`), GST (taxable value, GST, TCS and TDS a portal, the files still missing), the reorder list, returns not received, ads, penalties and notices. A figure that is not known is a dash, and a total without it carries a star; never 0. Two months are compared only over the days and channels known in both |
| **Workings** | every working with its last run; Run opens its settings (dates, accounts, dry run), its start times and last runs. A run shows its steps live, why it failed, and Stop / Run again / Ask for a fix |
| **Schedule** | every automatic start, India time: pause, resume, move to another of the worker's trigger times |
| **Changes** | say what should be different; eDots builds it, tests it and shows it here. Below |
| **Settings** | your look; **this phone** (only in the app, `edots-app.md`); this dashboard's address (with a Copy button) and password; what may start **without asking**; model and its order; keys; GitHub keys; memory; people; roles; phones; connections; activity (who did what) |

`Ctrl K` opens the conversation from any page. The same box starts a working or opens a page when its name is typed; a
question is always the first choice, and nothing starts before its form is confirmed.

## Live

The page asks again by itself: the overview every 12 seconds while something runs (else 45), the conversation every 4 while
eDots answers, the numbers every 5 minutes, and nothing while the page is hidden. The Telegram worker keeps GitHub's answers
in D1 (`agent_cache`) for those seconds, so ten open pages cost GitHub the same as one, and a tap clears them at once.
When the live data stops, the page says that it shows the last known figures. After a new version is deployed an open page
offers to reload.

The page itself is never down for an update: Cloudflare switches to the new version in one step, a build that fails changes
nothing, and the deploy asks the live address afterwards. When the new version does not answer within a minute, the one before
it is put back by itself and Telegram is told; a broken Telegram link is told too (`cloudflare-deploy.yml`, "The dashboard
answers"). What could still stop it is Cloudflare itself, or the free plan's 100,000 requests a day, shared by the three workers.

## Changes: from words to live

```
 Ask (Changes, or "Ask for a fix" on a failed run)
   -> code-change.yml     Claude Code (else Gemini CLI) builds it on a copy, without any secret, and opens a pull request
   -> tests.yml, lint.yml the pull request's checks (tests of the workings, the app API and the dashboard, code style)
   -> Make it live        change-live.yml merges it, starts what a push to main starts, and deploys the parts that changed
   -> Take it back        change-live.yml reverts it the same way; Throw it away only closes the pull request
```

- **Only the owner's own tap makes a change live** (`change.live`, `change.undo`, `change.drop`, `rules.set` are `own` in
  `worker/control.js`: a chat request, so a model's words, and an extra Telegram chat are refused and cannot even propose
  them). This is the one exception to "never merge to main from CI" in AGENTS.md: the workflow is only the owner's hand.
- `scripts/github/change_live.py` checks again before it merges: this repository's own pull request, open, **the very commit
  the owner looked at**, no clash, every check passed. It runs main as it was before the change, never the change's code.
- The owner's words stay in D1 (`agent_change`). The finished code and its description are public on GitHub.
- The other pull requests to main (`ci-fix.yml`'s fixes, one made by hand) are listed too, with the same buttons.
- GitHub starts nothing for a push made with a workflow's own token. So `code-change.yml` starts the checks of its branch,
  and `change_live.py` starts the push workflows whose paths fit (`scripts/github/push_triggers.json`, written by
  `scripts/docs/sync_controls.py`). On GitHub such a pull request also shows two runs "waiting for approval": they hold no
  checks and need nothing, the ones that count were started by `code-change.yml`.

### CHANGE_TOKEN (optional, once)

GitHub does not let a workflow's own token change files in `.github/workflows/`, and a **new working needs one**. Without
this secret such a request is answered with "it needs a new GitHub workflow file, so add the CHANGE_TOKEN secret first";
every other change works.

To allow it, the owner makes a **fine-grained personal access token** on GitHub (Settings > Developer settings), for this
repository only, with read and write for **Contents**, **Pull requests** and **Workflows**, and saves it as the repository
secret `CHANGE_TOKEN`. It is used only for a change that touches a workflow file, in the one step that pushes or merges it,
never in the job where the AI works. Its commits carry `[skip ci]`, so nothing of the new file runs before it is made live.

## Without asking

`agent.toml [actions]` says which workings the agent may start by itself in a conversation (`auto`). Settings > Without
asking changes that for one working (D1 `agent_rule`, no row = what `agent.toml` says). Actions with `always_ask`
(code change, deploy, connector calls) always ask. The schedule and the owner's own taps are not affected.

## Phones

Settings > Phones shows **one line per phone** (`web/lib/phones.ts`): its name, model and code, whether it passes on SMS and
whether it reads portals (Agent mode). Both entries of a phone carry the same code, made from its device id, so setting the
app up again never adds a second line. A new phone waits here and on Today until someone presses **Let in**. **Added more
than once** lists what phones left behind before they had a code (switched off, or the same name or model seen elsewhere a
day later); one press removes them. A phone is added from the phone: `<dashboard>/app` always downloads the newest app, and
`GET /api/app` says which build that is (version, build, size, SHA-256). Both work without signing in.

## Portal logins

Settings > Connections shows how the login check found every portal login, and **Connect** makes one new: the portal's sign-in
page opens in a window of the person's own browser, they sign in, and the login is saved and tried. Once per computer that
needs a small add-on (`/connect.zip`). Today names a login that ended with the workings it stopped. The whole story:
`docs/apps/portal-logins.md`.

## GitHub's keys and settings

Settings > GitHub keys (right `agent.manage`) shows every secret and variable a workflow uses, in groups and plain words: what
it is for, whether it is set and since when, which workings use it. A variable shows its value; the switches say **Live** or
**Practice** and ask before they change. A secret is never shown, GitHub does not give it back. What GitHub refuses to tell is
"Not known", never "Not set". The sheet of a login under Connections has the same for a new ID or password, and tries it at once.

- **The list is generated** (`worker/settings.json`, by `scripts/docs/sync_controls.py`) from `.env.example` (its top says how the
  words are written) and the workflow files. A workflow that uses a name without words there fails the sync and a test.
- **A secret is locked in the browser** (`web/lib/seal.ts`: libsodium's sealed box, with GitHub's public key), so eDots passes on
  what only GitHub can open. `worker/github.js` writes only names of the list. Nothing is deleted, except a variable that goes
  back to its usual value.
- Shared controls `github.list`, `github.secret`, `github.variable`, `github.token`: `own` (no chat agent, no extra chat) and
  `sealed` (only from the page, never kept as an approval; the activity holds the name and no value).
- **What eDots may do on GitHub** depends on its token: it needs "Actions", "Secrets" and "Variables: Read and write". Only the
  owner can give it those. Until then the page says how, or takes another token: it is tried first (three questions that can
  change nothing), kept encrypted in D1 (`github_token`, `KEYS_SECRET`), and used by every GitHub call of the worker before its
  own secret `GITHUB_TOKEN`, which steps in again when the saved one has run out.
- A PC's `.env` keeps the old value (AGENTS.md, "`.env` = GitHub").

## What stays outside

The first administrator, the secrets of the Cloudflare workers, and any CAPTCHA (the person answers it in the portal's own
window).

## How it is built

| Part | Where |
|---|---|
| The page | `dashboard/web/` (React, TanStack Query, wouter, Vite, TypeScript), built into `dashboard/dist/` (never in git). `lib/` what it reads and the rules behind it, `views/` the pages, `charts/`, `ui/`, `styles/` |
| Its server | `dashboard/src/index.js`: the sign-in, the pushed numbers (KV), and a fixed list of app API routes (`ROUTES`). It decides nothing itself |
| What it asks | the app API through the service binding `API`, then the shared controls (`docs/apps/shared-controls.md`) |

- The session token is only in an HttpOnly cookie (`__Host-edots`, Secure, SameSite=Strict): no script can read it. A change
  must be JSON and come from the page's own origin.
- `dashboard/web/public/_headers` allows only files of this site: no inline script or style, no outside address, no framing.
  The page puts every text in as text; there is no raw HTML anywhere (a test checks it).
- Cloudflare serves the page's files itself, outside the 100,000 free requests a day; only `/api/*`, `/login` and `/logout`
  reach the worker.

**How a page is laid out** (`ui/blocks.tsx`; every page uses only these pieces, so they all look alike): a `Block` is white on
the ground, with its title, what it says and, at the end, what can be done. Blocks stand in a `Row` (twelve columns), end at the
same height, and one that has nothing to show is left out, so no row has a hole (The day so far on Today stays: its Refresh is how it gets its figures). `Facts` are the figures that matter most, at the
top. A `Table` runs from edge to edge of its block, its numbers under each other; `folds` makes each line a small card on a phone.
A long list shows its first lines and "Show all" (`useMore`): nothing scrolls inside the page. A chart is a `Figure` with its
own table behind "Show table", and columns that are parts of a whole always add up to it. Look at a change in the sample page at
390, 1024, 1366 and 1700 pixels, light and dark, and Today with the chat open: the sample data has the shape of the real
numbers (11 channels, gaps, an empty account, long names, lists of hundreds) because five neat rows hide a page's faults.

**A new working's numbers**: its key in `DASH_KEYS` (`worker/src/worker.js`) and `KEYS` (`dashboard/src/index.js`), its shape
in `web/lib/types.ts`, a topic in `web/lib/pages.ts`, its view in `web/views/numbers/`, made-up data in `web/dev/mock.ts`.
Its runs, form, schedule and "without asking" appear by themselves from `agent.toml` and the worker.

```powershell
cd dashboard
npm ci
npm run dev      # http://localhost:5173 with made-up data (web/dev/mock.ts): no account, nothing real starts
npm run check    # types
npm test         # the page as a person uses it, and the rules in lib/
npm run build    # dist/
```

Never on the Google Drive checkout (it holds source only). Its server is tested in `services/app_api/test/dashboard.test.ts`
on Cloudflare's own runtime. Deploy: the **Cloudflare deploy** workflow (target `dashboard`) builds and sends it;
the migration `0020_dashboard.sql` and the app API and worker of the same commit go first.

**A blank page after a deploy** (24 Dec 2026): while a version spreads, a Cloudflare server may not have the new script yet. It
answered with `index.html`, which the browser kept for a year as the script. `/assets/*` now goes through `src/index.js`, which
makes that a 404 nobody keeps, and `theme.js` loads the page again (three times at the most). Keep both.
