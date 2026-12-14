# Myntra workings in Rust (shadow)

The Myntra workings' move to Rust (owner, 14 Dec 2026), in the crate `crates/ultron-myntra`. **Python stays the
production run**: the Rust port runs after it, in shadow, and only compares. It sends nothing (no Telegram, no
portal, sheet or Drive write, no ticket), never logs in anywhere and never changes the run's exit code. The owner
moves a working to Rust once its shadow runs match Python.

## How a shadow run works

1. The Python run records what its rules read and made when `MYNTRA_SHADOW` is 1 (the Myntra workflows set it; the
   repo variable `MYNTRA_SHADOW=0` turns it off): `src/ultron/workings/core/myntra_shadow.py` writes
   `output/shadow/<bot>/bundle.json`, the portal answers and saved reports as read, the sheet rows, the clock, and
   Python's tables, sheet rows and Telegram texts. Recording never changes the run: a failure only logs a warning.
2. The workflow downloads the newest prebuilt `ultron` (`.github/actions/rust-shadow`, the `rust-*` pre-release of
   `Dev - Rust release`).
3. `scripts/github/ci_run.sh` runs `ultron myntra --shadow output/shadow/<bot>` for every Myntra bundle of the run
   (the 9 AM reports batch records several). The Rust port reruns the rules on the recorded inputs and compares
   every cell, row and Telegram line with Python's.
4. The public log gets counts only (`shadow myntra-payment accounts: same (18 compared)`); the differences are in
   `output/shadow/<bot>/diff.json`, inside the run's encrypted output (`python scripts/github/run_output.py <run id>`).

Workings read the saved 9 AM batch reports (ef83e2e); the shadow reads only what the Python run recorded, so it never
asks a portal for anything and opens no second login.

## Same answers as Python before a live run

`rust/tools/golden_myntra.py` runs each **real Python working** (its own `run`, recorder on) on made-up portal
answers and files, and saves the bundles as `rust/fixtures/golden/myntra/*.json`. `crates/ultron-myntra/tests/golden.rs`
runs the Rust port on every one of them and must find no difference. CI (`Dev - Rust checks`) regenerates the
bundles from Python and fails when one changed without a commit: Python changed, so the port follows.

```
python rust/tools/golden_myntra.py               # from the repo root, Ultron installed
cd rust && cargo test -p ultron-myntra
ultron myntra --shadow <folder with bundle.json>  # one bundle by hand: counts on screen, diff.json beside it
```

## Status

