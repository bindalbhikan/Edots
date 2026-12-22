# Daily sale — `python run.py sale`

**When**: 3:30 PM daily (report days = **the 1st of the month to yesterday**, `SALE_REPORT_DAYS` = 0 since
14 Nov 2026, owner: a blank or wiped day is written again by the next run; a number = that many days);
the SJIT orders come from the 30-day order report the 9 AM `reports` batch asks for, only read (since 15 Dec 2026 the
daily run asks Myntra for nothing, a day it does not hold is named; a `FROM TO` run by hand asks for older days) (the 7 AM
`--sjit-request` run was dropped on 16 Nov 2026; by hand it only gives a head start, a refusal ends well). On demand: `/sale`, `/sale today`,
`/sale FROM TO`, `/salepic [last | YYYY-MM]` (sheet picture, sent once as a photo; Menu > All channels > Sale: this month / last month).

**Result**: `AGENT WORK/DAILY REPORTING/DAILY SALE REPORT BINDAL/SALE REPORT.xlsx` (`SALE_DRIVE_FILE_ID`), one sheet per month
(blocks per channel, rows GROSS / RETURN / Cancel / NET per day), Telegram day + month table.

**Sources**
* **A new Myntra account has its own block** right after MYNTRA (owner, 3 Dec 2026): `MYNTRA EXIM`, GROSS from its OMSGuru channel, RETURN from
  the OTP sheet's `Myntra_Exim...` rows. MYNTRA = MAIN, PPMP, DBCC, FMCC (`MYNTRA_TOGETHER` in `oms_sales.py`); any other Myntra channel
  gets its block by itself. November 2026 is split too (its 40 units of 23-30 Nov). The monthly portal sale report keeps all Myntra accounts together. The row under Total is
  RETURN / NET * 100 under each block's NET; every run writes it again (`repair_formulas`), so a new block cannot shift it.
* New marketplaces in the OMSGuru channel list get their own GROSS, RETURN, Cancel and NET columns before Total, even with no orders yet. Existing marketplace groupings and the Snapdeal exclusion still apply.
* **SLIKK** (owner, 5 Dec 2026): GROSS by order date from the Slikk brand dashboard (`portals/slikk.py`, `merchant/sales`),
  its own block before Total; a month sheet gets it once Slikk has a sale in it (Slikk started 22 Nov 2026), older
  months keep their layout. Login: the saved token on the worker (15 days); when it ends the bot asks Slikk for an SMS
  code and reads it from the Phone OTP sheet's SMS tab (`SMS_SHEET_ID`, up to `SLIKK_OTP_WAIT_SECONDS`, 180 s; the
  owner's phone must be on with SMS only). **Optional**: a failed login, no code or a Slikk error leaves the SLIKK cells
  blank and is named in the notes; the rest of the report goes out on time. The API lists completed sales only (no
  Cancel); RETURN comes from the Daily OTP sheet's `Slikk...` RETURN rows like the other blocks. Not in `/sale today`.
* OMSGuru: GROSS per channel by order date (required: no orders at all = workbook untouched).
* Flipkart FBF: GROSS + cancel from Seller Hub metrics on Flipkart's own warehouses. Flipkart publishes a day the next
  morning, sometimes later (21 Dec 2026 still had no rows the next afternoon and was wrongly written as 0). A day with
  no rows for the whole seller is not published: its FBF cells stay blank (a 0 written before is cleared), Telegram
  shows `-`, the notes name it, and the next run fills it (every run rewrites the month). A 0 is written only when the
  seller has rows in another warehouse that day. `/sale today` shows FBF as `-` for the same reason.
* Myntra SJIT: `Seller_Orders_Report` of MAIN from the partner portal (saved session); reports
  already on the portal are reused, only uncovered days get a new job. po_type SJIT / FBM only;
  GROSS by created on, Cancel = status F by cancelled on. A CSV dropped into the `sjit` Drive
  folder still counts. A report counts only for the days its data holds in full (the newest time in
  any of its date columns, minus one day; Myntra's data copy is renewed only after 7 AM, so the 7:00 AM
  report is usually old): a stale portal report gets a new job at 3:30 PM, and the newest data wins
  per order line. On 5 Nov 2026 a stale report gave 4 Nov 5 SJIT lines instead of 64. A day no report covers stays blank, shows `-` on Telegram, is left out of the totals and is named in the notes; never a 0.
