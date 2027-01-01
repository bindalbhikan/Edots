# Project context

Updated: 1 Jan 2027.

- MasterSheet (1 Jan, owner: "the stock date of these SKUs is missing", "dates dd-mm-yyyy, numbers numeric"): a style whose only stock entry is Warehouse 4's
  set-up of 1 Dec 2025 takes that day, one the log does not have takes its mapped style's; every date dd-mm-yyyy, every number a number (`docs/bots/master-sheet.md`).
  A style OMSGuru never had stock of shows its LAUNCH DATE until stock comes (owner; 12 styles); K-19 and QY-1-N2 have neither, blank.
- Calm figures (31 Dec, owner: "KPIs are fully loaded", "order tables wrap too", "no big or bold numbers"): three figures a page and the rest behind More, three cards and one list on a
  portal's first page, ids on one line, figures as large as the text (`docs/apps/dashboard.md`).
- No broken lines (31 Dec, owner: "text wraps too much, mobile too"): short texts, one figure a line on a phone, wide tables as cards, long explanations folded
  (`docs/apps/dashboard.md`, No broken lines). Watch: `/returns` crashed a test browser three times while several ran at once on the 8 GB PC; 15 openings alone never did, old and new version alike.
- Small movements that answer a press (31 Dec, owner: "micro clicks"): done in the shared pieces, `docs/apps/dashboard.md` (How it moves). Open: vibration inside the phone
  app needs the `VIBRATE` permission, so a new app version (the owner's word first).
- The look (31 Dec, owner: "visual hierarchy, 8 point grid, 4 font sizes, layered glass, ambient light"): done for every page through the shared styles, light and dark;
  the rules are in `docs/apps/dashboard.md` (How it looks) and held by `dashboard/test/look.test.ts`. Seen with sample data only.
- Dashboard without clutter (31 Dec, owner: "a good SaaS product, keep only what is needed"): 20 places in the menu became 15, a portal's 12 tabs became 6 (the rest one
  step inside), Today shows only what is needed every day, long parts are folded. No page, figure or address was removed (`docs/apps/dashboard.md`).
- AJIO delay penalty (Rs 150 a piece, only our own delay), AJIO's SLA of 3 PM and the pending orders reminder 30 minutes before each portal's SLA (`sla-reminder`): live
  since 31 Dec; the first scheduled reminders are on 1 Jan 2027.
- Stuck orders (25 Dec, owner: "orders shown as stuck are already in transit"): the list went by OMSGuru's and the portals' old statuses, and most of it was
  unpaid orders. Now the couriers' own scans decide (`order_recon/couriers.py`, `docs/bots/order-recon.md`), the payment step is gone, late but moving
  parcels are counted apart, and what no courier can tell is "not judged". Open: Cocoblu's courier (no tracking we can read); the owner's word on the list.
  Second round the same day, after the auditor found 10 of its 28 wrong: a parcel Flipkart handed to another courier is followed on its new number, a return is
  stuck only by the portal's fresh report and after the courier's usual silence, OMSGuru is asked before a return is listed, open returns of orders up to
  120 days old are on the list, and every parcel not judged is named with its reason (sheet NOT JUDGED).
  27 Dec: the auditor passed the list of 26 Dec (54 orders); then put right: quantity of the stuck pieces only, Myntra's order id for orders older than its
  report, and a courier's call back that the AJIO TAT master holds as a pickup is no pickup.
