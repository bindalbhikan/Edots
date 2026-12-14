# Shadows: Flipkart, sale and business report workings

`crates/ultron-sales` holds the Rust ports of the Flipkart, sale and business report workings. Each runs in
**shadow** next to its Python bot: Python stays production; nothing here sends, writes to a portal or Drive, or
changes a run's exit code. The owner decides when a bot moves to Rust, once its shadow runs match.

## How a shadow run works

1. The bot's workflow sets `RUST_SHADOW=1` (off when the repo variable `RUST_SHADOW` is 0) and downloads the newest
   prebuilt `ultron` (`.github/actions/rust-shadow`, the `rust-*` pre-release of `Dev - Rust release`).
2. The Python run records what its rules read and what they answered with
   `src/ultron/workings/core/rust_shadow.py` (`start(bot)`, `put`, `add` for one entry per portal, `now`,
   `settings`, `save`) into
   `output/shadow/<bot>/bundle.json`. A table is `{"columns", "dtypes", "rows"}`, a time
   `"YYYY-MM-DD HH:MM:SS.ffffff"`, a NaN `"nan"`; a dict whose order matters is recorded as `[[key, value], ...]`. Recording never
   stops a run: a failure logs a warning and turns recording off.
3. After the run, `scripts/github/ci_run.sh` runs `ultron shadow <bot> --dir output/shadow/<bot>` for every bundle
   (Myntra bundles go to `ultron myntra`, AJIO TAT has its own step). The public log shows only check names and
   counts; every difference, with the values, is in `output/shadow/<bot>/diff.json` inside the encrypted output.
   Exit 0 = same as Python, 1 = differences, 2 = no shadow in this build.

## Workings

