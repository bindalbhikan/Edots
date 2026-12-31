# Project context — BINDAL EXPORTS report bots

<!-- AUTO:synced -->Last synced with the code: 2026-12-31.<!-- /AUTO:synced -->
Owner: Bhikan (GitHub `bindalbhikan`, commit author
`bhikan.serein@gmail.com`). Every bot reports to Telegram **@bindal_exports_bot**.

This folder is the working copy of the GitHub repo **`bindalbhikan/Edots`** (public since
2026-10-18). Read next: **`docs/ARCHITECTURE.md`** (how it fits together + the checklist for a new
working), **`docs/PORTALS.md`** (every outside system, its API and limits), **`docs/bots/<bot>.md`**
(one page per working). `README.md` is the short user guide. Every agent starts with
**`AGENTS.md`** (rules + how the docs stay up to date).

## The workings

Generated from `run.py`, the workflows, the work schedule (`TASKS`) and `docs/bots/` by
`python scripts/docs/sync_docs.py` (see `AGENTS.md`); do not edit inside the block.

<!-- AUTO:workings -->
| Bot | Run | What it does | Workflow | When (IST) | Page |
|---|---|---|---|---|---|
| agent-chat | `python run.py agent-chat` | Agent chat | `agent-chat.yml` Agent - Chat | on a plain-text Telegram message from an allowed chat | `docs/bots/agent-chat.md` |
| agent-watch | `python run.py agent-watch` | Agent watch | `agent-watch.yml` Agent - Watch runs + work schedule | as every bot workflow finishes | `docs/bots/agent-watch.md` |
| ajio-ads | `python run.py ajio-ads` | AJIO ads / TOT gap | `ajio-ads.yml` AJIO - Ads TOT gap | 9:00 AM monthly (3rd); 9:00 AM monthly (5th) | `docs/bots/ajio-ads.md` |
| ajio-spf | `python run.py ajio-spf` | AJIO SPF | `ajio-spf.yml` AJIO - SPF run | 10:00 AM weekly (wed, sat); 10:00 AM daily (not wed, sat) | `docs/bots/ajio-spf.md` |
| ajio-tat | `python run.py ajio-tat` | AJIO dispatch TAT | `ajio-tat.yml` AJIO - TAT daily update | 6:00 PM daily | `docs/bots/ajio-tat.md` |
| bank-match | `python run.py bank-match` | Bank match | `bank-match.yml` Reports - Bank match | 7:00 PM daily | `docs/bots/bank-match.md` |
| business-report | `python run.py business-report` | Business reporting | `business-report.yml` Reports - Business reporting | after every `portal-reports` run | `docs/bots/business-report.md` |
| claims-due | `python run.py claims-due` | Claims to raise in time | `claims-due.yml` Reports - Claims to raise in time | 12:00 PM daily | `docs/bots/claims-due.md` |
| deadstock | `python run.py deadstock` | Dead stock report | `deadstock.yml` Reports - Dead stock | 11:00 AM monthly (1st) | `docs/bots/deadstock.md` |
| erp-oms-return | `python run.py erp-oms-return` | ERP to OMSGuru returns | `erp-oms-return.yml` OMSGuru - Returns from ERP | 8:00 PM daily | `docs/bots/erp-oms-return.md` |
| evening | `python run.py evening` | Evening summary | `evening.yml` Reports - Evening summary | 8:00 PM daily | `docs/bots/evening.md` |
| flipkart-calc | `python run.py flipkart-calc` | Flipkart calculator | `flipkart-calc.yml` Flipkart - Calculator | 7:00 AM weekly (mon) | `docs/bots/flipkart-calc.md` |
| flipkart-listing-file | `python run.py flipkart-listing-file` | Flipkart listing file | `flipkart-listing-file.yml` Flipkart - Listing file | 11:00 AM daily | `docs/bots/flipkart-listing-file.md` |
| flipkart-price | `python run.py flipkart-price` | Flipkart Final TP update | `flipkart-price.yml` Flipkart - Final TP update | On request | `docs/bots/flipkart-price.md` |
| flipkart-tat | `python run.py flipkart-tat` | Flipkart TAT | `flipkart-tat.yml` Flipkart - TAT daily update | 6:00 PM daily | `docs/bots/flipkart-tat.md` |
| gst | `python run.py gst` | GST, TCS and TDS file | `gst.yml` Reports - GST, TCS and TDS | 11:00 AM monthly (7th); 3:30 PM monthly (8th) | `docs/bots/gst.md` |
| inv-push | `python run.py inv-push` | OMSGuru inventory push | `inv-push.yml` OMSGuru - Inventory push | every 3 hours, 6 AM - 3 AM daily (8 times) | `docs/bots/inv-push.md` |
| labels | `python run.py labels` | Label check | `labels.yml` Ops - Label check | 6:00 PM daily | `docs/bots/labels.md` |
| listings | `python run.py listings` | Listing health | `listings.yml` Ops - Listing health | 11:30 AM daily | `docs/bots/listings.md` |
| login-check | `python run.py login-check` | Login check | `login-check.yml` Ops - Login check | 8:00 AM daily | `docs/bots/login-check.md` |
| master-sheet | `python run.py master-sheet` | MasterSheet | `master-sheet.yml` OMSGuru - MasterSheet rebuild | 1:00 AM daily | `docs/bots/master-sheet.md` |
| mis | `python run.py mis` | Monthly MIS | `mis.yml` Reports - Monthly MIS | 11:00 AM monthly (2nd) | `docs/bots/mis.md` |
| morning | `python run.py morning` | Morning brief | `morning.yml` Reports - Morning brief | 10:00 AM daily | `docs/bots/morning.md` |
| myntra-ads | `python run.py myntra-ads` | Myntra Ads report | `myntra-ads.yml` Myntra - Ads report | 11:00 AM daily | `docs/bots/myntra-ads.md` |
| myntra-calc | `python run.py myntra-calc` | Myntra calculator | `myntra-calc.yml` Myntra - Calculator | 2:00 AM daily | `docs/bots/myntra-calc.md` |
| myntra-expense | `python run.py myntra-expense` | Myntra monthly expense (`myntra-expense`) | `myntra-expense.yml` Myntra - Monthly expense | 9:00 AM monthly (7th) | `docs/bots/myntra-expense.md` |
| myntra-grouping | `python run.py myntra-grouping` | Myntra colour grouping | `myntra-grouping.yml` Myntra - Colour grouping | 12:00 PM every 3 days; 8:00 PM daily | `docs/bots/myntra-grouping.md` |
| myntra-history | `python run.py myntra-history` | Myntra order + return history | `myntra-history.yml` Myntra - Order + return history | by hand only: Menu > Myntra > Order + return history | `docs/bots/myntra-history.md` |
| myntra-listing | `python run.py myntra-listing` | Myntra listing sheets | `myntra-listing.yml` Myntra - Listing sheets | by hand only: Menu > Myntra > Listing sheets, `/mylisting`, the dashboard, or the workflow | `docs/bots/myntra-listing.md` |
| myntra-otp | `python run.py myntra-otp` | Myntra courier OTP | `myntra-otp.yml` Myntra - Courier OTP | 11:00 AM daily; 11:40 AM daily | `docs/bots/myntra-otp.md` |
| myntra-payment | `python run.py myntra-payment` | Myntra monthly payment (`myntra-payment`) | `myntra-payment.yml` Myntra - Monthly payment | 9:00 AM monthly (3rd) | `docs/bots/myntra-payment.md` |
| myntra-reports | `python run.py myntra-reports` | Myntra daily reports | `myntra-reports.yml` Myntra - Daily reports | 9:30 AM daily (until 14 dec 2026) | `docs/bots/myntra-reports.md` |
| myntra-spf | `python run.py myntra-spf` | Myntra SPF master | `myntra-spf.yml` Myntra - SPF master | 10:00 AM daily | `docs/bots/myntra-spf.md` |
| myntra-tat | `python run.py myntra-tat` | Myntra courier scorecard | `myntra-tat.yml` Myntra - Courier scorecard | 6:30 PM daily | `docs/bots/myntra-tat.md` |
| myntra-zero-td | `python run.py myntra-zero-td` | Myntra zero TD | `myntra-zero-td.yml` Myntra - Zero TD | 7:00 AM mon-sat; 9:00 AM mon-sat; 10:00 AM daily; 11:00 AM mon-sat; 1:00 PM mon-sat; 3:00 PM mon-sat; 5:00 PM mon-sat; 7:00 PM mon-sat | `docs/bots/myntra-zero-td.md` |
| notices | `python run.py notices` | Penalties and notices | `notices.yml` Reports - Penalties and notices | 11:00 AM daily | `docs/bots/notices.md` |
| order-recon | `python run.py order-recon` | Order reconciliation | `order-recon.yml` Ops - Order reconciliation | 11:30 AM daily | `docs/bots/order-recon.md` |
| orders-master | `python run.py orders-master` | Orders master | `orders-master.yml` Reports - Orders master | 1:00 PM daily | `docs/bots/orders-master.md` |
| portal-reports | `python run.py portal-reports` | Portal reports | `portal-reports.yml` Reports - Portal reports (monthly) | 11:00 AM monthly (2nd); 11:00 AM monthly (15th) | `docs/bots/portal-reports.md` |
| portal-sale | `python run.py portal-sale` | Portal sale report (real sale) | `portal-sale.yml` Reports - Portal sale | 5:30 PM daily | `docs/bots/portal-sale.md` |
| rating-review | `python run.py rating-review` | Rating review master | `rating-review.yml` Reports - Rating review master | 9:00 AM monthly (14th) | `docs/bots/rating-review.md` |
| ready-stock-orders | `python run.py ready-stock-orders` | Ready stock orders | `ready-stock-orders.yml` Ops - Ready stock orders | 10:01 AM daily | `docs/bots/ready-stock-orders.md` |
| reorder | `python run.py reorder` | Reorder list | `reorder.yml` Reports - Reorder list | 11:00 AM weekly (mon) | `docs/bots/reorder.md` |
| reports | `python run.py reports` | Morning reports batch | `reports.yml` Reports - Morning reports batch | 9:00 AM daily | `docs/bots/reports.md` |
| return-recon | `python run.py return-recon` | Return reconciliation | `return-recon.yml` Reports - Return reconciliation | 9:00 PM daily | `docs/bots/return-recon.md` |
| returns | `python run.py returns` | Return analysis (monthly + yearly) | `returns.yml` Reports - Return analysis | 7:00 AM monthly (15th); 7:00 AM monthly (10th); 9:50 AM monthly (10th); 1:00 PM monthly (15th) | `docs/bots/returns.md` |
| sale | `python run.py sale` | Daily sale | `sale.yml` Reports - Daily sale | 3:30 PM daily | `docs/bots/sale.md` |
| sku-map | `python run.py sku-map` | OMSGuru SKU mapping | `sku-map.yml` OMSGuru - SKU mapping | by hand only: Menu > Inventory push > SKU mapping, `/skumap`, the dashboard, or the workfl | `docs/bots/sku-map.md` |
| sla | `python run.py sla` | SLA warning | `sla.yml` Ops - SLA warning | 12:00 PM daily; 3:00 PM daily | `docs/bots/sla.md` |
| sla-reminder | `python run.py sla-reminder` | SLA reminder, every portal | `sla-reminder.yml` Ops - SLA reminder | 11:30 AM daily; 1:30 PM daily; 2:30 PM daily; 3:30 PM daily; 11:30 PM daily | `docs/bots/sla-reminder.md` |
| stock | `python run.py stock` | Stock-out alert | `stock.yml` Ops - Stock-out alert | 10:30 AM daily | `docs/bots/stock.md` |
| stock-update | `python run.py stock-update` | Stock update | `stock-update.yml` Ops - Stock update | 10:00 AM daily | `docs/bots/stock-update.md` |
| ticket-followup | `python run.py ticket-followup` | Ticket follow-up | `ticket-followup.yml` Ops - Ticket follow-up | 8:00 PM daily | `docs/bots/ticket-followup.md` |
| vms | `python run.py vms` | Myntra VMS | `vms.yml` Myntra - VMS report | 5:30 PM daily | `docs/bots/vms.md` |
| weekly | `python run.py weekly` | Weekly review | `weekly.yml` Reports - Weekly review | 10:15 AM weekly (mon) | `docs/bots/weekly.md` |
| work-schedule | `python run.py work-schedule` | Agent work schedule | `agent-watch.yml` Agent - Watch runs + work schedule | after every bot run | `docs/bots/work-schedule.md` |
<!-- /AUTO:workings -->