| Working | Rust shadow of | Checked against | Status |
|---|---|---|---|
| `myntra-payment` | month per account (UTR dedupe, prepaid / postpaid / other), the Telegram message | 2 made-up runs (duplicate UTR, other method, failed account, no payout, Jan → Dec of the year before) | 🔧 shadow from the next run (3rd of the month) |
| `myntra-otp` | new / changed Daily OTP sheet rows, team rows left alone, the 11:40 AM send decision, the message | 4 made-up runs (11 AM, quiet retry, retry with a failed sheet, no-sheet run) | 🔧 shadow from the next run (11 AM) |
| `myntra-tat` | report orders of the window, each order scored (SLA from Myntra pack-by else OMSGuru, on time / late / our side), the Telegram table | 2 made-up runs (3 accounts: old and new report file, zip, duplicate AWB, cancelled, no AWB, bad date, SLA not passed, 12.5% rounding, failed account and Seller API; one account alone) | 🔧 shadow from the next run (6:30 PM) |
| `myntra-expense` | the month list, each account's documents (repeats, order, new types, no PDF, amounts from the PDF's Total line, portal vs PDF), the year's DOCUMENTS and SUMMARY sheets, the message | 2 made-up runs (last month; a 2-month range with an account failing mid-read and rows kept from the old workbook) | 🔧 shadow from the next run (7th) |
| `myntra-ads` | style rows (sums over campaigns, live ad groups, last spend, stock, ACTION), the ACTION / SUMMARY / DAILY / STYLES / CAMPAIGNS / PLACEMENTS / CHECKS sheets, the Telegram summary (the API reads in `collect` stay Python) | 3 made-up runs (two ad accounts with stale revenue, a failed wallet, campaigns that do not add up, master and stock read or not; one ad account alone) | 🔧 shadow from the next run (11 AM), once the Ads login is signed in again |
| `myntra-reports` | the return delivery days of each account (PPMP warehouses only; customer return / RTO / cancelled from the orders report; days after the data and runs of empty days left blank), the DATA sheet of the workbook after the merge, the Telegram summary (asking for and waiting on the portal jobs stays Python) | 2 made-up runs (4 accounts: a data gap, a lone empty day, a low-volume account, an account with no PPMP deliveries, a failed account; then no orders report and the workbook not reached) | 🔧 shadow from the next run (9 AM batch and its own workflow) |
| `myntra-zero-td` | the styles of the zero TD sheet with BRAND / SKU from the MasterSheet, each style once under its first account, each buyer-side answer read into a status (sizes in stock, at MRP, ASP, stock), the ASP table and its 999-1100 band, the workbook tabs and both Telegram texts (reading the sheets, asking myntra.com or the phone, and the summary sheet history stay Python) | 2 made-up runs (4 accounts, an account with two tabs, a style on two accounts, master-only accounts, the price sheet, every status, text prices; then no master, no price sheet and a limit) | 🔧 shadow on runs on GitHub runner (runner=cloud) only; the office PC runs have none yet (the shadow binary is the Linux build) |
| `myntra-grouping` | each group of the GROUPING SHEET split per brand and article type, every listed style's remark (DONE, NOT DONE, NOT LIVE, NO ANSWER, NOT LISTED, ONLY 1 LISTED, DUPLICATE, EXTRA IN PORTAL) and action from the portal's colour groups joined by any product link, INV / SALE / HIGH SALES / PORTAL GROUP / MISSING IN PORTAL, and the styles each pending group would upload (with "IN ANOTHER GROUP: UNGROUP FIRST"); reading the sheets and reports, asking myntra.com or the phone, the upload jobs and their record stay Python | 2 made-up runs (2 accounts, 3 brands, a SKU in two article types, an unknown article type, a relisted SKU, a one-way colour link, a style outside the block, no answer, not live, two colour groups in one block; then other sales and no inventory) | 🔧 shadow on runs on GitHub runner (runner=cloud) only; the office PC runs have none yet (the shadow binary is the Linux build) |
| `myntra-spf` | the values every master row's formula columns are saved with (RETURN MONTH, AGE, FINAL RETURN STATUS, CLAIM TYPE, CLAIM STATUS, NET; a cell overwritten by hand kept), one row per order line on the account sheets and the in-transit sheet, and every cell of the SUMMARY sheet (counts, amounts, totals); reading the reports, OMSGuru, the portal's tickets and claims, and Drive stay Python | 2 made-up masters (3 accounts, delivered and in-transit returns, SPF paid / accepted / received / settled, SJIT and FBM rows, a delivery date in text, a future delivery, repeated order lines; then hand-overwritten cells and no FMCC returns) | 🔧 shadow on (every run) |
| `myntra-calc` | the bot's own rules before the owner's V2 scripts run: the live styles of the account's brands from the portal's style list (EXIM every brand), one style per Brand x Category for the styles file, and every TP TO SP row's Style ID, Brand, Category, Gender, SKU, TP and Return % after the sync (new rows into empty rows, else copied down from the last row; Return % the most common; SKU the MasterSheet's MASTER STYLE CODE; TP = COST x 1.22, NA without a cost); the portal scan, the rate card export, the owner's V2 scripts (run unchanged), the rate history and Drive stay Python; a formula SKU copied down is not translated in Rust | 2 made-up runs (MAIN: a repeated style, ids with a comma and a decimal, brands in other cases, an empty row with an old SKU, a SKU as a number, a zero cost; EXIM: every brand, an empty table, the MasterSheet's COST when the cost sheet is not read) | 🔧 shadow on (every daily run; not the --history-from back-fill) |
| `myntra-history` | the months asked for (--from .. --to), the months each account x report still has to get (those not in the Drive folder yet), the fetch step's Telegram text on months not got, each merged file's name (zipped over 30 MB), rows and columns (ACCOUNT, MONTH, then the reports' columns in the order first seen) and the merge step's Telegram summary (files on Drive, missing months); asking the portal, the 16-minute waits, downloading and reading the CSVs and Drive stay Python | 2 made-up runs (a fetch with a month already on Drive, a file that is not a month and a failure to escape; an all step of 2 accounts x 2 reports with a file from an earlier run, months the portal did not give, reports with other columns, a report with no month at all) | 🔧 shadow on (fetch and merge jobs; the prepare job only makes folders) |

Not ported yet: see `docs/plan.md` (Rust rows).