| Bot | What the Rust shadow reruns | Checks | Tested against |
|---|---|---|---|
| `morning` | the channel table (order, the 4-character change cells), the cancels line, the sudden-drop alerts, the whole Telegram text (the model's lines taken as Python wrote them) | table and alerts, Telegram report | 3 whole Python runs (busy day with every kind of line and alert, a quiet day, FBF and SJIT failing) |
| `flipkart-tat` | the AJIO TAT rules on Flipkart's orders: skip list, AWBs to track, report build, Flipkart SLA deadline per invoice, merge, tracking, status, Telegram summary | skipped orders, AWBs tracked, as of, master cell by cell and row order, merge counts, summary counts, Telegram report | a whole Python run on made-up orders (complete, open, pending replaced by invoice, kept, missing and broken SLA dates, Ekart scans, a tracking failure) |
| `flipkart-calc` | each calculator answer read into fee parameters (the profile's national split, fees by key with a repeat's last value, product GST told by the TCS, commission rounded to 0.1%), the listings grouped by brand, category, package (sizes as Python's `.15g`) and profile, each group's fee slabs, the fee breakdown checked against the payout at every price, the lowest SP reaching each TP, the price slab, TP TO SP and SP TO TP tables, the reverse SP check and the Telegram message; the workbook's formulas are not compared | calculator answers read (every 100 rupees), price slabs, fee breakdown checks, profiles, TP TO SP rows, SP TO TP rows, Telegram report | a whole Python run on a made-up calculator (logistics fee and commission slabs, a fixed fee that steps up, FBF pick and pack, a payout Rs 1 off now and then, an answer for another price, a group with no national split, sizes that print long, a missing brand) and Final TP file (lower-case FSN, a half-rupee TP, a repeat, an FSN not listed), prices read from 100 to 600 |
| `flipkart-price` | the Final TP run replayed on the recorded answers: listings matched to the Final TP file (no price, at TP, not live), this part's share (CRC-32 of the listing id), every step (+20% / -30% limits, two increases a day, the reverse calculator, the forward search and the nearby tries in a fee-slab gap, the Rs 109 floor, the 90% discount limit), each refused update read (a listing's own 10% limit retried at 9.68%, "2 times a day", no reason, a failed call), the Steps and Listings sheets and the Telegram message; every calculator call and settlement update is answered from the recording, never asked of Flipkart | FSNs not live, counts, calculator calls, settlement updates, Steps sheet columns, Steps sheet, Listings sheet, Telegram report (a run of one part) | a whole Python run on a made-up Seller Hub (a fee slab gap at Rs 300 and settlements that skip every fifth rupee, a NOT_POSSIBLE and a missing reverse answer, steps up to the day's limit and down to the Rs 109 floor, a TP under 10% of the MRP, refusals of each kind, an FSN at TP, one listed twice, one not live), and a dry run of part 2 of 3 |
| `flipkart-listing-file` | each listing's row from Seller Hub's listing and stock answers (status names, Category falling back to the vertical, the discount rounded to 4 places, own / reserved / FBF stock sums with counts as text, shipping days, the first package's size, deactivation and archival reasons each once, the product link), the sort (status, brand, category, SKU; an empty value last) and the Telegram message (counts per status, stock, out of stock among the active, states read short) | columns, listing rows, row order, Telegram report | a whole Python run on made-up listings in every state (one state read short, a listing that moved state while reading), stock with counts as text, missing prices and packages, a zero MRP, a discount that is an exact tie at the 4th decimal, repeated and blank reasons, no category name, no brand |
| `business-report` | per portal (Myntra, Flipkart, AJIO): the payment recon (what each line should get by its status, due date to the latest payment, the problem chain, AJIO's returns the RTV report missed, left-out and no-value lines) and the P&L (style and cost per line, months left `-` and why, financial-year totals, SKU wise, styles without a cost); Polars' `round(2)` copied (x * 100, a half to even) | per portal: recon summary, problem list (rows in any order), left out, Telegram line; P&L months, months left -, year totals, SKU wise, styles without a cost | 4 whole recon + P&L runs on made-up lines (every SHOULD GET and PROBLEM rule, money taken back, returns not back, NaN values, unknown and part-paid months over two financial years, a portal with no value, payment or cost) |
| `portal-sale` | per source (Myntra, Flipkart, AJIO): the order-date counts (GROSS, RETURN, CANCEL per day and block: Myntra's RTO, return and status F rules, AJIO's RTV lines without cancelled pickups or repeats); the cells each source writes into the month sheets and the notes it adds (covered days, a source left out, the Flipkart latest-days notes); the Telegram month table from the written cells (known days only, `*` and `Total*`, the days not known named) | report counts per day and block, notes after each source, month cells written, Telegram report | a whole Python run on made-up reports over two months (Myntra in two files, Flipkart covered to 10 Dec with its latest days stubbed, AJIO covered to 9 Dec with a wrong weekday, a blank order no, a cancelled pickup, a repeated return, a return with no order; NYKAA without a CANCEL column, a formula cell, a source left out before the run) |
| `sale` | OMSGuru's units per order day and block (channel name to block, a Myntra account's own block, Snapdeal left out, unmapped channels), the GROSS written per day (Cocoblu inside Amazon on an old sheet); the SJIT counts from the Seller_Orders_Report files (newest data wins per line, days held in full by the data time); RETURN from the Daily OTP sheet (blank or 0 cells only, pending counts, unknown portals, differing cells); CANCEL from the ERP's cancelled pieces (the one date in Trans. Remarks, from 1 Dec 2026); the zero fill with its keep-blank rule; the Telegram report from the saved sheet | OMSGuru units, unmapped channels, report blocks, GROSS written; SJIT units and days held in full; RETURN cells, notes and pending cells; CANCEL cells and notes; zero fill cell by cell and its count; Telegram report | a whole back-fill (28 Nov to 12 Dec 2026) on a made-up SALE REPORT.xlsx (an old November sheet without Cocoblu, hand-typed cells) with every source stubbed: OMSGuru (a new channel, a blank name, an unknown id, Snapdeal), FBF, Slikk failing, two SJIT files (one with capital headers), Daily OTP rows (blank count, unknown portal, a block the sheet lacks) and ERP rows (two dates, no date, unknown portal, a qty as text) |
| `work-schedule` | each task's due days and slots (weekdays, day of the month, every few days, retired tasks, an older time before a code change, the app schedule's changes with their moment and revision, one day of the month only), which slots a successful GitHub run covered (at or after the slot, within SLOT_HOURS, the workflow's latest slot before the run), each month sheet's rows (SR, TIME, the day marks ☑ / ☐ / blank, a box only once the workflow began) and colours (green, red once past the slot plus SLOT_HOURS, grey), the SCHEDULE sheet and today's due and done counts; PORTAL and WORK are taken as recorded (settings, not rules) | month sheets, month sheet cells, day colours, SCHEDULE sheet, today due and done | a whole November and December 2026 build as on 16 Dec 10:30 AM with the app schedule stubbed (a task moved, switched off and on, a change for one day of the month, two changes at the same moment) and made-up GitHub runs (each workflow beginning on its own day, missed days, late runs, one run past SLOT_HOURS) |

The golden runs are `rust/tools/golden_sales.py`, `golden_business.py`, `golden_portal_sale.py`, `golden_sale.py`,
`golden_work_schedule.py`, `golden_flipkart_listing.py`, `golden_flipkart_calc.py` and `golden_flipkart_price.py` (called by `rust/tools/golden.py`): the
production code of each bot with every outside service stubbed and the clock fixed; the bundles are
`rust/fixtures/golden/morning.json`, `flipkart_tat.json`, `business_report.json`, `portal_sale.json`, `sale.json`, `work_schedule.json`, `flipkart_listing_file.json`, `flipkart_calc.json`, `flipkart_price.json` and `flipkart_price_part.json`, the tests
`crates/ultron-sales/tests/parity.rs`.

## Found on the way

- Morning: a channel that fell to 0 shows `0.0x` in the change column (Python's `change_cell` turns "-100%", 5
  characters, into a multiple). Rust gives the same on purpose; the 🔴 alert under the table still names it.
- Portal sale: a source cut short to one day writes `left out: 12 Dec to 12 Dec (1 days)` ("days" even for one).
  Rust copies the wording on purpose so the notes compare.
- Daily sale: an OMSGuru channel whose name is blank is named with an empty name in the unmapped note
  (`unmapped OMS channels:  1`). Rust copies it.
- Work schedule: the order of GitHub's workflows in a run came from a Python set (it changes from run to run); the
  bundle records them sorted by workflow so the golden file stays the same.
- Flipkart price: `gap_tries` gives no tries on a middle step up (its lowest try is the TP itself, which is above the
  step's limit), so a middle step up that lands in a fee-slab gap relies on the forward search alone. Rust keeps it.

## Stock, ERP, AJIO and batch workings (`crates/ultron-workings`)

Same recorder, same `ultron shadow <bot> --dir` command: a bot that `ultron-sales` does not know goes to
`ultron_workings::shadow_kit` (bundle reader, value / text / set compares, Python number formats). Workings that write
to OMSGuru or the ERP only compute and compare here: the shadow never imports, completes a putaway or files a return.

| Bot | What the Rust shadow reruns | Tested against |
|---|---|---|
| `stock` (stock-out alert) | units sold (cancelled left out), SKUs at risk, the report blocks, the Telegram text | 2 made-up runs: cancelled lines, unknown and negative stock, sizes in order; 420 SKUs that do not fit a message |
| `stock-update` (ready stock into OMSGuru) | the list checks (MASTER-SKU and the last STOCK ADD), the dry-run plan, what to remove, the rack readings after a removal, what to add, "already done today", the Telegram text, SKUs left at 0. Computes only: never imports | 4 whole Python runs with OMSGuru, Drive and Telegram faked: a normal day (a SKU sold mid-run, one the import refuses), the first day, a dry run, a list the run refuses |
| `ready-stock-orders` (ready stock order tracking) | which OMSGuru lines are ready stock (style or size, pieces added, statuses named), the merge into the month sheets (an order twice keeps its first row, REMARK kept, sort by DATE then ORDER ID), the new orders by SKU, the Telegram text. Never writes to Drive | 2 whole Python runs on made-up orders, Drive, OMSGuru and Telegram faked: a sheet with an old month without PACKLOG DATE, a duplicate row, a typed date, a cell that is no date, an order line twice; a first run with 60 orders (SKUs as a sheet) |
| `erp-oms-return` (ERP returns accepted in OMSGuru) | from the ERP reports as typed tables and each AWB's answer: the GRN lines with their first print date, what the last sheet knew (per AWB and per GRN line), which AWBs to try with which SKUs, the answers on the lines and their sort, the SUMMARY figures, the Telegram text. Accepts nothing: the tries (accept.py) stay Python's | 3 whole Python runs, ERP, Drive, OMSGuru and Telegram faked: every answer kind (accepted, partly, SKU or qty off, not found, failed, a try that raises), lines with no id, date, qty or SKU, a sheet from an earlier run; a test run with a limit; 50 failing tries that stop the run |
| `login-check` (8 AM portal logins) | each failed check judged by the known causes (`failures.rs`, a port of core/failures.py: same table and order) and the Telegram message. The checks themselves (one sign-in per portal) stay Python's | 3 whole Python runs with every portal faked: a login that ended, one missing, one for the wrong seller, one running out, a refused token, a missing setting, a portal that timed out, Slikk ended; all fine (nothing sent); `--only`. `failures.json`: explain and hint on 29 error texts |
| `reports` (9 AM reports batch) | the plan: the Flipkart Orders and AJIO returns / credit notes / orders windows (Myntra order windows, the AJIO SPF master's INPUT LOG coverage and oldest open return), whether each is already saved in DAILY REPORTS (from the file names), and the alert of the parts that failed. Asking the portals and saving stay Python's; the Myntra part is the Myntra daily reports run (its own shadow) | 3 whole batch runs with Drive and the portals faked: a first run (a coverage gap, dates written three ways, an older Flipkart file), a second try that asks for nothing, a run where Flipkart and AJIO fail and the settings are changed or not numbers |

The golden runs are `rust/tools/golden_shadow.py` (called by `rust/tools/golden.py`), the bundles
`rust/fixtures/golden/shadow/`, the tests `crates/ultron-workings/tests/shadow_parity.rs`.

Found on the way:

- Ready stock orders: an ORDER ID typed in the sheet as a number (12345) reads back as `12345.0`, so the next run
  does not see the order there and adds it a second time. Rust does the same on purpose; the bot itself always
  writes ORDER ID as text.
