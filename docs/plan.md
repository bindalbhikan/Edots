# eDots (Bindal ops agent) — plan and status

Status of 1 Nov 2026. The original plan of 20 Oct 2026 (Claude API Tool Runner, Opus, about
$50–80 a month) was replaced by what was actually built: the free Cloudflare Workers AI model
(`@cf/openai/gpt-oss-120b`, `[model]` in `agent.toml`) through the Telegram worker's `/api/ai`, on
GitHub Actions; no paid model API. 22 Nov 2026: any provider with a key (Anthropic, OpenAI, Google
AI Studio, NVIDIA, Groq) is auto-selected first, Workers AI stays the free fallback, the memory moved to D1
and the app gained a control panel (`docs/bots/agent-models.md`, `docs/apps/app-api.md`). Code fixes use Claude Code on the owner's subscription, with Gemini CLI on the free
Gemini API key as fallback (`ci-fix.yml`). What comes next is in `docs/SCALING.md`. Every working and its run times:
`docs/CONTEXT.md` (generated from the code).

24 Dec 2026 (owner: "remove 100% rust"): the Rust port of the workings and the Rust multi-agent harness are dropped;
everything runs on Python (`docs/edots/README.md`).

## 1. What the agent is for

The bots used to only run a command and say "failed". eDots works like an e-commerce operations
manager: it reads each run's result, catches wrong data or failures, explains the cause, retries a
passing failure, answers the owner's questions on Telegram, and asks before anything large or
irreversible.

## 2. The three parts

| Part | What | Status |
|---|---|---|
| 1. Watch | after every bot run: read the log, compare with earlier runs, alert with cause + next step; silent when fine | ✅ `agent-watch` (`src/edots/agents/watch.py`) |
| 1. Auto-retry | a failed first attempt on a known passing cause (portal timeout, 5xx, connection reset) is rerun once by itself, Telegram told | ✅ `[watch] retry` / `retry_when` in `agent.toml` (1 Nov 2026) |
| 2. Chat | plain text to the Telegram bot → the agent reads with its tools and answers | ✅ `agent-chat` |
| 3. Approvals | Approve / Reject buttons; only an Approve starts the action, from a fixed list | ✅ worker `/api/approval`, `AGENT_ACTIONS` = `agent.toml [actions]` |
| 3. Dynamic workings | the agent writes a Polars script for a request no working covers, runs it in a locked sandbox on copies of saved data and sends the file to the same chat (Telegram and app); `codechange` makes it permanent as a PR | ✅ `run_adhoc`, `send_file`, `code-change.yml` (25 Nov 2026; `docs/ARCHITECTURE.md` Dynamic workings) |
| 3. Code-fix PRs | on a failed AJIO / Myntra SPF run Claude Code (fallback: Gemini CLI, 1 Nov 2026) proposes a fix PR, never merged by itself | ✅ `ci-fix.yml` (31 Oct 2026) |
| 3. What ran / was missed | every scheduled task ticked per day | ✅ Drive work-schedule sheet (`work-schedule`); a weekly "what failed / was fixed" message is not built |
| 4. Cross-platform control app | The dashboard's page in a native Android app (24 Dec 2026, `docs/apps/edots-app.md`); before it a Flutter app | ✅ Live username auth/API, secure sessions and Android SMS/Agent mode migrated (23 Nov); private in-app chat connected (24 Nov), with central permission-checked controls shared by app/Telegram (25 Nov). Native runtime checks still require devices (`docs/apps/edots-app.md`) |

23 Dec 2026: the **dashboard** is the owner's page for everything (`docs/apps/dashboard.md`): today and what needs the owner, the
numbers, start / stop / rerun, schedule, one conversation, what may start without asking, settings, and code changes from
words to live with one tap. GitHub's secrets, variables and live / practice switches: Settings > GitHub keys. Not in it yet: the eDots connectors screen.
What comes next, in order and with what is decided: `docs/apps/next-parts.md`.