Gaps the sync found:

<!-- AUTO:gaps -->
- `inv-retry.yml` (OMSGuru - Failed listing retry) belongs to no bot of `run.py`
<!-- /AUTO:gaps -->

## The agent's folder: Drive `BINDAL EXPORTS/AGENT WORK`

Everything the agent works on lives here, kept by portal, the daily reports together (since 29 Oct 2026; moved, so every file
and folder kept its Drive id):

```
AGENT WORK/
  AGENT REPORT WORK SCHEDULE REPORT.xlsx   the agent's reporting sheet (below)
  AGENT LOGS/<OCT-26>/<29-10-26>/          every run's hyper log
  MYNTRA/   MYNTRA DAILY REPORTS/ (up to 15 Nov 2026 only), MYNTRA DAILY RETURN DELIVERY REPORT.xlsx,
            MYNTRA ZERO TD SHEETS/ (MYNTRA ZERO TD UPDATE SHEET.xlsx = the styles to check, MYNTRA ZERO TD SUMMARY SHEET.xlsx =
            times at MRP per style / day / month, <MON-YY>/<dd-mm-yy>/ every check), MYNTRA ADS/ (MYNTRA ADS REPORT.xlsx), MYNTRA SIZE CHART WORKING/, MYNTRA ORDER RETURN REPORTS .../
  AJIO/     Ajio Daily Order Tat Check Working/ (TAT master), Ajio Ads Gap Working/
  DAILY REPORTING/   DAILY SALE REPORT BINDAL/ (SALE REPORT.xlsx, PORTAL SALE REPORT.xlsx), VMS/ (the daily reports in one place)
  GST REPORT/        <YYYY>/GST REPORT <MON-YY>.xlsx (gst; the files put in by hand are in ACCOUNTING/GSTR REPORT/INPUT beside AGENT WORK, only read)
  PORTAL REPORTS/    <MYNTRA|AJIO|FLIPKART>/<YYYY>/<Mon-YY>/<PORTAL> [<ACCOUNT>] ORDER|RETURN|PAYMENT REPORT <MON-YY>
                     every portal's monthly reports, one calendar month each, no sub folders (the name says
                     what it is; PARTIAL = days missing): order + payment reports on the 2nd (portal-reports, made anew on the 15th),
                     return reports by the return analysis on the 10th (replaced by the 15th's fresh second
                     try); the business reporting reads them (core/portal_reports.py)
  BUSINESS REPORTING/ the owner's Myntra sale / return / payment analysis (CONTEXT.md and scripts in it)
  MASTER SHEET/      MasterSheet.xlsx, the one SKU master every working and the chat agent read (core/master_sheet.py): MasterData rebuilt
                     from OMSGuru, historical rows and portal listings at 1 AM (master-sheet), REMOVED LISTINGS, the owner's Master Sku / Fabric Code /
                     Launch Date & Size Count (owner, 24 Nov 2026; the old copies in BUSINESS REPORTING and RETURN
                     ANALYSIS/Supporting are no longer read)
  PENALTIES AND NOTICES/ PENALTIES AND NOTICES.xlsx: every portal's penalties, announcements and ratings, and the bot's memory (notices)
  RETURN RECON/      RETURN RECONCILIATION.xlsx: returns delivered back that the warehouse never booked in, every portal (return-recon)
  ORDER RECON/       ORDER RECON.xlsx, the orders stuck between two steps, portal to delivery or return, by the couriers' scans (order-recon, daily; across portals)
  CLAIMS TO RAISE/   CLAIMS TO RAISE.xlsx, the Myntra and Flipkart claims still inside their 7 days (claims-due, daily; across portals)
  <PORTAL>/ORDERS MASTER/ <PORTAL> ORDERS MASTER <YYYY-YY>.xlsx for MYNTRA, FLIPKART and AJIO: every order of the financial year (orders-master, daily)
  BANK REMIDANCE/    INPUT/ the owner's monthly Tally bank files (read only, never changed), OUTPUT/ BANK MATCH.xlsx (bank-match) beside
                     the owner's own summary
  SPF CLAIMS/        the final SPF master sheets only: AJIO MASTER.xlsx, MYNTRA SPF MASTER.xlsx, MYNTRA SJIT SPF
                     MASTER.xlsx (SJIT / FBM returns and claims, own file: owner, 25 Nov 2026) (owner, 24 Nov 2026:
                     kept only here; core/drive.py spf_master). Their hand inputs stay in Drive SPF/AJIO/input and
                     SPF/MYNTRA/input (MYNTRA_SPF_FOLDER_ID, SPF_MANUAL_DRIVE_FILE_ID, SPF_OMS_DRIVE_FILE_ID)
```

