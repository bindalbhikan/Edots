# Telegram worker and dashboard

App/Telegram controls now share one catalog, validation and execution service. See ../apps/shared-controls.md.
The APP service binding delegates account controls to their existing handlers; no workers.dev inter-worker fetch is used.

**Worker** `bindal-telegram-bot` (`worker/`, Cloudflare): the Telegram webhook (commands + menu
buttons; only `ALLOWED_CHAT_IDS` + `EXTRA_CHAT_IDS` are obeyed), the scheduler (5 cron triggers to
GitHub `workflow_dispatch`, `SCHEDULE` with `day` / `weekdays` filters), `/api/push/<key>` for the
dashboard numbers (`DASHBOARD_TOKEN`, keys listed in `DASH_KEYS`), and `/api/myntra-session[/read]`
for the saved Myntra sessions (`?account=main|dbcc|fmcc`). Deploy after every change:
`cd worker && npx wrangler deploy`. Secrets: `TELEGRAM_BOT_TOKEN`, `GITHUB_TOKEN` (a token saved on the dashboard goes first), `WEBHOOK_SECRET`,
`ALLOWED_CHAT_IDS`, `EXTRA_CHAT_IDS`, `DASHBOARD_TOKEN`, `SESSION_KEY`.

**Dashboard** `bindal-dashboard` (`dashboard/`): the owner's page for everything (`docs/apps/dashboard.md`): today, the
numbers, workings, schedule, code changes and settings, signed in with the eDots username. `/dashboard` in Telegram opens it,
and its second button, "Numbers only", is a link that shows the numbers without signing in (valid 10 minutes, claimed once in
D1 `dashboard_login`, then 30 days on that device). The Telegram worker makes and checks these links (`worker/link.js`,
`POST /api/link`, asked by the dashboard over its service binding `BOT`) with its own `SESSION_KEY` and its own lists of chats:
a chat taken off them is out at once, a new `SESSION_KEY` ends every link, and the dashboard needs no secret.
The numbers come from KV `DASH`, one key per working, pushed at the end of its run. The keys the page reads are `KEYS` in
`dashboard/src/index.js` and must also be in the worker's `DASH_KEYS`; their shapes are in `dashboard/web/lib/types.ts`.

A portal's page shows only that portal's share of a key (`numbersOf` in `dashboard/web/lib/portals.ts`); the same key is shown for all
portals together under the second address. Meesho, Amazon (with Flex and Cocoblu under it), Nykaa and Snapdeal have only the parts
that are read of them (`docs/apps/dashboard.md`, The pages).

| Page | Key(s) | Shows |
|---|---|---|
| each portal > Sale; `/sale` | `sale`, `sale_today` | daily gross chart, channels vs last month, today so far (only a count made today: `/sale today` writes it when someone asks) |
| each portal > Orders; `/orders` | `order_recon`, `myntra_tat`, `flipkart_tat` | stuck orders step by step; under Myntra the couriers' scorecard, under Flipkart the parcels past their pickup time |
| Myntra > Packing videos | `vms`, `vms_erp` | VMS % by SLA date, NO VMS list, ERP vs VMS by packer |
| AJIO > Pickups | `ajio_tat` | TAT result per day, couriers, pickup pending list |
| AJIO > SPF claims | `ajio_spf` | open returns by age, run summary, courier pickup, tickets |
| Myntra > SPF claims | `myntra_spf` | per account / total: final status, received source (ERP / OMSGuru / manual), claim status + value (and how many values are known), open by age, returns per month |
| each portal > Returns; `/returns` | `returns`, `returns_year` | return % per portal (month / year), % by month, top reasons, brands, categories, states (`src/edots/workings/return_analysis/dash.py`) |
| each portal > Not received; `/returns/not-received` | `return_recon` | returns delivered back but not booked in |
| each portal > Payments; `/money` | `recon_*`, `claims_due`, `fee_*`, `bank_match`, `myntra_payment` | what the portal owes and until when, the monthly reconciliation, its fees, what it paid, its payouts against the bank; of a portal without a payout report only what the bank received |
| `/money/bank`, `/money/gst` | `bank_match`, `gst` | all portals: the bank file match; taxable value, GST, TCS, TDS |
| each portal > Penalties; `/money/penalties` | `notices` | fines by month, ratings, announcements |
| Myntra > Ads; AJIO > Ads charge | `myntra_ads`, `ajio_ads` | Myntra: wallet, spend, ad sale, ROI per account, styles to pause / push; AJIO: G4 per month, charge, charge / G4 %, pending months |
| each portal > Whole year | `orders_master_*` | the yearly summary by month, with its workbooks |
| `/stock`, `/stock/reorder` | `stock`, `listings`, `deadstock`, `reorder` | sizes running out, listings shown as empty, stock that does not sell; what to make again |