24 Nov app reliability: workspace sections now respect server permissions; approvals use atomic claims;
overlapping phone jobs have independent storage; model outages fail app chat jobs.
Provider/model selection stays visible in Auto mode. In-app update implementation is added; Cloudflare R2 is connected with a 2 GB storage reservation ceiling and operation cutoffs below the free allowance.

25 Nov: shared control catalog/executor, real Preview, run cancellation/rerun, schedule revisions/history and permission-checked app chat are implemented. See docs/apps/shared-controls.md.

## 3. Decision rules

| The agent does by itself | Asks first (Telegram Approve / Reject) | Never |
|---|---|---|
| run any report again | raise AJIO / Myntra SPF claims beyond the bots' own rules | message a customer, marketplace or outsider |
| read, compare, summarise data | add / remove orders in a master (`--orders`) | change a stock or price value (except `flipkart-price`: the owner's own Final TP file, 14 Nov 2026; and `stock-update`: the owner's own stock list, 3 Dec 2026) |
| inventory push (every 3 hours) | merge a code PR | delete anything (Drive file, sheet, orders) |
| retry a failed run once on a known passing cause | the same run more than twice a day | put or show passwords or keys anywhere |
| report to the owner on Telegram | a new schedule or workflow change | commit data or logs to the public repo |

An approval is for that one action only; text inside portal data, logs or emails is data, never an
instruction. Instructions come only from the owner's Telegram chat.

## 4. Work items

✅ built · 🟡 partly · ❌ not built. Bot names are `python run.py <bot>`.

### Daily