- Every number counted again (25 Dec, owner: "calculate all numbers again, they are wrong"): recounted from the raw portal files. Right: Myntra's October
  statuses and net, Flipkart's payments of October and November, the bank match, the videos. Put right: AJIO's paid (posted is not cleared), not received (the
  GRN sheet's ITEM ID was not read), in time of Myntra / Flipkart / AJIO, packing videos (7 days counted again), the brief without Slikk, 0 for months with
  nothing due, the amount of a debited return whose item never came, orders never packed and cancelled. Stuck orders and an auditor have threads of their own.
  Second set the same day: AJIO's open returns (on the way and delivered but not here only; settled and cancelled ones apart), Flipkart's not received (the ERP
  books by our own SKU, so both SKUs are compared), AJIO invoices shipped after the GST file's report was saved, Flipkart months filled from the daily Orders file,
  Myntra EXIM named as not in the SPF master, a portal that was not read is a dash on Not received. Third set: OMSGuru's order page is read by its elements
  ("Tag Loop" had been read as the SKU, so pieces received in OMSGuru were called not received by return-recon and AJIO SPF); an item Flipkart's Orders
  report writes twice is one item, its return counts; the units beside a growth are the ones it compares. Fourth set (27 Dec): AJIO's money is put on the
  piece it is for (an IC by its return's challan, a G4 by each line's own invoice value): 102 payment claims became the 5 that are owed. Myntra's
  "received extra" (Rs 2.41 lakh in the summary, 8,321 in the list) was its zone rebate on FBM orders (Rs 22 / 27) and SPF claims it had paid: both are due
  money now, as Flipkart's Protection Fund is; a Flipkart return whose claim is paid leaves "not received" (61 to 55). Blue Dart's "Shipper Instructed To Rto"
  is no pickup (AJIO SPF, AJIO TAT). Fifth set (29 Dec, first live runs, an auditor beside): returns the
  customer never gave back keep the sale's money (AJIO 21 orders, Flipkart 38); Myntra orders Packed for over 45 days are the courier's, not ours to dispatch (12 of 13); an RTO
  the courier never took from us is neither on its way nor delivered back; AJIO's SPF claims paid as one sum are no penalty given back; months of which only cancelled
  orders are known are empty; MAIN's payout of 23 Jun 2025 is no more listed (its orders are counted, their money not known), the one of 16 Sep 2025 is named; the orders master decides
  which long Packed orders are lost. The four orders the
  TAT master held with a false pickup were corrected on 31 Dec (`ajio-tat.yml` with `orders`): Cancelled, no pickup time, no new ticket.
- A place and a logo for each portal (25 Dec, owner: "add the portals apart, Meesho, Amazon, under Amazon Flex and Cocoblu, Nykaa, Snapdeal, and logos of
  all, same quality, size and family"): done on the dashboard, `web/lib/portals.ts`, `web/portals/*.png`, `docs/apps/dashboard.md`. Flex's daily sale is not
  known apart from Amazon (one block in the sale sheet), Snapdeal is not in the daily sale at all. Seen with sample data only. Open: the owner's word on it.
- Dashboard by portal (25 Dec, owner: "arrange it by portal, like a SaaS app; it is all mixed, nobody knows what is for what"): the one Numbers page with
  15 mixed tabs is gone. The menu has a place for each portal (first Myntra, Flipkart, AJIO, Other portals), one group for all portals together (Sale, Stuck orders,
  Returns, Money, Stock) and one for eDots itself; every page says in one line what it is for. A portal's pages read only its own share of the numbers
  (`web/lib/portals.ts`, tested). Old `/numbers/...` addresses lead to the new ones. `docs/apps/dashboard.md`. Open: the owner's word on it.
- Today page (25 Dec, owner: today's orders and Refresh were gone): The day so far was hidden from midnight until the morning brief had read the day.
  It now always stands there with its Refresh button and says when the figures come (`views/day.tsx`). A press of Refresh before the first run is not tried live yet.
- Yearly orders master (24 Dec, owner): new working `orders-master` (1 PM daily, `docs/bots/orders-master.md`) and each portal's Whole year on the dashboard: every order of
  the financial year on one line, a workbook for Myntra, Flipkart and AJIO each, with a SUMMARY by month. Its rules were checked offline on real
  November 2026 files (Myntra DBCC, Flipkart) and 20 months of AJIO. First live run 25 Dec, both years, all three portals read to 23 Dec; its trial showed
  Flipkart returns booked in by AWB alone called not received (fixed, 80503eb). 25 Dec, owner ("too cluttered"): its ORDERS sheet went from 34-45 columns to 17-20
  (`rows.orders()`), no figure changed. Audit of 25 Dec: a booked piece now goes to the line of its own AWB
  first (`return_recon.recon.assign`, both workings), and what no courier has picked up yet is TO DISPATCH, not WITH COURIER (AJIO too). Myntra's days come before its status letter (Apr to Jun 2026
  letters are mixed up; `business_report/myntra._status`, so the business report too), and a packed order no courier took is cancelled, not RTO. AJIO: a return called off or never
  handed over by the customer is no lost piece and no claim. AJIO's newest 90 days of returns are read for the saved months too (October's file, saved
  early, missed returns and credit notes). Audit of 26 Dec: an old In Transit line follows its money (`payment_recon.recon.money`) or is LOST WITH COURIER; a Flipkart return is as
  the newest file has it (`flipkart.windowed_returns`, 90 days of the batch read); Flipkart's new orders stay when only its settlements fail; a lost return AJIO also charged twice shows
  that claim once its ticket is closed. 27 Dec: the couriers are asked about every order out over 20 days (`orders_master.sources.by_couriers`), as Flipkart also paid
  parcels on their way back; their word comes before the portal's old status. Live since 29 Dec. 29 Dec: a Flipkart
  settlement of 0 with no sale in it is no payment, a sale taken back by a negative Sale Amount is taken back (`SALE REVERSED`), and an AJIO RTO the courier never took from us is NOT DISPATCHED;
  a Flipkart item of several pieces counts them all, each state with its own line and money (`flipkart.one_line_per_item`, `returned_units`; the business report too), and the return
  reconciliation's NOT RECEIVED is NOT RECEIVED here. A run that cannot read a part of the data leaves the fuller file on Drive for 2 days (`pipeline.kept`), and a Myntra
  report that comes as an error page is asked for again (`portals/myntra.download`). Open: the owner's word on the
  column list of all master sheets (nothing more is removed before it); Flipkart's ticket ids are in no file of ours.
- Claim window (24 Dec, owner): Myntra and Flipkart take a claim only within 7 days of the settlement. New working `claims-due` (12 PM daily,
  `docs/bots/claims-due.md`) reads the settlements up to today and lists what can still be claimed with its last date; the monthly claim file
  puts what is past it on TOO LATE. Checked by replaying three order months of Myntra MAIN. Open: the owner's word on how an order never
  paid counts (now: from the payout of its delivery day), and Flipkart's own dates on the first live runs.
- Bank match (24 Dec, owner: plan section 9 item 3): new working `bank-match` (7 PM, `docs/bots/bank-match.md`) and Money > Bank match.
  It reads the owner's Tally files (never changes them) and the saved payment reports. Checked on the real October and November 2026 files.
  Open: only the months whose Tally file is in the INPUT folder are matched; Myntra EXIM, Meesho, Nykaa, Amazon, Snapdeal have no payment report.
- GST, TCS and TDS file (24 Dec, owner: plan section 9, item 8): new working `gst`, the 7th, 11 AM, and again the 8th, 3:30 PM (`docs/bots/gst.md`), and Money >
  GST. Checked sheet by sheet against the owner's hand-made reports; the first live run (24 Dec, November) gave the same figures. Open: the files still put on Drive by hand, the accountant's word.
- Fee check and MIS net (24 Dec, owner: plan section 9 item 5, "the fees are in the calculators"): `workings/fee_check/`, made with the
  business report; `mis/fees.py` measures the MIS net on the same payments; Flipkart's rates are saved daily by `flipkart-listing-file`.
  Run live 24 Dec: Myntra's rates back-filled from 1 Jun 2026 and every order month since checked; the MIS measured on five channels.
  Open: Flipkart's first judged orders (rates saved since 24 Dec); AJIO has no rate anywhere.
- Order reconciliation (24 Dec, owner: plan section 9, item 2) is built: `run.py order-recon`, 11:30 AM daily, `docs/bots/order-recon.md`.
  Runs live since 25 Dec; its rules were put right the same day (Stuck orders, above).
- Return reconciliation (24 Dec, `return-recon`, 9 PM daily): returns delivered back that the ERP has no GRN for, every portal; reads only. The 9 AM
  batch now also asks Flipkart for its Returns report. Matching checked on saved Flipkart and AJIO files; check Myntra, EXIM and the other
  channels on the first live run.
- Penalties and notices (24 Dec, owner; plan section 9 item 7): new working `notices` (11 AM daily, `docs/bots/notices.md`) and Money >
  Penalties. First live run 25 Dec: all calls answered; FMCC's Sep-Nov
  months and the slow style ratings are fixed, proven by the next run. 25 Dec: AJIO announcements (its score is only for JIT sellers), Flipkart notifications and open fines added.
  Open: Meesho (no login).
- Reorder list (24 Dec, owner): new working `reorder`, Monday 11 AM (`docs/bots/reorder.md`). Tested on made-up data only. Open: the first live
  run, the owner's lead and cover days (15 / 30 are starting values), `IN PRODUCTION.xlsx`.
- Payment reconciliation (24 Dec, owner): plan.md section 9 item 1 built for Myntra, Flipkart, AJIO: Myntra's return cost corrected, unpaid
  orders estimated, missing payouts apart, claim file, each portal's Payments on the dashboard. Checked on real MAIN files (Apr, May 2025, Sep 2026)
  and AJIO's report; open: the first full `business-report` run, then the owner looks at the missing payouts.
- Plan (24 Dec, owner): seven more reconciliation and finance works, in order, `docs/plan.md` section 9.
- Daily OTP sheet (24 Dec, owner: portal and courier names wrong): names follow the sheet's own list, an unread Xpressbees return takes its
  account's portal, and the Myntra OTP bot inserts its rows (it had written over 11 rows of 20-21 Dec on 22 Dec). The chat answers a day's
  returns with `daily_returns`.
- Today page (24 Dec, owner: "many numbers and analysis missing"): the day so far, Worth a look, channels, stock running out. New keys
  `day`, `stock`, `listings`, `labels`, `flipkart_tat`, `myntra_tat`, `deadstock` fill at each working's next run; `myntra_payment` is shown.
- AJIO SPF raises no ticket while a source is missing (24 Dec): the credit notes gap is fixed (`up_to` in `reports`); the two hand
  sheets' Drive ids (`SPF_MANUAL_DRIVE_FILE_ID`, `SPF_OMS_DRIVE_FILE_ID`) pointed to files that are gone and now name the kept copies.
  Dry run of 24 Dec: no source error, 7 tickets waiting (1 delivery dispute, 6 in transit).
- Morning brief (24 Dec, owner): the 10 AM morning report also has the orders due today and what failed since last evening, and is on
  the dashboard's and app's first page (`brief`); a message Telegram refuses fails the run. Sign out is in the side bar and under More.
- Phone app (24 Dec): the dashboard's own page in a native Android app, live since version 0.2.10 (build 1010); the Flutter project is
  gone. Built, tried on an emulator and published by `phone-app.yml` (`docs/apps/edots-app.md`). Open: a portal's sign-in in the
  app on a real phone. The Workings page has the reports and real run statistics.

- Dashboard (23 Dec, owner: "like Claude Duet, live, all changes from the dashboard"): new page on the same address
  (`docs/apps/dashboard.md`). Username sign-in through the app API, today / needs you, numbers, workings, schedule, chat, code
  changes from words to live, settings. Migration 0020; worker, app API and dashboard deploy together. Open: `CHANGE_TOKEN`
  (owner, only for new workflow files), live / dry-run switches and connectors not in it yet.
  Live and verified 23 Dec: sign-in, overview and conversation used on the real page; the Telegram link and the page are checked
  by every deploy; the first code change went from words to a checked pull request (#15), which waits for the owner's tap.
  Redesigned 23 Dec (owner: "table to table, block to block proper"): every page is made of the same blocks, rows and tables
  (`web/ui/blocks.tsx`), sample data now has the shape of the real numbers. AJIO TAT sends `ours` (late by us or the courier).
  Phones (23 Dec): one entry per phone by device id and code (migration 0021); `/app` always downloads the newest app.
  Portal logins (23 Dec, owner: "Connect directly from the dashboard"): true state per login (D1 `portal_login`, migration 0022,
  written by the login check) and Connect through the eDots add-on for Chrome (`docs/apps/portal-logins.md`). A browser on
  GitHub was tried and dropped (Myntra blocks it; the owner refused it). Looked at live 23 Dec, 7:19 PM: Today names the login that has ended with its Connect button.
  The owner's first real sign-in (Myntra Ads) waited for ever: the add-on could not see Myntra's cookies (no `Secure` mark);
  fixed in add-on 1.1, which the owner has to load once more. Their next sign-in is the proof.
  **Next: `docs/apps/next-parts.md`** (the rest of the live look).
  **GitHub's keys from the dashboard are built (24 Dec)**: Settings > GitHub keys (`docs/apps/dashboard.md`); live and read back
  (132 names, nothing refused). Whether the bot's token may also write shows at the owner's first save; if not, the page says how.
- `tests/test_myntra_calc.py` failed on GitHub only (it relied on the order of a folder listing); fixed 23 Dec.

- Sale report FBF (22 Dec): Flipkart had not published 21 Dec by the afternoon and the bot wrote 0; such a day is now
  blank and named until a later run fills it (sale, `/sale today`, morning).
- Myntra calculator charges (22 Dec, owner): per-style charges (collection cost) are read for every style and priced in; a new
  Myntra charge gets its own column by itself (`scan.charges`, sheet `Style Charges`). Incentive limits are measured per style, a category without an answer keeps its last GT, and SP
  never pays less than the TP between two slabs. All 4 accounts: every priced style equal to the portal (22 Dec).
- Myntra calculator (22 Dec): rows added to MAIN's file shared one array formula range, so Excel repaired the file; fixed
  in `sync_rows` / `own_arrays`, which also puts the old rows right on the next run.

- November business reporting: the December 15 archive held December 10 return snapshots for
  Myntra and Flipkart. AJIO had its December 15 snapshot. Corrected EXIM discovery for business
  and return analysis. Final return figures require coverage through December 14.

- **Rust is out (24 Dec, owner)**: `rust/`, the harness `edots/`, their workflows, the shadow recording in every working and
  the shadow chat are removed; everything runs on Python. Every run's public log still ends with a `measure:` line.

- Morning reports batch (14 Dec, from 15 Dec; tech decision 12 Dec, Phase 1; widened by the owner 14 Dec):
  `reports` at 9 AM asks the portals for every report any working reads: Myntra's daily report jobs (+ the SPF
  windows and one older order month a day), Flipkart's Orders report and AJIO's returns / credit note / order
  reports saved in AGENT WORK/<PORTAL>/DAILY REPORTS; second try 12:30 PM if it failed. No working asks a portal for
  a fresh report any more: morning, Myntra SPF and AJIO SPF moved to 10 AM; SPF masters, TAT, sale, grouping and
  portal sale only read (missing days named, never 0; the 16 Nov "short data -> new report" fallback is gone). Left
  live: AJIO TAT (6 PM pickup times), APIs and lists answering at once, monthly reports, back-fills by hand. Takes
  effect once the Telegram worker is redeployed (target worker); the `myntra-reports` 9:30 run is replaced.

- Business report + return analysis (15 Dec, owner): Myntra workbook opens on GMV (the owner's count: only the order
  month's own returns / RTO off, in transit = Complete); "Routes by All About You" counts as "all about you"; every SKU
  sheet of the return analysis has LAST 12 MONTHS RETURN % after the reasons; on the 15th the return analysis runs at
  1 PM and the business report only after it. Nov-26 rebuilt from the PC on 15 Dec and checked against the return files.
  Open: past months' GMV against MONTH WISE, EXIM payment report (Myntra Nov-26 Net Received "-"), Flipkart's 14 Dec
  returns, `tail_open` checks a file's saved date and not its last return date, logged-out Myntra / Flipkart logins
  leave a portal out while the run still ends OK.

- Return analysis (14 Dec): the 10th / 15th report run moved 2:00 PM -> 9:50 AM IST (cron 20 4, owner); the 7:00 AM
  request stays. Takes effect once the Telegram worker is redeployed (Cloudflare deploy, target worker).

- Business report (14 Dec): MONTH WISE and every sheet now show IN TRANSIT (qty, value) and the value of Cancelled /
  RTO, so Gross = Cancelled + RTO + Customer Return (+ Return Type Pending) + In Transit + Net. all about you Nov-26
  (MAIN, Nov order report of 2 Dec): 2,778 = 165 + 299 + 777 + 274 in transit + 1,263. Verify on the 15 Dec fresh run.

- AJIO SPF speed (13 Dec): the daily run grew 51 -> 74 min (limit 90), the courier pickup check being 57 min of it.
  `ajio_spf/pickup.plan` no longer tracks settled / delivered AWBs and tries "not found" ones weekly (1,210 -> ~560
  AWBs); same COURIER PICKUP on the 13 Dec master. Verify the next 9 AM run's time and its per-courier timing log line.

- P&L per portal (12 Dec): `business_report/pnl.py`, made with every business report (owner approved the simple
  layout: month rows + FY totals, SKU WISE, NOTES). Draft PR; not yet checked on live data (cost coverage, the 90 %
  paid-in-part rule). Ads left out until an order-month ads source exists.

- Dynamic workings (12 Dec): built 25-26 Nov (run_adhoc sandbox, send_file, codechange). Its end-to-end sandbox test
  was skipped on GitHub (no image pulled); the Tests workflow now pulls ubuntu:24.04 and requires it. The sandbox
  passes setup-python's LD_LIBRARY_PATH (mounted Python folders only). Verified locally in Docker 12 Dec.

- Flipkart calculator: FBF and NON_FBF use separate national quotes on both pricing sheets.
  On 2 Dec the Drive workbook was verified by checksum. All 292 independent quotes matched,
  with 6,129 TP TO SP rows and 6,622 SP TO TP rows checked.
- Flipkart Final TP (bank settlement) is manual. The 8 AM job is disabled in the worker schedule, and Telegram keeps `/fkprice` and `/fkprice dry`.

- Daily sale RETURN (30 Nov): filled from the Daily OTP sheet's RETURN rows (COUNT per day and block) into blank
  RETURN cells only (sale/returns.py); hand-typed numbers kept, differences named. Verify on the 1 Dec 3:30 PM run.
- Zero fill (8 Dec): the sale report's blank GROSS / RETURN / Cancel cells of the report days get 0, except failed or
  uncovered sources (SaleWorkbook.zero_fill); the VMS run counts blank days of this and last month again, blank cells
  only (VmsWorkbook.blank_days). Verify on the 8 Dec 3:30 PM sale and 5:30 PM VMS runs.

- Daily sale discovers new marketplace columns from the OMSGuru channel catalog and includes them in workbook totals, Telegram and dashboard summaries.
- Run watcher uses Cloudflare Workers AI and checks log severity. Daily sale summary workflows launched from the app use the control event to deliver the result to the requesting user.

- Active checkout (owner, 5 Dec 2026): Google Drive G:\My Drive\BINDAL EXPORTS\AGENT\AGENT-ULTRON-BINDAL; D:\ULTRON is no longer worked in. Read AGENTS.md first.
- eDots: seller-neutral agent core, seller workings, Cloudflare operations worker, app API and the Android app (the dashboard's page + Kotlin).
- Active (27 Nov): MasterSheet = the owner's OMSGuru mapping tool same to same (master_sheet/legacy.py, reading via
  xlcompat.py/calamine). Owner rule: in OMSGuru's export -> stays in MASTER DATA (parked no-size rows too); not in it ->
  REMARK UNMAPPED; nothing else (build.py/portal.py, INFERRED BRAND, NEED DATA, UNMAPPED/REMOVED sheets removed).
- Verified: on 26 Nov inputs the port gives the old tool's 167,079 MASTER DATA + 92,692 PORTAL COMBINED rows cell for
  cell; +944 parked rows, 27,978 UNMAPPED. Owner's sheets keep merges (write_sheets merges=); FABRIC CODE's 71
  merges (194 fabric codes) restored from the owner's 24 Nov Drive version.
- Base: the Drive MASTER DATA is reset to the old tool's MasterSheet (26 Nov 12:17 run) with `--base` / `--sheets`.
- Durable implementation notes: .serena/memories/workings/core.md; product docs: docs/bots/master-sheet.md.
- MasterSheet (3 Dec): runs failed since 29 Nov on the MASTER SKU sheet's renamed columns; pipeline.py reads both sets.
  REMARK now UNMAPPED / INACTIVE / blank (mapped under another channel of the portal); channels Disabled in OMSGuru get
  no new rows. No-upload run OK: 120,728 listings, 141 UNMAPPED, 6,563 INACTIVE, 22,835 not added.
- MasterSheet fresh files (3 Dec): Flipkart listings, AJIO's inventory Excel per brand, Myntra listings + style lists (colour) read from
  the portals each run and saved in PORTAL SHEET; AJIO's Brand comes from its brand file. By hand still: Amazon, Meesho, Nykaa, Cocoblu, Snapdeal.
- MasterSheet REMARK (3 Dec): UNMANAGED = on OMSGuru's UnManaged tab (192 rows; 2 UNMAPPED left); PORTAL COMBINED removed.
- New Myntra accounts (3 Dec): VMS and the daily sale map them from OMSGuru's channel list (EXIM: own columns). VMS scans read to the last page.
- MasterSheet (3 Dec): MASTER SKU (SIMILER tab), fabric codes and the STATUS column come from the owner's Google ACTIVE INACTIVE SHEET each run; SKU prefixes
  only as approved (APPROVED_PREFIXES); a row without a SKU takes OMSGuru's. COST (after MASTER SKU) from the merged cost sheet by Drive id.
- Stock update (3 Dec, `stock-update`, 10 AM daily): the last run's stock out of OMSGuru's READY-STOCK rack, then MASTER-SKU.xlsx in (docs/bots/stock-update.md).
  1 piece out and in tested live; the owner's 3 Dec upload is seeded as the first "last stock". Check the 4 Dec 10 AM run.
- MasterSheet (3 Dec): MASTER DATA's column order is the owner's: read by name, written back in the sheet's own order.
  LF-1 = FS-1 and three supplier codes are in SAME_STYLE.

- 31 Dec 2026: `sku-map` (OMSGuru listings without a SKU) and `myntra-listing` (Myntra listing sheets) built, status / list runs verified live;
  neither has uploaded anything yet: the first upload of each is the owner's. Myntra support ticket (plan E6) waits for the owner's choice of sign-in.