A bot that finds its file by name looks in its portal's folder (`AREA = "MYNTRA"` in the Myntra
workings); the others use Drive ids (`SALE_DRIVE_FILE_ID`, `VMS_DRIVE_FILE_ID`,
`TAT_DRIVE_FOLDER_ID`, `AJIO_ADS_FOLDER_ID`). New agent work goes into the portal's folder, `AGENT WORK/<PORTAL>/<WORKING>`
(owner, 11 Dec 2026: Myntra Ads moved from `AGENT WORK/MYNTRA ADS` to `AGENT WORK/MYNTRA/MYNTRA ADS`); only a working that
spans portals stays at the top.

## The agent's reporting sheet

**`AGENT WORK/AGENT REPORT WORK SCHEDULE REPORT.xlsx`** on Drive is the agent's reporting sheet:
every scheduled task (SR / TASK NAME / TIME / DAILY/WEEKLY / WORK) and, one sheet a month, a box
per day ticked ☑ once that task's run succeeded (red = missed). It is rebuilt from the GitHub run
history after every bot run (`python run.py work-schedule`, `docs/bots/work-schedule.md`). A new
scheduled task, or a new daily step of a working, goes into `TASKS` / `WORK` in
`src/edots/workings/work_schedule/pipeline.py` as well as the worker's `SCHEDULE`. Every bot run's
detailed **hyper log** is kept on Drive in `AGENT WORK/AGENT LOGS/<month>/<date>/`
(`core/hyperlog.py`), not in this sheet.