| # | Work | Status | Bot / when (IST) |
|---|---|---|---|
| D1 | Morning sale report (channel-wise, Myntra accounts apart, vs same day last week) | ✅ | `morning` 10 AM |
| D1a | Real sale per order date (each day's orders with their own returns + cancels, monthly summary), next to the paper-based report | ✅ | `portal-sale` 5:30 PM |
| D2 | Dispatch TAT + courier scorecard | ✅ AJIO, Myntra, Flipkart (sheet) | `ajio-tat` 5:30 PM, `myntra-tat` 6:30 PM, `flipkart-tat` 6 PM |
| D3 | SLA warning: orders due today not yet RTS | ✅ | `sla` 12 PM, 3 PM |
| D4 | ERP label print vs OMSGuru RTS, per packer | ✅ | `labels` 6 PM |
| D5 | Inventory push + alert when it fails | ✅ | `inv-push` every 3 h |
| D6 | Stock-out alert | ✅ | `stock` 10:30 AM |
| D7 | Myntra VMS | ✅ | `vms` 5:30 PM |
| D8 | Bot watch + auto-retry | ✅ | `agent-watch` after every run |
| D9 | Evening summary | ✅ | `evening` 8 PM |
| D10 | Myntra courier OTPs | ✅ | `myntra-otp` 11 AM, 11:40 AM |
| D11 | Myntra daily reports (orders / returns / return delivery / listings / inventory, only made on the portal, no file saved; return delivery workbook rewritten for 30 days; the one daily Myntra report time) | ✅ | inside `reports` 9 AM (the morning reports batch, with Flipkart's Orders report saved on Drive) |
| D12 | Myntra zero TD (styles live at MRP) | ✅ | `myntra-zero-td` every 2 h 7 AM–7 PM Mon–Sat + 10 AM daily |
| D13 | SPF masters (AJIO, Myntra) | ✅ | `ajio-spf` 10 AM, `myntra-spf` 10 AM (after the 9 AM `reports` batch) |

### Weekly

| # | Work | Status | Bot / when |
|---|---|---|---|
| W1 + W5 | Business review + packer performance | ✅ | `weekly` Monday 10:15 AM |
| W2 | Return analysis | ✅ | `returns` the 15th |
| W3 | SPF claims (raise, received, rejected, why) | ✅ | `ajio-spf` (tickets Wed + Sat), `myntra-spf` (PPMP; SJIT / FBM in transit through the new SJIT tool since 25 Nov 2026, live with `MYNTRA_SPF_SJIT_TICKETS=1`) |
| W4 | Courier scorecard: AJIO, Myntra | ✅ | `ajio-tat`, `myntra-tat` |
| W4 | Courier scorecard: Flipkart (on-time pickup %) | ❌ not built: Ekart gives status only; the sheet (`flipkart-tat`) has SLA + Ekart pickup status. Official `shipment_pickup_complete` notifications expose an event timestamp (docs checked 7 Nov); registration, timing semantics and coverage still need validation (`docs/knowledge/flipkart-seller-api.md`) | |
| W6 | AJIO ads / TOT gap | 🟡 monthly only (`ajio-ads` the 3rd, 5th if missed); a weekly view needs the SRM statement mid-month | |
| W7 | Listing health | ✅ | `listings` 11:30 AM |
| W9 | Myntra ads report (spend, ROI per style / campaign / placement, wallet) | ✅ (9 Dec 2026) on the owner's saved login; TACoS in the MIS still open; keyword / search-term report waits for a keyword-targeting campaign (10 Dec 2026: every ad group is Auto Targeting, nothing to report) (`docs/knowledge/myntra-ads.md`) | `myntra-ads` 11 AM daily |
| W10 | Myntra monthly payment per account to Telegram (owner, 10 Dec 2026) | ✅ (10 Dec 2026) payment-history per account, MAIN Nov checked against the portal | `myntra-payment` 9 AM on the 3rd |
| W12 | Reorder list: what to make, which size, how many (owner, 24 Dec 2026) | 🟡 (24 Dec 2026) built, first live run still to be checked; the owner's making days and the pieces already being made are open (`docs/bots/reorder.md`) | `reorder` Monday 11 AM |
| W13 | GST, TCS and TDS file for the accountant (owner, 24 Dec 2026) | 🟡 (24 Dec 2026) built, the numbers checked sheet by sheet against the hand-made reports of Sep to Nov 2026, the first live run (November) the same; Myntra's GSTR, Meesho, Nykaa, Amazon, Snapdeal and SJIT files are still put on Drive by hand (`docs/bots/gst.md`) | `gst` 11 AM on the 7th, 3:30 PM on the 8th |
| W11 | Myntra monthly expense: invoices merged to PDF per account + yearly summary workbook (owner, 11 Dec 2026) | ✅ (11 Dec 2026) Invoicer list + PDFs per account, Nov 2026 run locally (86 documents) | `myntra-expense` 9 AM on the 7th |
| W8 | Marketplace notices / penalties / rating drop | 🟡 built 24 Dec 2026 (`notices`, `docs/bots/notices.md`): penalties of AJIO, Flipkart and Myntra, announcements of all three, Myntra and Flipkart tier and ratings (AJIO's score is only for JIT sellers). Live since 25 Dec 2026. Open: Meesho (no login) | |

### Monthly

| # | Work | Status | Bot / when |
|---|---|---|---|
| M1 | MIS for the MD | 🟡 net after commission and shipping built 24 Dec 2026 for Myntra, Flipkart and AJIO, from what they really charged (section 9 item 5); first real one on 2 Jan 2027 | `mis` the 2nd, 11 AM |
| M2 | Payment reconciliation (settlement vs delivered orders) | 🟡 built with the business report (12 Dec 2026, `docs/bots/business-report.md` > Payment reconciliation): per order line what the portal should pay against what it paid, claim file and dashboard page (24 Dec 2026, section 9 item 1); check its first real run before a claim goes to a portal | `business-report` after `portal-reports` |
| M3 | Return analysis (full month) + SPF month | ✅ | `returns` the 15th |
| M7 | Flipkart listing file daily (price, settlement, stock) to Drive | ✅ (14 Nov 2026); Flipkart's own .xls needs a capture of its Download click | `flipkart-listing-file` 11 AM daily |
| M8 | Myntra TP / SP calculator per account, automatic (the owner's PRICING/MYNTRA CAL V2 tool) | ✅ (8 Dec 2026: the owner's V2 code run as is, inputs fetched automatically); FMCC without anchors / TP events until its login may read Recommendations | `myntra-calc` 2 AM daily |
| M6 | Flipkart settlement to the owner's Final TP | ✅ (14 Nov 2026); TP ↔ SP calculator workbook per brand + category ✅ | `flipkart-price` on request, `flipkart-calc` Monday 7 AM |
| M4 | Dead / slow stock | ✅ | `deadstock` the 1st, 11 AM |
| M5 | Next month's plan | ✅ | inside `mis` |
| M9 | P&L per portal, by order month and financial year, with SKU wise profit (owner, 12 Dec 2026) | 🟡 built with every business report (`business_report/pnl.py`); ads not in it yet (no ads report by order month); not yet checked on live data | `business-report` |

### On demand

| # | Work | Status |
|---|---|---|
| E1 | Bot / portal failure: cause, retry, fix PR | ✅ `agent-watch`, `ci-fix.yml` |
| E2 | One order's full story (OMSGuru + portal + courier + ERP) | ✅ `agent-chat` tools |
| E3 | Add orders to a master (`--orders`) | ✅ with approval |
| E4 | Inventory push now | ✅ `/invpush` |
| E4b | Daily ready stock in OMSGuru (yesterday's out, today's in) | ✅ `stock-update`, 10 AM |
| E4c | Ready stock order tracking (orders of the ready stock styles, status kept up to date) | ✅ `ready-stock-orders`, 10:01 AM |
| E5 | Sudden drop alert (sale down > 40 %, cancels / returns up) | ✅ inside `morning` |
| E6 | Myntra Seller Support ticket for any issue from a Telegram / app message (owner, 12 Dec 2026), one per account asked, with approval | ❌ not built: tried on 31 Dec 2026: the saved portal login does not open the helpdesk, it needs its own sign-in (accounts.myntra.com), owner to choose how; the form is known (`docs/knowledge/myntra-partner.md`, Seller Support tickets) |
| E7 | OMSGuru listings without a SKU mapped from a list (owner, 31 Dec 2026) | ✅ `sku-map`; the first live upload waits for the owner |
| E8 | Myntra listing sheets: status of every upload, upload from Drive with approval (owner, 31 Dec 2026) | ✅ `myntra-listing`; the first live upload waits for the owner |

## 5. What the agent will not do, even as manager

- Change a price, discount or stock value by itself (it suggests; the team changes it). Two exceptions:
  `stock-update` puts the owner's own stock list (Drive) into OMSGuru's ready stock rack and takes it out the next day;
  `flipkart-price`: it sets Flipkart settlements to the Final TP the owner puts in Drive, within Flipkart's limits.
- Message a marketplace, customer or courier outside the bots' fixed flows (AJIO SPF / pickup
  tickets follow their own rules); it drafts instead.
- Give orders to the team; packer reports go to the owner only.
- Move money.

## 6. Business reporting (Drive AGENT WORK/BUSINESS REPORTING)

- Myntra sale / return / payment analysis Apr-25 to Sep-26: built by hand (the folder's scripts), repaired 1 Nov 2026 as .xlsb.
- Flipkart sale / return analysis Feb-26 to Oct-26: `src/edots/workings/business_report/flipkart.py` (1 Nov 2026), without values / payments until the Settled Transactions back-fill is in; then rebuilt.
- Monthly updates from PORTAL REPORTS (Myntra, Flipkart, AJIO) are built: `business-report` follows
  portal and return exports. Since 19 Nov 2026 Return Analysis reuses the same order-line builders
  for matching customer-return quantities, including yearly revalidation of old saved months.
- Simple P&L per portal (12 Dec 2026): `<PORTAL> P&L <MON-YY> TO <MON-YY>.xlsx` next to each analysis, from the same
  order lines (`business_report/pnl.py`, `docs/bots/business-report.md`).

## 7. Open — needs the owner

- [ ] `MIS_RATES`: commission % and shipping per unit of Meesho, Nykaa, Amazon and Snapdeal (for M1 net figures; Myntra, Flipkart
      and AJIO are measured on their own payments).
- [ ] `docs/SCALING.md` section 9: Phase 1 now?, VPS / always-on PC, when seller-neutral workings,
      repo per seller, monthly budget ceiling.
- [x] M2 / W8: wanted (owner, 24 Dec 2026), section 9 items 1 and 7. W8 is built (`notices`).
- [ ] Section 9: the agreed rate cards (item 5), where the monthly Tally bank file is kept (item 3), the accountant's format (item 8).
- [~] Myntra Seller API V4 (`docs/knowledge/myntra-seller-api.md`, client `portals/myntra_api.py`): base
      `api-integration.myntra.com` confirmed; we **borrow OMSGuru's token** rather than call `generate_token`
      (decided 7 Nov). Order reads tested live (getOrderList, order, packet, invoiceDetails). Still open:
      (a) wire order reads into a working (SJIT/TAT) to drop the report-job cooldown / stale copy;
      (b) returns / inventory / payments return 403 with the borrowed token — get a scoped token (separate
      eDots credentials from Myntra, or OMSGuru enabling the scope); (c) refresh `MYNTRA_API_ACCESS_TOKEN`
      from OMSGuru when the 30-day token nears expiry.

## 8. Open — engineering

- **eDots app:** live authentication, secure sessions and Android SMS/Agent mode migration are built;
  private read-only agent chat is connected. Native background/reboot parity still needs device validation.
  Generic agent tool execution adapters remain unconnected (`docs/apps/edots-app.md`, `docs/apps/app-api.md`).

- Browser: `browser_read` (Patchright, public pages, read-only) is built. Logged-in portal pages are
  not: decide which work needs them first; a tool that clicks or changes something must go through
  `propose_action`.
- Section 9 (reconciliation and finance, with M2 and what is left of W8), W4 Flipkart pickup times, W6 weekly ads.
- Seller-neutral workings (Phase 3 of `docs/SCALING.md`).
- **Libraries, best-in-class** (owner, 16 Nov 2026): one change at a time, each with its page and status in
  `docs/libraries/` — 1 ruff ✅, 2 uv ✅ (everywhere since 22 Nov 2026), 3 pyright 🔧 (core; workings next), 4 tenacity ✅,
  5 pydantic ✅, 6 Polars ✅ (22 Nov 2026: every working; pandas out), 7 DuckDB + Parquet ⏳, 8 httpx ✅, 9 selectolax ✅, 10 small ones ✅, 11 Flutter: out since 24 Dec 2026 (the app is the dashboard's page + Kotlin),
  12 no openpyxl 🔧 (owner, 22 Nov 2026: ~25 files left, the SPF engines the biggest).
  Open, in order: openpyxl out working by working; DuckDB + Parquet for PORTAL REPORTS; pyright over `workings/`.
- **Centralise** (owner, 16 Nov 2026): what every working repeats, moved to one place step by step, `docs/CENTRALISE.md`
  — 1 portal logins (`workings/core/clients.py`) ✅, 2 retries ✅ (`core/retry.py`), 3 one Telegram module ✅, 5 table helpers 🔧 (`workings/core/tables.py`), 6 xlsx writer 🔧 (`workings/core/xlsx.py`), 7 Drive paths ✅ (`agent_folder`); next run summary, Myntra ReportJobs, settings.

OMSGuru failed inventory retry runs daily at 10:15 AM and 3 PM IST via inv-retry.

## 9. Reconciliation and finance (owner, 24 Dec 2026)

Planned in the owner's order; what is built is under "Today". No order counts or rupee totals in this
public file: they are in each portal's PAYMENT RECON workbook on Drive.

| # | Work | Today | To build | Needs |
|---|---|---|---|---|
| 1 | Payment reconciliation, done properly | 🟡 built 24 Dec 2026 for Myntra, Flipkart and AJIO: amounts right, claim file, dashboard page (each portal's Payments, and Money > To claim). Myntra and Flipkart claims by their last date, 7 days after the settlement, looked for every day (`claims-due`, 12 PM, `docs/bots/claims-due.md`) | check the first live lists with the owner; the other portals | each one's payment report |
| 2 | Order reconciliation, daily | 🟡 built 24 Dec 2026 (`order-recon`, 11:30 AM, `docs/bots/order-recon.md`): Excel, Telegram, dashboard "Stuck orders". 25 Dec 2026, owner ("orders in transit are shown as stuck"): the couriers' own scans decide, and unpaid orders are no longer in it | the owner's word on the new list; Cocoblu's courier has no tracking we can read | |
| 3 | Bank match | 🟡 built 24 Dec 2026 (`bank-match`, 7 PM when a file is new, `docs/bots/bank-match.md`): Myntra, Flipkart and AJIO payout by payout against the Tally bank files; Excel, Telegram, dashboard "Bank match". Checked on the real October and November 2026 files | the portals without a payment report (their money is shown as received, not checked) | the Tally files of the other months in the INPUT folder |
| 4 | Return reconciliation | ✅ `return-recon`, 9 PM daily: every portal, workbook, Telegram and dashboard (`docs/bots/return-recon.md`) | check the first live runs (Myntra, EXIM and the channels read through courier tracking were not run before) | |
| 5 | Fee check | ✅ built and run live 24 Dec 2026 with the business report (`docs/bots/business-report.md`, Fee check): Myntra and Flipkart against their calculators' rates by day, workbook, Telegram, each portal's Payments; the MIS net figures use it | Flipkart is judged from its first saved day (24 Dec 2026) on: look at it when those orders are paid | a rate for AJIO's margin; a payment report and rates for the other portals |
| 6 | Reorder list | 🟡 `reorder` is built (W12, `docs/bots/reorder.md`), not run on live data yet | check the first live list | the days a style takes to make; the pieces already being made |
| 7 | Penalties and notices | 🟡 `notices` built 24 Dec 2026: daily 11 AM, Money > Penalties | Meesho | a Meesho login |
| 8 | GST and TCS / TDS file | 🟡 `gst` is built (W13, `docs/bots/gst.md`): the owner's hand-made GST REPORT sheet for sheet, with a portal wise, GSTIN wise and TCS / TDS summary | downloading the hand-made report's portal files by itself (no API call known yet) | the accountant's word on the format |
| 9 | Yearly orders master | 🟡 built 24 Dec 2026 (`orders-master`, 1 PM daily, `docs/bots/orders-master.md`): every order of the financial year on one line, a workbook with a SUMMARY for Myntra, Flipkart and AJIO each, dashboard "Orders master"; first live run 25 Dec, both years | the owner's word on the files | Flipkart's ticket ids; a payment report for the other portals |

**Item 1, before any of its lists goes to a portal:**

- [x] **Unpaid orders carry an amount** (Myntra, Flipkart), estimated from the sale value and marked so.
- [x] **Myntra's total**: the cause was the recon's own rule, not Myntra: it kept commission and taxes as a cost of a return, though
      Myntra gives them back. Not, as first thought, returns still to be deducted (`docs/bots/business-report.md`, Myntra returns).
- [x] **A payout missing from the payment reports** is named apart from single unpaid orders and is never in the claim file.
- [ ] **Portals not covered**: Meesho, Nykaa, Amazon, Snapdeal. They come after the three above are right; each needs its payment report first.
- [x] The dashboard page and the claim file. A claim is sent only with the owner's approval (section 3).
