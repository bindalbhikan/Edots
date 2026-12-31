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
| a Telegram chat | "Numbers only" of `/dashboard` (10 minutes, once), then 30 days on that device | the numbers only (Portals and All portals together) |

A new account waits until an administrator gives it a role (Settings > People), the same as in the app.

The page's server has **no secret of its own**: everything it needs is in `dashboard/wrangler.toml`, so a deploy alone makes it
work. The Telegram worker makes the links and says what one is worth (`worker/link.js`, asked over the service binding `BOT`),
since it holds the key and the list of chats. Until 23 Dec 2026 the dashboard had its own copy of that list; it was never
filled in, so the page answered "Dashboard sign-in is not set up yet" to everyone and nobody was told.

## The pages

**No clutter** (owner, 31 Dec 2026: "a good SaaS product, no clutter, keep only what is needed"). Nothing was taken out; a page
shows first what is needed every day, and the rest is one press away. Keep it so when something is added:

- **Menu**: one place for each thing. Flex and Cocoblu show once Amazon is open (`under`); Workings, Schedule and Changes are one place
  with tabs (`WORK`, `views/work-tabs.tsx`); Settings is the wheel beside the name.
- **A portal has at most six tabs**: Overview, Sale, Orders, Returns, Money, Workings. Parts about the same thing stand under one of
  them in a second line (`TAB_OF`, `tabsOf` in `web/lib/pages.ts`). Every part keeps its own address.
- **Today** has only what needs you, the brief, the day so far, what stands out, and one line for each portal. Every other figure is on its own page.
- A list starts short (`useMore`), and what is not read every day is folded (`fold` of `Block` and `Group`). A failed run or a login
  that ended is never only inside a fold: its count stands on the fold's own line, or under Needs you.

**How it looks** (owner, 31 Dec 2026: "visual hierarchy, 8 point grid, 4 font sizes, not 10, layered glass, ambient light"). The names are in
`web/styles/base.css`; `test/look.test.ts` fails when a size, a weight, a space or a blur steps outside them:

- **Hierarchy, calm** (owner, 31 Dec 2026: "no big numbers, no bold, no highlighted text"): `--title` 20 (a page's name), `--figure` 18 (a group's or a panel's name), `--body` 16 (headings and
  every figure), `--small` 14 (tables, what explains); weights 400 and 500, nothing heavier, and none in a table but its total. No number is ever larger than the text (`test/look.test.ts`).