## Agent context and token use

The owner's TOKEN OPTIMIZATION RULES are in AGENTS.md. Keep PROJECT_CONTEXT.md concise and current;
read task-relevant files, prefer targeted edits, exclude unrelated generated files, and preserve correctness.

## Rules every working keeps

- **Data must never be wrong.** A source that fails, or a month whose source data is incomplete
  (e.g. Flipkart returns older than ~4 months), is left out and named — never shown as zero.
- A blank value never erases an existing cell; one row per order / day; old data is kept. A run
  whose required source returns nothing at all leaves the workbook untouched.
- Inputs come from the portals; a report already generated for the same dates is reused; an old
  one that will not download is asked for again, waited for, and the run carries on.
- Return received (Myntra and AJIO SPF): ERP GRN first, then OMSGuru (only rows whose final status
  is blank), then the manual sheet.
- A hand-run tool brought into the bot stays unchanged (`engine.py`); its port is checked file by
  file against the tool's own output.
- SPF: per-run caps; any failed source turns the run into a dry run; a failed "ticket already
  exists?" check skips that ticket. AJIO tickets / replies only Wed + Sat.
- Myntra: never bypass its reCAPTCHA; never log out of the portal (it ends the bot's session).

R2 app-update storage must stay within the free allowance (owner, 24 Nov 2026). The dedicated
ultron-app-releases bucket is Standard and private. Its app API stops at 2 GB total upload reservations,
10,000 Class A calls and 100,000 Class B calls per UTC month. Stop updates rather than pay overage;
never reset accounting blindly or enable public bucket URLs. Unrelated account use is outside these guards.
See docs/apps/app-updates.md; Cloudflare has no R2 billing cap.

The app and Telegram use one permission-checked agent control service (owner, 24-25 Nov 2026).
Preview must never dispatch or mutate state. App chat uses its claimed job's current account permissions;
changes wait for approval except allowed automatic reports. Runtime schedule revisions are shared with
reporting, not copied into separate client configurations. See docs/apps/shared-controls.md.

The dashboard is the owner's page for everything, code changes included (owner, 23 Dec 2026): docs/apps/dashboard.md. Only the
owner's own tap there (or `/control execute` from an owner chat) merges, takes back or closes a code change; the chat agent
and extra chats are refused.

## Settings and secrets — never in git

- **Public repo**: every workflow runs its bot through `scripts/github/ci_run.sh` (public log = exit code
  only; log + `output/` uploaded AES-encrypted with `ARTIFACT_KEY`; read with
  `python scripts/github/run_output.py <run id>`). Never commit or print logins, cookies or customer data;
  folder / file ids and chat ids live in secrets.
- Local: one `.env` (copy of `.env.example`) + `service_account.json` (Google service account
  `ajio-tat-bot@storied-port-441507-k7.iam.gserviceaccount.com`, Editor on the folders). Ignored by
  git, as are the output folder (outside the source code, `edots/core/paths.py`), workbooks, CSVs, captures, `myntra_session*.json`, `scripts/*.txt`.
- GitHub: repository **Secrets** (logins, Drive ids, `GOOGLE_SERVICE_ACCOUNT_JSON`,
  `GOOGLE_OAUTH_CLIENT_ID/SECRET/REFRESH_TOKEN`, `ARTIFACT_KEY`) and **Variables** (tuning). `SPF_DRY_RUN=0` = AJIO SPF
  posts for real. A blank GitHub variable arrives as an empty string and falls back to the default.
  Variables with no default, also in the local `.env` (the code holds no Drive id, `tests/test_no_ids_in_repo.py`
  checks it; a run without one stops and names it): `AGENT_WORK_FOLDER_ID`, `MYNTRA_OTP_SHEET_ID`, `POD_MASTER_SHEET_ID`, `SMS_SHEET_ID`. The MasterSheet's `STATUS_SHEET_ID` (ACTIVE INACTIVE SHEET) and `COST_SHEET_ID` (merged cost sheet) are secrets.
  Their old values remain in the git history.
- Slikk: secret `SLIKK_MOBILE` (the brand dashboard login number; its SMS code is read from the Phone OTP sheet,
  `SMS_SHEET_ID`), variable `SLIKK_OTP_WAIT_SECONDS` (default 180). The token is kept on the worker (KV `slikk_token`).
- WhatsApp alerts: secrets `CALLMEBOT_PHONE`, `CALLMEBOT_APIKEY` (`integrations/whatsapp.py`, CallMeBot, free for personal use: the owner's own number, text only, no replies). They pass through an outside service, so no customer data or log lines. Telegram stays the main channel. Today: the morning report and the watcher's alerts.
- Cloudflare worker secrets: see `docs/bots/worker-and-dashboard.md`.
- Cloudflare deploy from GitHub (`cloudflare-deploy.yml`, agent action `deploy`): secret `CLOUDFLARE_API_TOKEN`
  (Workers Scripts, D1, Workers KV, R2: Edit) and, for a token that reaches several accounts, `CLOUDFLARE_ACCOUNT_ID`.
- Code changes from the dashboard: optional secret `CHANGE_TOKEN` (a fine-grained GitHub token for this repository only:
  Contents, Pull requests, Workflows), needed only when a change adds or edits a workflow file (`docs/apps/dashboard.md`).
- New Drive files need the owner's OAuth token (the service account cannot create files): `docs/PORTALS.md`.

## Hand-run tools the workings came from (still in their Drive folders)

`RETURN ANALYSIS/main.py` → returns renderer (since 19 Nov 2026 the active bot's customer-return
counts come from Business Reporting's shared builders, using the same archived sources) ·
`SPF/MYNTRA/main.py` → myntra-spf · `SPF/AJIO/main.py` →
ajio-spf (`master_engine.py`) · `AGENT WORK/AJIO/Ajio Ads Gap Working/main.py` → ajio-ads.