* RETURN (owner, 30 Nov 2026): from the team's "Daily OTP 2026" sheet (`MYNTRA_OTP_SHEET_ID`, `sale/returns.py`):
  the COUNT of that day's STATUS = RETURN rows (PICKUP rows never count), summed per block by the PORTAL's first
  word (Myntra -> MYNTRA, Flipkart -> FLIPKART, Ajio -> AJIO B2C, Meesho -> MEESHO, Nykaa -> NYKAA, Amazon ->
  AZ/FX/FBA). Written into **blank or 0** RETURN cells only: any other number already in the cell (typed by hand) is
  kept, and one that differs from the sheet is named in the notes (the sheet sometimes holds a courier twice). A
  block-day with a RETURN row whose COUNT is blank stays blank and is named (a later run fills it); no RETURN row = 0
  (zero fill below), replaced by a later run once a RETURN row is logged; an unknown portal word is named. The sheet
  failing to open never stops the report (its RETURN cells then stay blank).
* **Zero fill** (owner, 8 Dec 2026): after every source, each GROSS / RETURN /
  Cancel cell of the report days that is still blank gets a 0 (`SaleWorkbook.zero_fill`), so a day with no data shows
  0, not an empty cell. Left blank (and named in the notes) only where a 0 would be wrong: a block whose source failed
  (FBF, Slikk), an SJIT day no report covers, RETURN when the Daily OTP sheet was not read, and a RETURN row whose
  COUNT is not typed yet; the OMS blocks' Cancel when the ERP could not be read.
* **A blank cell is not known** (`SaleWorkbook.read` gives None): Telegram's day table, `/sale today` and the dashboard
  show it as `-` (dashboard: null, shown —), leave it out of the Total (`Total*`, the channels named under the table); a
  known 0 shows 0. The month-to-date table sums the known days (`month_sum`), marks a channel with a day not known `*` and
  names those days. A failed FBF on `/sale today` is `-`, not OMSGuru's 0.
* **Cancel of the OMS blocks from the ERP** (owner, 9 Dec 2026, `sale/erp_cancel.py`): the ERP's GR GRN Report (58),
  rows with Stock Type `Cancel`, pieces per day and block. The day is the date written in **Trans. Remarks**
  (`CANCLE 06-12-2026 NEW BARCODE`), never the Voucher Date (a cancel is booked 0-16 days later). Block from Order
  Portal Name (MYNTRA, FLIPKART, AJIO, MEESHO, NYKAA, AMAZON, SNAPDEAL; a Myntra account with its own columns takes its
  Order Firm Name's rows). Not counted and named: a remark with no date or two dates, portal names with no block
  (FSH, DB, AAY: no order id). FBF / SJIT keep their portal cancels. The ERP number is written (a different one is
  named) for the report days and the month before, so a late booking lands on its day; days before 1 Dec 2026 are
  not touched (typed by hand; November's differ from the ERP, e.g. 05 Nov FLIPKART 5 vs ERP 0).
* `/sale today` (Telegram only): MYNTRA so far today from the **Myntra Seller API** (owner, 23 Nov 2026: the API is
  the main source, OMSGuru the backup): the open lines created today per account (MAIN, DBCC, FMCC, EXIM; token read
  live from OMSGuru, `portals/myntra_api.py`) plus OMSGuru's cancelled units (the API holds no cancelled order;
  GROSS keeps cancellations as always), so the line also shows Myntra's Cancel. An account whose API call fails, or a
  Myntra channel without an API account, counts OMSGuru's GROSS and is named; a difference between the two is named.
  Checked live on 23 Nov 2026: GROSS 118 both ways, Cancel 6. The API holds PPMP orders only, so SJIT is still not in
  today's report (no live source for it).

**Notes**: Since Oct 2026 a COCOBLU block follows AZ/FX/FBA and there is no SNAPDEAL block; older
sheets keep their layout. The run also keeps the DBCC / FMCC Myntra sessions alive and alerts on
Telegram when a Myntra session expired or expires within 3 days.

**Old copy saved over the file** (14 Nov 2026): a copy of the workbook from 7 Nov, open in Excel on
the PC, was saved over the Drive file at 11:16 AM and wiped 7-11 Nov (the bot's runs had written them;
Drive revisions show the ~705 KB Excel saves between the bot's ~673 KB ones). Since then every run
keeps the file as it saved it in `BACKUP/SALE REPORT (last bot save).xlsx` and, before writing, fills
GROSS / RETURN / CANCEL cells that are blank but held a number in that copy (named in the Telegram
notes). Close the workbook in Excel before the 3:30 PM run, or save only a freshly opened copy.

**Rust shadow** (14 Dec 2026, `rust/docs/shadows.md`): the daily run (not `--today`, `--snapshot` or
`--sjit-request`) records OMSGuru's units and channel names, the SJIT report lines it read, the Daily OTP and ERP rows, the
report days' cells before and after RETURN, CANCEL and the zero fill, and the saved month's cells with the Telegram text, in
`output/shadow/sale/bundle.json` (`RUST_SHADOW`, on). The prebuilt Rust `edots-ops shadow sale` reruns those rules and
compares (12 checks). It sends nothing, writes no workbook and never fails the run; the public log shows counts only.