- **8 point grid**: padding, margin and gap are 8, 16, 24, 32 ..., and 4 only inside small things. Never 10, 12 or 20.
- **Layered glass**: `--glass-back` (the menu), `--glass` (blocks, cards, the chat), `--glass-front` (what floats over the page: panels, the phone's bar, tips). Only the
  front layer blurs (`--blur`), so a long page scrolls as fast as before. `--surface` stays solid, for buttons and fields.
- **Ambient light**: one still light behind everything (`--light-1..3`, `body::before`), green, a warm one and a cool one, weaker in the dark look. Who asks
  the device for less transparency gets solid blocks and no light.

**No broken lines** (owner, 31 Dec 2026: "text wraps too much to read, in the mobile app too"). A phone is about 48 letters wide; write and lay out for that:

- What a page is for (`about` in `web/lib/pages.ts`) is at most 48 letters (`test/look.test.ts`), and the line under a block's title about as short.
- On a phone `Facts` and a portal's parts stand one a line: the name and one short note on the left, the figure on the right; never two by two.
- A table with more words or numbers than a phone is wide takes `cards`: each line becomes a card, each number named by the head of its column. Nothing slides sideways.
  A cell with the class `wide` is left out on a phone: only for what the rest of the line says too.
- What explains figures goes in `Under`: short, it stands there; long, it waits behind "About these figures" (with its `*`). `Notes` of a run are folded, with their number.
- **Order by order**: an order id, an AWB or a SKU never breaks. Such a table has the class `rows`; `Two` puts the id above what belongs to it (SKU, courier), `Clip` keeps free words on one line
  (… when too long, all of it on a press and in the hint). Try it with ids as long as the real ones: order ids have up to 36 letters, SKUs 42, what to do 65 (`web/dev/mock.ts`).
- **Few figures** (owner, 31 Dec 2026: "all KPIs are fully loaded, cluttered"): `Facts` shows three, only the first with its note; the others and the notes wait behind **More**. A figure that is not known or
  not whole (a dash, a `*`, `must`) always keeps its note. A portal's Overview has three cards (sale, orders, payments) and one quiet list with a line for every other part.

**How it moves** (owner, 31 Dec 2026: "micro clicks"). Every press answers, in under a third of a second (`web/styles/motion.css`, `web/lib/motion.ts`; no library):
buttons, tabs and cards give way under the finger; the line of the tabs slides to the open one; a page's blocks come up one after the other; folds and panels open and close
at their own pace, and on a phone a panel is pulled down by its head to close it; a done message draws its tick, a failed one shakes once; loading shows the
shape of what comes. A figure that changes while the page is open lights up and is **never counted up**: a number on its way would be a wrong number. "Show fewer" goes back
to the top of its list. Who asks the device for less motion gets none. New pieces get this by using `ui/kit.tsx` and `ui/blocks.tsx`; add no movement
that answers nothing. The short tick in the hand works in the browser of an Android phone; the eDots app would need Android's `VIBRATE` permission first.

**Portal by portal** (owner, 25 Dec 2026: "arrange it by portal, like a SaaS app; it is all mixed, nobody knows what is for what").
The menu has these groups under Today and Workings, and every page says in one line what it is for:

- **Portals**: Myntra, Flipkart, AJIO, Meesho, Amazon with Flex and Cocoblu under it, Nykaa, Snapdeal (owner, 25 Dec 2026: "each portal
  apart, Flex and Cocoblu under Amazon"), and Other portals for Slikk and any channel without a place of its own. All of one portal is in its own place, on tabs with the same names and in the
  same order everywhere; a portal has only the parts it needs. Nothing of another portal is ever on them.
- **All portals together**: Sale, Stuck orders, Returns, Money (To claim, Bank match, GST, Penalties), Stock (Running out, What to make).
  To compare the portals, or what belongs to none of them.

What the smaller portals can show follows from what is read of them. Only Myntra, Flipkart and AJIO have reports of their own here
(`hasReports` in `web/lib/portals.ts`); the others are known from OMSGuru, the couriers and the Tally bank file:

- **Amazon** holds all its channels, **Flex** and **Cocoblu** again only their own (`UNDER`). The sale sheet counts Amazon, Flex and FBA in one
  block (`AZ/FX/FBA`), so Flex has no Sale tab and says so; its orders and returns are apart, because OMSGuru has the channel
  "Amazon SmartConnect WI" (`Amazon SC`, shown as Amazon Flex).
- **Snapdeal** has no Sale tab: the daily sale leaves that channel out (`IGNORE` in `sale/oms_sales.py`).
- **Payments** of a portal without a payout report show only what came into the bank.
- When the last run read everything and has nothing of a portal, its page says that; "No numbers yet" is only for before the first run.

**Logos**: `web/portals/<portal id>.png`, one family: 512 x 512, one flat colour, only the portal's own mark without words, equally large
to the eye; the page rounds the corners. The marks are from the portals' own app icons, Amazon's from Simple Icons. Flex and Cocoblu carry
Amazon's mark on Amazon's orange and its dark blue (no logo of Cocoblu's own was found). A new one: `python scripts/dashboard/portal_logo.py <mark.png> "#rrggbb" <portal id>`.

On a phone the bar has Today, Myntra, Flipkart, AJIO and **Menu**, the whole menu. The bar of tabs is always in
capitals (owner, 24 Dec 2026). Menu, tabs, their words and their one line: `web/lib/pages.ts`, nowhere else.

| Page | What it is for |
|---|---|
| **Today** | the day so far as dots on a clock (done, failed, running, still to come), what **needs you** (approvals, changes ready to go live, a working that failed or did not start and has not run since (a run that was run again keeps its planned time), a login that ended), and one conversation with eDots, typed or spoken. Its close button gives the page the whole width; the device remembers that, and Ask eDots or `Ctrl K` brings it back. Then the numbers of the day (`views/day.tsx`): the morning brief, **The day so far** (sale up to now against last week's same hours, orders due and late; **Refresh** reads them anew in about 3 minutes, `docs/bots/sla.md`; the block and its button are always there: from midnight to the day's first run it says that today's orders are not read yet and when they come, never yesterday's figures), **Worth a look** (what stands out, by the rules in `lib/insights.ts`; a rule without its figures says nothing), and one line for each portal: sold on the last known day, stuck orders, money to claim |
| **A portal** | Its **Overview** has three cards and a line for every other part, each with its main figure (what it is for is the card's hint and stands on the part's own page), a mark when its last run failed; then the portal's logins, its day so far and what stands out on it. Its tabs show what each working brought for this portal: sale, stuck orders (`order-recon`) with how late they leave, packing videos (Myntra), pickups (AJIO), returns, returns not received, SPF claims, payments (what it still owes, the claims still in time with their last date (`claims-due`, daily) and those too late, a payout missing from its reports, the orders and the claim file, the fees it charged against the calculator's rates, what it paid and its payouts in the bank), ads, penalties and ratings, the whole year by month with its workbooks (`orders-master`), and its own workings |
| **All portals together** | the same numbers side by side, and what has no portal: the bank match (each payout against the Tally bank file, `bank-match`), GST (taxable value, GST, TCS and TDS a portal, the files still missing), stock and the reorder list |
| **Workings** | every working with its last run; Run opens its settings (dates, accounts, dry run), its start times and last runs. A run shows its steps live, why it failed, and Stop / Run again / Ask for a fix |
| **Schedule** | every automatic start, India time: pause, resume, move to another of the worker's trigger times |
| **Changes** | say what should be different; eDots builds it, tests it and shows it here. Below |
| **Settings** | your look; **this phone** (only in the app, `edots-app.md`); this dashboard's address (with a Copy button) and password; what may start **without asking**; model and its order; keys; GitHub keys; memory; people; roles; phones; connections; activity (who did what) |

A figure that is not known, or of a month with nothing due yet, is a dash, and a total without it carries a star; never 0. Two months are compared only over the days
and channels known in both. What a working knows only for all portals together (today's cancelled orders, a list it cut) is not
known for one portal. The addresses of before (`/numbers/...`) lead to the new pages (`MOVED` in `web/lib/pages.ts`).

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

**How a page is laid out** (`ui/blocks.tsx`; every page uses only these pieces, so they all look alike): a `Block` is a sheet of glass on
the ground, with its title, what it says and, at the end, what can be done. Blocks stand in a `Row` (twelve columns), end at the
same height, and one that has nothing to show is left out, so no row has a hole (The day so far on Today stays: its Refresh is how it gets its figures). `Facts` are the figures that matter most, at the
top. A `Table` runs from edge to edge of its block, its numbers under each other; `folds` makes each line a small card on a phone.
A long list shows its first lines and "Show all" (`useMore`): nothing scrolls inside the page. A chart is a `Figure` with its
own table behind "Show table", and columns that are parts of a whole always add up to it. Look at a change in the sample page at
390, 1024, 1366 and 1700 pixels, light and dark, and Today with the chat open: the sample data has the shape of the real
numbers (11 channels, gaps, an empty account, long names, lists of hundreds) because five neat rows hide a page's faults.

**A new working's numbers**: its key in `DASH_KEYS` (`worker/src/worker.js`) and `KEYS` (`dashboard/src/index.js`), its shape
in `web/lib/types.ts`, its tab in `web/lib/pages.ts` (under each portal it is about, and under All portals together only when comparing them helps), which
channels are whose in `numbersOf` (`web/lib/portals.ts`; a test fails when another portal's name is left in), its view in
`web/views/numbers/` and its line in `index.tsx` there, its main figure in `headlines` (`web/lib/brief.ts`), made-up data in `web/dev/mock.ts`.
Its runs, form, schedule and "without asking" appear by themselves from `agent.toml` and the worker.

**A new portal**: its id and name in `PORTAL_NAMES`, how the workings call it in `SAYS`, and `UNDER` when it sells through another one
(`web/lib/portals.ts`), its tabs in `PORTALS` (`web/lib/pages.ts`), and its logo. A test fails when one of them is missing.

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