Operations reliability (24 Nov): approval decisions use atomic D1 claims shared by app/Telegram.
Explicit GitHub client refusals retain the request; network/server ambiguity blocks another dispatch.
Phone jobs/results have independent D1 rows (worker/phone.js, migration 0008), so Zero TD and Grouping cannot overwrite each other.
Next claims atomically with a 30-minute lease; collection needs every part. The current KV job is imported during deployment.

Today shows the headlines of all portals together, then each portal with its own. A page says when its working's last run failed (`run_<key>`, pushed by `core/app.py`).

Other routes of the worker:

* `/api/app/workspace`, `/api/app/run`, `/api/app/decide`, `/api/app/chat`, `/api/app/chat/history`, `/api/app/chat/stop`,
  `/api/control` (`DASHBOARD_TOKEN`): what the app API asks for the app and the dashboard. The workspace holds every run of
  today and at least the last 40, why a failed one failed (the watcher's note), and `since`: from there on every run is in
  the list, so a scheduled start without a run really did not happen. GitHub's answers are kept for seconds in D1
  `agent_cache` (`docs/apps/dashboard.md`), not in KV: its free plan writes and lists only 1,000 times a day.
* `POST /api/change/result` (`DASHBOARD_TOKEN`): `code-change.yml` says what became of a code change that was asked for.
* `POST /api/chat/completions` (also `/api/ai`) and `GET /api/models` (`DASHBOARD_TOKEN`): Workers AI in the
  OpenAI shape for eDots (`edots.core.llm`, the OpenAI SDK; routes in `worker/agent.js`), only its
  `FREE_MODELS`, on the free daily allocation (`[ai]` binding).
* `/api/memory/notes`, `/api/memory/chats/<chat>`, `GET /api/settings` (`DASHBOARD_TOKEN`): the agent's
  memory and the control panel's model settings in D1 (binding `AGENT_DB`, database `ultron`; tables from
  `services/app_api/migrations`). See `docs/bots/agent-models.md`.
* `/api/phone/next` and `/api/phone/result` also take an Agent mode phone's own token (D1 `phone_agent`,
  made and revoked by the app API, `docs/apps/app-api.md`); `/api/phone/job` and `/collect` stay on `DASHBOARD_TOKEN`.
* `GET /api/keys`, `POST /api/keys/report`, `PUT /api/models` (`DASHBOARD_TOKEN`): the app's model API keys,
  decrypted (`KEYS_SECRET`) for the Python agent only; a key's limit / refusal reported back; the models each
  provider offers, for the app's model picker (`docs/bots/agent-models.md`).
* `POST /api/sms/register` (no account): a phone in the eDots app's "SMS only" mode registers once with its
  random id and name and gets its own token (only its SHA-256 is kept in D1 `sms_phone`); a new phone waits until
  an administrator allows it in the control panel (Control > SMS phones > Allow). An id that already has a token
  is refused (409; the app then makes a new id). At most 10 registrations an hour from one client address.
  **One phone, one entry** (23 Dec 2026): the app also sends `device_id` (32 hex characters made from the phone's own
  Android id, the same after a new installation) and `model`. The same phone gets its own entry back with a new token,
  still let in or still blocked, and the answer's `phone` is the id to use from then on. The server keeps the id's
  SHA-256 and a short code (`K7QM-2XRD`, `worker/guard.js` `deviceOf`) that the app and the dashboard both show. An entry
  of before learns its phone with the next SMS (`device_id` on `POST /api/sms`, for Agent mode on `/api/phone/next`).
* `POST /api/sms/state` (the phone's token; `phone`, `device_id`, `model`, `version`): whether this phone is let in, its
  name and how many SMS arrived, so the app can say it before the first SMS. An unknown token: 401.
* `POST /api/sms` (`Authorization: Bearer <the phone's token>`): one SMS from such a phone. The body is JSON:
  `phone` (the app's random UUID), `name` (2-40 characters, typed once on the phone), `from`, `body`, `time`, `sim`,
  and the POD fields `pdf`, `pdftext`, `pdferror`, `html`. An unknown token is refused (401: the app registers
  again), a phone not yet allowed waits (423: the app keeps the SMS and tries again later), a blocked one is refused
  (403), and so are more than 300 SMS an hour from one phone or 1,200 from one client address (429). The worker
  then posts the SMS to the SMS sheet's Apps Script (worker secrets `SMS_WEBAPP_URL`, `SMS_WEBAPP_KEY`, the same
  values as in `.env`) with `user` = the name, and answers the script's own word (`ok`, `duplicate`, `empty`,
  `error: ...`). The phone never holds the sheet's secret.
  **After deploying this (12 Dec 2026)**: apply migration `0013_sms_phone_token.sql` first
  (`npx wrangler d1 migrations apply ultron --remote` in `services/app_api`), then deploy the worker and install
  the new app build on every SMS-only phone. Phones that sent SMS before keep their approval: each registers by
  itself at its next SMS. Until a phone has the new build its SMS wait on the phone (the old build retries).
  A phone set up after this appears in the control panel as waiting: tap **Allow**.
