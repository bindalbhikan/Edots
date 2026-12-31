# Business reporting — `python run.py business-report`

Saved Myntra order, return and payment filenames are matched against the active accounts in
`portals/myntra.py`, including EXIM. Check the saved date of each following-month return file
in PORTAL REPORTS when the latest month's final return figures are unavailable.
If that file predates the 15th, complete the missing portal collection first. Rebuild return analysis
with `--saved-reports`, then rebuild the regular business workbooks from the same archive.

**When**: after every `portal-reports` run (the 2nd, back-fills; not on the 15th) and every return analysis run (the
10th at 9:50 AM, the 15th at 1 PM: owner, 15 Dec 2026), as `workflow_run` of `business-report.yml`. By hand: Menu > Reports & MIS > Business report,
`/businessreport [PORTALS] [FROM [TO]]`, or the workflow (inputs `portals`, `from`, `to`, `no_upload`). A failed run goes to "Agent - AI fix on failure (opens a PR)" (`ci-fix.yml`: Claude Code, else Gemini).

* **GMV sheet, Myntra** (owner, 15 Dec 2026: "my net must show as in my working"): opens first, the owner's own layout, a
  block per order month (newest first) by brand, then by account. Only returns / RTO dated in the order's own month are
  taken off, an order not delivered yet is Complete (RAW DATA `MONTH END STATUS`, `myntra.month_end_status`), so its NET
  is the position at the month's end. MONTH WISE and every other sheet keep the window below, so their net is lower by the
  returns of the next month's 1st to 14th. Nov-26 without EXIM against the owner's sheet: the same but for an order line
  the order report has twice (counted once) and 2 returns the portal added later.
* **Merged brand** (owner, 15 Dec 2026): "Routes by All About You" counts as "all about you" in every sheet and in the
  return analysis, which reads the same lines (`myntra.MERGED_BRANDS`).
* **Windows** (owner, 16 Nov 2026): sale = each month 1st to 30th / 31st; returns = that + the next month's 1st to
  14th: for the last month the next month's PARTIAL return report (kept by the 15th's return analysis) is read
  too (`portal_files`); for older months the next month's whole return report holds them. A PARTIAL report Drive
  saved before that month's 15th (the 10th's return analysis: exports to the 9th) does not reach the 14th, so the
  month's returns, RTO and net are "-" until the 15th's run (`tail_open`, named in the INPUT LOG).
* **Return and RTO from the return sheet only** (owner, 16 Nov 2026: the order report's return / RTO status is not
  kept up to date): an order line is Customer Return / RTO only by a return sheet line dated from its order month's
  1st to the next month's 14th (Myntra `raw_data_pl`, Flipkart `windowed_returns`, AJIO `windowed_rtv`; the units
  returned the same lines). A later return does not count for that month. A Flipkart return in more than one file is as the
  newest has it (26 Dec 2026): eight of September and October were open in their month's file and cancelled by the customer since. Cancelled stays the order report's (a
  return sheet has no cancellation). No status from the order report's RETURNED / RTO, no type guessed from its
  return reason (Flipkart's Return Type Pending is gone: such an item was Delivered), and OMSGuru never makes a
  line returned or RTO (it still tells a cancellation and a delivery). **The return sheet comes first, every portal**
  (owner, 17 Nov 2026: "return, RTO, cancelled status from the return sheet"): a line the return sheet calls RTO is RTO
  even when the order report says cancelled (Myntra sets a returned RTO order to F: 21,965 Myntra lines Apr-25..Oct-26
  had been counted Cancelled, e.g. all about you RTO 3,209 -> 10,143, Cancelled 16,722 -> 9,788; SUB STATUS
  "RTO (order report: cancelled)"); Cancelled = the order report's cancel with no return sheet line, also when Myntra's status is C but the line has a
  cancelled day and no delivered day (389 lines of Apr to Jun 2026, none ever paid, were Delivered until 25 Dec 2026). **Myntra's days come before its
  status letter**, as the letters of Apr to Jun 2026 are mixed up: a line has a delivered or a cancelled day, never both, and one with a delivered day is
  Delivered (or returned) also when the letter says F or RTO (367 lines, all paid). Its `fmpu date` is a pickup only on a packed line: the same months
  give it to lines cancelled before packing (`myntra._status`, `_picked`, `_never_left`). Checked on
  Apr-25..Oct-26 by a separate VLOOKUP of every line in the return sheets: Myntra the same on every line; Flipkart and
  AJIO the same but for lines returned in part (two rows of one item). Flipkart's OMSGuru-only lines (no order item
  id, so nothing to look up) are never RTO / returned: OMSGuru's RTO -> Cancelled, its return -> Delivered (23 units).
  **A month without its return reports is "-"**: an order month needs its own and the next month's return report
  (every account with orders), else RTO, customer return and net sale are "-", never 0 (`returns_not_known`;
  Flipkart Apr-25..Jun-25: Flipkart keeps returns about 4 months, they can no longer be fetched). Effect on Sep-Oct 2026 (16 Nov): October's
  orders gained their 1-14 Nov returns (Myntra customer returns 3,370 -> 3,940 units, Flipkart 2,486 -> 2,950, AJIO
  750 -> 909); September lost the returns after 14 Oct and the RTO the order report alone gave (a few units);
  no return / RTO of any portal dated outside its window.
* The owner's sale / return / payment analysis (Drive `AGENT WORK/BUSINESS REPORTING`, the rules in
  `docs/bots/business-report-context.md`, taken over from the hand-run scripts on 1 Nov 2026; the old Myntra script was removed on 22 Nov 2026), one workbook per portal:
  `<PORTAL> SALE RETURN ANALYSIS <FIRST MON-YY> TO <LAST MON-YY>.xlsx`; the portal's older one goes
  to the Drive trash.
* **P&L per portal** (owner, 12 Dec 2026: simple, monthly and yearly): every run that builds a portal's workbook also
  writes `<PORTAL> P&L <FIRST MON-YY> TO <LAST MON-YY>.xlsx` to the same folder (the older one to the trash), from the
  same order lines (`business_report/pnl.py`, called by `finish`). Sheet **P&L**: a row per order month and a total per
  financial year (April to March): GROSS SALE (value of every line), LESS RETURNS (gross less net: cancelled, RTO,
  customer return, in transit), NET SALE (Delivered), LESS PORTAL CHARGES (net received less net sale), NET RECEIVED
  (the workbook's Net Received), LESS PRODUCT COST (FINAL COST of the style, FINAL MY SKU, x delivered units: the owner's
  MasterSheet's COST column, where the owner keeps the costs (21 Dec 2026); the merged cost sheet only when `COST_SHEET_ID` is set), GROSS PROFIT, GROSS PROFIT % of net sale. Sheet
  **SKU WISE**: the latest financial year by style, only its months with sale and payment known. Sheet **NOTES**: what
  is `-` and why, the cost source, the styles sold without a cost. `-`, never 0: a month the workbook marks unknown, a
  month with under 90 % of its lines that must settle settled (paid in part: a delivered line once settled, a customer
  return once nothing of its sale is left with us, no settlement or at most ₹1; cancelled, RTO and in-transit lines
  never decide it, since 15 Dec 2026's Flipkart P&L had 8 of 10 months `-` from them), a month with a delivered unit
  without a cost; a year total with any `-` month. Money to the paisa. Ads are not in it (no ads report gives the spend by order month). A failed P&L is
  named in Telegram; the analysis still goes out.
* Inputs: every month of Drive `AGENT WORK/PORTAL REPORTS` from `--from` (default 2025-01; a portal
  starts where its reports do) to last month (`--from` / `--to` take YYYY-MM or a full YYYY-MM-DD date, read as its month), and the SKU master `AGENT WORK/MASTER SHEET/MasterSheet.xlsx` (MasterData + REMOVED LISTINGS, since 24 Nov 2026;
  `core/master_sheet.py`, rebuilt by `master-sheet` at 1 AM). Read from the shared
  local cache `<output folder>/cache/portal_reports/` (22 Nov 2026): a file is downloaded again only when its Drive copy
  changed (its MD5 against Drive's md5Checksum, `DriveFolder.cached`), so the return analysis and a rebuild read the very same files
  without fetching them twice; `--work` names another cache folder.
  Months kept on 3 Nov 2026: Myntra orders Apr-25 on (older refused; payments Jan-25), Flipkart orders
  Feb-26 on + the tax Sales Report (items before Feb-26 come from its events, SOURCE = Sales
  report; Sales Report Archived for Nov-25, Dec-25; payments May-26 on), AJIO orders from 13 Dec 2025 (Dec-25 PARTIAL, from the Ads Gap
  working's old download; the portal answers "No records found" before Jan-26; ledger from 28 Feb 2026).
* **Flipkart starts at Feb-26** (`START` in `pipeline.py`; owner, 17 Nov 2026): its Orders report starts there and every
  month after has its own return reports, so every figure is the portal's own; each 15th adds the month before. The
  Apr-25 to Jan-26 workbook (Sales Report + OMSGuru, Apr-Jun 25 returns lost) is kept in BUSINESS REPORTING/ARCHIVE.
* **AJIO starts at Apr-25** (owner's rule, 3 Nov 2026; Flipkart did too until 17 Nov 2026). AJIO's order reports of Apr-25 to Aug-25
  and Dec-25 come from the Tuesday Working folders (weekly 30-day downloads, the newest line wins); days none reaches (Aug 30 to
  Sep-25) from OMSGuru, SOURCE = OMSGuru, their values `-`. Flipkart before Feb-26 is the Sales Report + OMSGuru's status. Flipkart has no
  payment before Oct-25: `-`. Later months before the portal's
  reports come from the owner's monthly files, kept as `<PORTAL> MONTHLY REPORT <MON-YY>.xlsx` in the same month folders:
  Flipkart Oct-25 to Apr-26 (settled order items: the payment of months with no Settled Transactions file, and the items
  of Nov-25 and Dec-25; SOURCE = Monthly file), AJIO Oct-25 to Jan-26 (order lines the order report does not have).
  Checked against the portal's reports: Flipkart's settlement is the same item by item (May-26 to Sep-26), AJIO's price is
  the same on every line both have.
* **Flipkart's numbers, by order date** (owner's rule, 4 Nov 2026): every month's tax Sales Report is merged (a month's file also
  holds earlier months' orders) and each order item counted once, in the month of its own order date, with FBF and non-FBF together.
  SALE VALUE = **Price before discount**, in every month. Cancelled = as many Cancellation rows as Sale rows: a Sale, a
  Cancellation and a second Sale is one item invoiced again, still sold (9,331 items, 3,422 of them returned later). Cancelled is now
  counted, not `-`, in the months with no Orders report; an item never invoiced is in no report there, so Gross and Cancelled stay low
  (Nov-25: 5,963 against Earn More's 6.3k). From Feb-26 such items come from the Orders report, without a value.
  Earn More's rupees run above every price column of the Sales Report (Nov-25: 25.21 L against 30.57 L; not explained), so its
  figures are read from the portal itself: sheet **EARN MORE**, first to open (`FlipkartClient.earn_more`, order months with data, Nov-25 on;
  older months `-`). Checked against the screen: Aug-26 9,040 / 42.87 L, cancellations 2,506 / 12.05 L, returns 1,799 / 8.51 L,
  net 4,735 / 22.31 L. Its Cancellations hold RTO. MONTH WISE and the other sheets stay on RAW DATA, the lines of the reports.
  `G:\My Drive\FLIPKART` holds the same Sales Reports from Jan-25 on, with no row PORTAL REPORTS lacks (checked 4 Nov 2026).
* **Flipkart and AJIO count by quantity, not by order** (owner's rule, 4 Nov 2026): every count sums QTY. A line of which only some
  units came back or were cancelled is two rows of the same id (`split_part`): those units with their status, the rest as they
  were, money shared by quantity, the totals unchanged. Counted in the INPUT LOG. Myntra's report is one unit per line.
  AJIO's invoice money is not shared so: its invoice holds only the units that went out (nothing on the cancelled ones) and a credit
  note is only for the units that came back.
  AJIO splits the cancelled units first, then the returned ones: the rest of a returned line keeps its return for the second
  split (QTY 2, 1 cancelled, 1 returned = 1 Cancelled + 1 Customer Return); a cancelled or kept part of a returned line has
  no return details.
* **OMSGuru's status** (`business_report/oms.py`, owner's rule, 3 Nov 2026): `<PORTAL> OMSGURU REPORT <MON-YY>.xlsx` in the
  same month folders, from `portal-reports` (kinds `omsguru`): channels Flipkart, Ajio and Ajio Api (Ajio up to Feb-26, Ajio
  Api after). Lines match on order id + FINAL SKU; the workbook shows OMS STATUS. Delivered, Cancelled and Cancelled Before
  Shipping mean the same in the portals' reports (checked on 43,000 one-line orders); Return Init / Return Received =
  customer return; Cancelled Return Received and Cancel Init = RTO. A return, RTO or cancellation it shows replaces
  Delivered, In Transit or Return Type Pending; a line a return report settled is not changed. It is not whole (no Flipkart
  FBF, most orders cancelled before shipping are missing), so it adds lines only to Flipkart months with no Orders
  report (Oct-25 to Jan-26, SOURCE = OMSGuru: mostly RTO).
* **AJIO payment before the ledger** (Oct-25 to Feb-26, the SRM ledger starts on 28 Feb 2026): as the owner's monthly files
  work it out, Invoice Value less FWD B2B Invoice Amt of returns, PAYMENT STATUS = As per monthly file. Before the ledger means
  an order month that starts before the ledger's first G4 (`ajio.ledger_start`, its DOCDATE) and has almost no line paid; a
  later month with no G4 is Payment Pending (AJIO has not paid it yet), or `-` (No Payment Report, named in the INPUT LOG)
  when a PAYMENT report of that month or a later one is missing (`payment_not_known`). A month the ledger has keeps the
  ledger's own row in the cash table; the monthly-file figures fill only the months it does not reach. Against the files'
  own TOTAL PAYOUT: within about 1 %. FWD B2B Invoice Amt is the whole order line's, whatever came back of it, and stands on each of its returns: a
  return takes back the part of the units that came back, as AJIO's own credit note does (`ajio.taken_back`, 29 Dec 2026; until then 16 lines of several
  pieces or two returns stood ₹8,200 too low). An order report saved before AJIO invoiced its last days has them at "New" with value 0 (Aug-25: 44 lines,
  ₹14,102): their value, status and invoice number come from the monthly file (`ajio.moved_on`), and a delivered line with no value anywhere has no
  payment we know: empty, not 0. Against the ledger, Mar-26 to Oct-26, order-month totals: the ledger runs 0-6 % above it,
  Jul-26 33 % until 29 Dec 2026 (the lines saved before AJIO invoiced them, below), 1.4 % since. What is due, not the bank; their EXP sheets are not taken off.
* **AJIO: an invoice posted is not an invoice paid** (25 Dec 2026). AJIO posts a G4 when it takes the invoice and pays it about 40 days later:
  only then the line has a CLEARINGDOCUMENTDATE. INVOICE PAID, CREDIT NOTE DEBIT, NET SETTLEMENT and PAYMENT DATE are filled only when every G4 of
  the invoice is cleared; the rest stands in INVOICE TO COME / CREDIT NOTE TO COME, on the PAYMENT sheet as "Invoiced, Not Paid Yet" and in the
  INPUT LOG. Until then a posted invoice counted as money received. AJIO also clears invoices for its next payout days ahead (25 Dec 2026: 222
  lines dated 28 Dec): a clearing date after today is no payment yet (`ajio.ledger`).
  A saved ledger does not learn of a later clearing: `portal_monthly.ajio_ledger_again` reads the statement of every month that still has an open G4
  from SRM again (needs `SRM_USERNAME` / `SRM_PASSWORD`), and keeps the saved file when the new one lacks a line of it.
* **AJIO ledger to order lines** (`ajio.raw_data`): a G4 matches the order lines of its REFERENCE (Seller Invoice No), an IC
  the G4 of its INVOICE REFERENCE NUMBER. A G4 is the Invoice Value of the lines AJIO invoiced less 0.1 % TDS, so each of them gets its own
  (all 14,159 lines of Mar to Nov 2026, to the rupee). What is over goes to the lines with no value in the order report (0: the row was not moved
  on), by the invoice amount their return names or by sale value; when nothing is over, AJIO never invoiced them and they get nothing.
  **A month's order report saved too early** (29 Dec 2026, `ajio.invoiced`): lines still at "PO created" then have Invoice Value 0 (Jun-26 58, Jul-26
  174, Aug-26 15). Their Total Value stands in the same report and is the same figure once AJIO invoices (14,208 of 14,212 lines), so it becomes the
  INVOICE VALUE when the G4 of the whole invoice is then right; a piece cancelled out of a parcel also has 0, and its G4 is lower. Until then
  the payment list left the money of 141 delivered lines out: Jul-26 stood ₹44,793 too low, Jun-26 ₹12,491 and Aug-26 ₹5,059, in SHOULD GET and RECEIVED alike
  (no claim was missed: AJIO had paid every one).
  **An IC goes to the piece that came back** (`ajio.debits`): its PONO is the Delivery Challan No of the return (4,871 of 4,876 IC),
  several pieces of one challan by their credit note value (their FWD B2B Invoice Amt when the note is not written yet). An IC of a challan no return has is
  money taken back a second time and stays on the invoice's returned lines. Until 25 Dec 2026 an IC without credit notes was spread over all pieces of the
  invoice: delivered ones looked taken back or short paid, and 97 of the 102 AJIO payment claims were false; 5 orders of July 2026 are truly owed.
  A cancelled line gets nothing; a piece cancelled out of a parcel whose other pieces went out carries the parcel's
  status in the order report, so its Cancelled Qty decides (26 lines in Oct and Nov 2026). A blank number matches nothing (never a blank on the other side): such ledger lines,
  and any whose invoice is on no order line here, are left out of NET SETTLEMENT and named in the INPUT LOG ("Ledger not on
  these orders", `ajio.unmatched_ledger`). OMSGuru lines likewise match on a real order id only (`oms.match`), its cancelled
  rows last: it has a row for each piece, so a line of 2 pieces with one cancelled is not Cancelled (25 Dec 2026).
* **Payment match, Flipkart and AJIO** (PAYMENT sheet, by payment month). Flipkart: Order Settlement, SPF / Ads / Storage, Net Bank Paid
  (Settled Transactions' `Summary of report`, Net Bank Settlement (A); before May-26 the total row of the monthly file), the
  transfers that file lists (rounded by Flipkart) and the difference. AJIO: G4, IC and the other ledger lines give Net Due, KP is the bank
  payment itself, and the Difference is 0 in every month from Mar-26 (the last month: cleared, payment still to come); before
  the ledger the months are as per the monthly files, with their EXP sheet, and no bank figure. A PAYMENT MATCH block goes from the
  bank to NET SETTLEMENT in RAW DATA step by step. Net Received in MONTH WISE = NET SETTLEMENT of every line of the order month
  (for these two portals; Myntra keeps Delivered + Customer Return), so it is by order month and never equals one payment month.
* **Myntra: a missing order or return report is named** (`missing_myntra_reports`): per account, from its first report of that kind
  to the last month, in the INPUT LOG (Report missing) and on Telegram, because those months' figures are low.
* **A missing payment report is named, and its months' payment is `-`** (`payment_not_known`, every portal): per account, from
  its first PAYMENT report to the last month (Flipkart: a PAYMENT or a MONTHLY file; AJIO: the SRM ledger of the month,
  before-ledger months apart). An order line is paid in its own month or a later one, so an order month is not known when an
  account with orders that month has no payment report at all, or lacks that month's or a later month's: Net Received `-`,
  PAYMENT STATUS = No Payment Report (of Myntra only the lines of the account whose report is missing, 29 Dec 2026: an account that could not be read hid the
  unpaid orders of the others, which have 7 days for a claim; the month's totals stay `-`), the PAYMENT sheet `-` for Settled / Pending / payment columns / Settlement % and left
  out of its Total; named in the INPUT LOG (Report missing, Not known: Payment) and on Telegram (Reports missing). Flipkart's
  "Payment only in part" names the payment files there are, worked out from the files.
* **A number that is not known shows `-`, never 0, and is named in the INPUT LOG** (`Report.unknown`). Cancelled: AJIO Oct-25 to
  Dec-25 (those sources leave out most lines cancelled before shipping, so Gross is low in those months). Payment: a Flipkart order month with no payment on any sold line, PAYMENT STATUS = No Payment Report.
  Such a month is left out of every Total (its label reads "Total (known months)") and of the brand, category and reason
  tables, formula (SUM of the known rows; SUMIFS with ORDER MONTH <> the month) and value alike, so their figures and
  percentages cover the same months; Net Received also leaves out its own unknown months. The INPUT LOG names them
  (Totals: known months only).
* An order line whose order date is blank or not read is in no month: it is left out of the report and the agent's facts
  and named in the INPUT LOG ("Order date not read", lines and units; `workbook.drop_undated`), never dropped silently.
* AJIO: a status is as old as its file, so a line Shipped (or left at PO created / Ready to ship though it has a shipment
  date and an invoice or a pickup: the order report does not always move a multi-item order's rows on) over 60 days before the latest day the order
  and return reports reach, with no return since, counts as Delivered (named in the INPUT LOG). Dated by the reports, not the run date: the
  same files give the same report on any day (`ajio.reports_reach`).
* The same layout for every portal (`business_report/workbook.py`): RAW DATA, MONTH WISE (SALE,
  CANCELLED, RTO, CUSTOMER RETURN, [RETURN TYPE PENDING,] IN TRANSIT, NET SALE, each with qty and value, ASP, MoM;
  LAST YEAR once 13 months are in;
  PAYMENT), BRAND WISE, CATEGORY WISE, BRAND CATEGORY WISE (all together, then one block per group,
  every month; small groups = Others), REASONS, PAYMENT (against orders by order month, then cash by
  payment month), INPUT LOG. Every number is a SUMIFS on RAW DATA written with its value.
  Values that differ only in letter case become one spelling (Excel's SUMIFS ignores case).
* Per portal: `myntra.py` (the owner's FINAL STATUS and payment rules), `flipkart.py` (Orders +
  Returns + Settled Transactions; Return Type Pending when the return line is missing),
  `ajio.py` (order report + RTV + SRM ledger: G4 = received, by REFERENCE = Seller Invoice No, shared
  over the invoice's lines by invoice value; IC = reversed, by INVOICE REFERENCE NUMBER = the DOCNO of
  that invoice's G4, on the line of its return by PONO = Delivery Challan No; Net Payout = G4 + IC, other
  ledger types shown apart; money not reaching an order line is named in the INPUT LOG). A return AJIO sends with an empty SELLER SKU
  (its newer listings, since 7 Dec 2026) is named by its JioCode from the order reports (`ajio.with_skus`, 29 Dec 2026: without it 25
  returned pieces stood as Delivered or on their way out). Category of Flipkart and AJIO = the article
  type Myntra lists the same design under; when Myntra's order reports cannot be read, the portal's own product
  description, named in their INPUT LOG ("Category") and on Telegram (`no_category_map`).
* Telegram: one line per portal (months, qty, net %, return %, RTO %), over the months whose figures are all known (the
  same months the workbook's Totals keep); a month left out is named ("Nov-26 left out: not known yet"), and ", in transit N" when known months still hold In Transit units.
* **The parts add up to Gross** (owner, 14 Dec 2026: "all about you Nov-26 sale 2,778, cancel 165, RTO 299, return 777,
  net 1,263: how?"): Gross = Cancelled + RTO + Customer Return (+ Return Type Pending) + In Transit + Net Sale, in qty and
  value, on every sheet. Before this the In Transit lines (the order report's SH / PK / WP on the day it was saved: 274
  units of all about you Nov-26, from the 2 Dec report) were in no column, so the parts did not reach Gross. A part not
  known (returns before the 15th) makes In Transit "-" too (`workbook.complete_unknown`); a FINAL STATUS outside these
  stops the build (`workbook.status_check`). The INPUT LOG names the In Transit units, their months and the order
  report dates; the 15th's fresh order report moves most of them to Delivered / RTO / return. The agent's
  `business_query` monthly table has an In transit column too.

**Reconciliation with Return Analysis** (19 Nov 2026): the Return Analysis bot now uses these same
builders on the same archived source reports (`return_analysis/reconciled.py`), including the partial
quantity splits and per-order-month return window. Customer Return Qty must match; its Sales Units
equal Delivered + Customer Return, whereas Gross Qty here also includes cancelled, RTO and in-transit
units. Both the next month's PARTIAL and whole return reports can supply the 1st-14th tail; requesting
an older end month no longer misses its tail just because a whole report has replaced the partial.
The old Oct-26 outputs had six extra Myntra returns from order-report flags absent in the return
sheets (one also after 14 Nov), and Flipkart mixed invoice-month and order-month units. AJIO's
`SELF_SHIP_WITHOUT_SHIPPING_CHARGE` is now a customer return like `SELF_SHIP`: the old exact-type list
left three Oct-26 units Delivered (909 returns instead of 912). Positive quantity and the window apply; since 27 Dec 2026 a return with
quantity 0 counts too when AJIO gave a credit note for it (6 lines of May and Aug 2026: delivered back and debited).

## Payment reconciliation (12 Dec 2026)

Made with every portal's business report (`business_report.pipeline.payment_recon`, rules in
`workings/payment_recon/recon.py`), from the report's own files. One thing differs from its RAW DATA (25 Dec 2026, `every_return`): a return
counts whenever it came, also after the next month's 14th and from every return report of the 9 AM batch (90 days, `newest_returns`), as in `claims-due` and
`orders-master`; else a delivery that came back later is a false claim (10 of AJIO's 105). Not on `--facts-only`; `--no-upload` builds it without Drive. A failure is a ❌ Telegram line of its own and
never stops the report.

* **Output**: Drive `AGENT WORK/<PORTAL>/PAYMENT RECON/<PORTAL> PAYMENT RECON <FIRST MON-YY> TO <LAST MON-YY>.xlsx`
  (the older one goes to the trash). Two sheets, each **a heading row and the data under it, nothing else** (owner, 12 Dec
  2026: no notes or comment rows): **SUMMARY** (per order month and TOTAL: ORDERS, DELIVERED, RETURN + RTO, CANCELLED, IN TRANSIT (these four add up to ORDERS,
  25 Dec 2026), NOT DISPATCHED (some of IN TRANSIT), SHOULD GET, RECEIVED, DIFFERENCE, TO CLAIM, TOO LATE TO CLAIM, PAYOUT MISSING, RECEIVED EXTRA, PROBLEM ORDERS, NOT DUE YET; AJIO's NOT DISPATCHED is empty: AJIO fills the shipment date when the label is made, `orders-master` and `ajio-tat` know the pickup) and **PROBLEM LIST** (ORDER DATE,
  ACCOUNT (Myntra), ORDER ID, SKU, STATUS, SALE VALUE, SHOULD GET, ESTIMATED, RECEIVED, DIFFERENCE, PROBLEM, WHAT TO DO, DAYS).
* **Claim file** (24 Dec 2026): `<PORTAL> PAYMENT CLAIM <FIRST MON-YY> TO <LAST MON-YY>.xlsx` in the same folder, sheet **CLAIM**:
  only the lines to ask the portal for (not paid, short paid, taken back, charged too much) with LINE ID and CLAIM AMOUNT, the largest
  first. Not in it: SPF claims (the SPF bots raise them), missing payouts, money received too much. It is only a file: nothing is
  sent to a portal.
* **Claim window** (owner, 24 Dec 2026): Myntra and Flipkart take a claim only within 7 days of the settlement. Their CLAIM sheet has LAST DATE and
  LAST DATE FROM, the nearest first; what is past it is on the sheet **TOO LATE** and in TOO LATE TO CLAIM, never in TO CLAIM, and its WHAT TO DO reads
  "Nothing, the time to claim is over" (`recon.to_do`; until 29 Dec 2026 "Raise payment ticket"). How the date is found, also
  for an order never paid: `docs/bots/claims-due.md`, the daily list that catches a claim inside its week. An order whose date cannot be told stays in
  CLAIM with an empty LAST DATE. So that no week is lost, a line of these two portals counts as due once it is settled (or its day's payout came
  without it) when that shows a claim, also before the days below.
* **Dashboard**: each portal's Payments, side by side on Money > To claim (`payment_recon/dash.py`, keys `recon_myntra`, `recon_flipkart`, `recon_ajio`), written with every run
  that uploads.
* **What a line should get** (owner, 12 Dec 2026), by FINAL STATUS: Delivered = the sale less the portal's own fees on it
  (Myntra: what the customer paid, RAW DATA's CUSTOMER PAID from the payment file's customer_paid_amt (the final amount
  when not known), less commission, forward logistics, TCS + TDS and OTHER FWD CHARGES (the payment file's
  fwdAdditionalCharges: royalty, marketing; 21 Dec 2026, MAIN account): Myntra settles on it, and the gap to the final amount
  (mostly the delivery charge the customer paid, which Myntra does not settle) is no short payment, its total is on the Telegram line; Flipkart: the item's settlement before any
  refund or reverse shipping, as Flipkart's SALE VALUE is no settlement base; AJIO: the invoice value less the 0.1 % TDS
  its G4 keeps). Customer Return / RTO = 0 less what the portal keeps on the line (Myntra: forward + return logistics only, below;
  Flipkart: its marketplace fee, which already holds the reverse shipping fee, plus 18 % GST on it, TCS, TDS; AJIO: the
  0.1 % TDS, as its IC takes back the full invoice value). Cancelled = 0. In Transit = nothing due.
* **Checked on the real 15 Dec 2026 files** against the portals' payment files: Myntra's newer payment files (Nov-26)
  name the logistics fee total_convenience_commission, with no Logistics_Commission (read either; the Myntra SPF bot's
  return charge too). Myntra / Flipkart: a Delivered line (month-end / return-window status) whose money the portal
  took back by a reverse settlement / refund was returned after that window: a Customer Return in the recon, not
  "Payment taken back". AJIO: a return whose AJIO MASTER line already has a TICKET ID has its claim raised, never
  "Raise SPF claim" again; a cancelled line of an invoice gets no part of its G4.
* **Not an unpaid delivery** (25 Dec 2026): a Flipkart line with no payment that its order report calls RETURNED is a return in the recon (an RTO
  without a delivery day), also when the returns reports lack it: those of Feb-26 and Mar-26 are PARTIAL, and 250 of the 308 "Not paid" orders
  were such returns. An item only the Sales Report has, with no payment, is not known (left out and counted), as it may have come back too.
* **AJIO, checked on the real Apr-25 to Nov-26 report (13 Dec 2026)**: a line Delivered by the RTV report whose money AJIO
  took back by credit note while OMSGuru shows a return (OMS status with RETURN) or a return was created is taken as a
  Customer Return (RTO when OMSGuru says cancelled): the money back is right, no payment ticket. A delivered line with no
  invoice value, and none that AJIO's ledger confirms, has no SHOULD GET (not known, never "should get 0"); their count and the money they got are on the Telegram line.
* **Myntra returns** (24 Dec 2026, checked on 7 payment files of MAIN, 2025 and 2026): a reverse line is always the customer's payment
  less commission, TCS, TDS and the other forward charges, plus the return logistics fee, to the paisa. So a return gives those fees
  back and costs only both logistics fees. Until then the recon kept them as a cost of the return, and so Myntra seemed to have
  paid far more than due on every return. With the right cost, a return on which Myntra kept part of the commission shows up as
  Charged more than return fee.
* **Myntra's zone rebate** (27 Dec 2026, `recon.zone_rebate`): on orders from Myntra's own warehouse (PO TYPE FBM) the settlement is exactly Rs 22 or
  Rs 27 above what the listed fees leave when the customer lives near that warehouse (same zone / same state, read from the orders' states), and a return
  keeps it. The payment file has no column for it. It is due to us, so it is in SHOULD GET. Checked on 8 payment files of 2026 (63,000 lines): an FBM line is
  over by 0, 22 or 27, a line from our own warehouse by 0. With it the MAIN orders of Aug-26 and Sep-26 agree with Myntra's settlements
  within Rs 1,300 on Rs 40 lakh, and that is named order by order.
* **A claim the portal paid is money due** (27 Dec 2026): Myntra's SPF in its NOD lines and Flipkart's Protection Fund are in SHOULD GET, so a lost return
  they paid for is no longer "Received more than due". A Protection Fund of 40 % of the sale value or more (`recon.CLAIM_SHARE`; it pays 50 to 80 %) is a
  paid claim and settles the return, here and in the return reconciliation; less is a fee given back. AJIO pays its claims as one sum
  without the orders ("SPF Claim_Jul'26-Oct'26", first on 28 Dec 2026).
  In the owner's monthly files (Flipkart's payment up to Apr-26) the Protection Fund is the column `Claim`; it was not read until 29 Dec 2026, so 80 claims
  Flipkart had paid on orders of Feb-26 to Apr-26 stood as money received too much.
* **RECEIVED EXTRA** is the sum of the problem list's orders of that kind (Received more than due, Return money not taken back yet). Until 27 Dec 2026 it
  added up every line above 0: Myntra's Rs 2.41 lakh were zone rebates and SPF claims Myntra had paid, only Rs 8,321 were listed.
* **Unpaid orders have an amount** (24 Dec 2026): a due Delivered line with no payment line gets SHOULD GET = its sale value times what the
  paid Delivered lines of the same account and order month got per rupee of sale value (else the account's, else the portal's),
  ESTIMATED = Yes. Tried on paid lines hidden from it: the total was within 1 % in three order months, one order within a few percent.
  A line without a sale value stays not known and is named. AJIO's amounts come from the invoice, never estimated.
* **Not paid, payout missing**: when 10 or more of the lines delivered on one day, and 10 % of them, have no payment (per account), a whole payout
  is not in the payment reports (MAIN, 23 Jun 2025: the postpaid payout is there, the prepaid one is not). Look for it in the portal and
  the bank first; these lines are kept out of the claim file. Needs the delivery day, so Myntra and Flipkart only.
  The page names each delivery day with the day the portal paid the other orders of it: that is the payout to look for (29 Dec 2026). A payout the owner
  said to leave (`recon.LEFT_BY_OWNER`: MAIN's of 23 Jun 2025, 625 orders) is counted under left out and no more shown as one to check; its orders stay in ORDERS and DELIVERED, their payment is not known. What is left is
  MAIN's prepaid payout of 16 Sep 2025: 118 orders delivered on 2 Sep 2025; the postpaid ones of that day were paid on the 16th.
* **Put right after the newest payment file** (25 Dec 2026, `recon.settled_since`): the payment files end with the last month, so an order paid in
  December stood as not paid till January. The portal's saved ORDERS MASTER files read the settlements up to yesterday: a problem line it finds
  PAID (a return: NOTHING DUE) on a later day is no problem any more, and RECEIVED is its amount. Nothing is asked of the portal again. An order
  with two lines of one SKU is left as it is. Orders master not read: said on the Telegram line.
* **Received too much**: Return money not taken back yet (a return whose sale was paid and nothing deducted) and Received more than due (over
  Rs 50; not when an SPF claim paid it). Nothing to claim; the portal may still deduct it.
* **A return the customer kept the piece of** (29 Dec 2026, `KEPT`): the sale's money is right, so its SHOULD GET is the sale's and it is no problem. AJIO: the SPF
  master says Not Picked Up (21 orders, Rs 8,697). Flipkart: the return was never completed and the order itself still says DELIVERED (38 orders, Rs 16,918); the return's
  status alone does not tell, `init` also stays on returns that came back. It stays in RETURN + RTO, as in the returns report. Flipkart's small fees given back
  (Rs 10 to 58) on a return whose sale was never paid are no sale not taken back either (14 orders).
* **A Myntra sale settled without its price** (29 Dec 2026): 2 of 80,000 payment lines have `customer_paid_amt` 0 and no commission beside a right settlement; what the customer
  paid is then the settlement and the fees the line names (`myntra.customer_paid`).
* **A month with nothing due is empty, never 0** (25 Dec 2026): SHOULD GET, RECEIVED, TO CLAIM and the rest of an order month none of whose
  orders is due yet are empty in the SUMMARY and a dash on the dashboard, beside the number of orders not due. The same where only cancelled orders of the
  month are known (29 Dec 2026: AJIO's old months, whose other orders are left out, stood at 0).
* **Debited, item not received** shows on the dashboard the sale money taken back (25 Dec 2026); before, it was the paise the return itself was short by.
  It is no line of the claim file: the SPF bots claim it.
* **Problems**: Delivered: Not paid, Payment taken back, Short paid. Return / RTO: Charged more than return fee / RTO fee;
  Debited, item not received (money taken back, the item known not back, no SPF claim paid, return over 45 days old: Myntra
  from the MYNTRA SPF MASTER's FINAL RETURN STATUS; AJIO from AJIO MASTER (SPF CLAIMS) by the AJIO SPF bot's own rules,
  matched on Cust Order No + Seller SKU: received in OMS Guru / ERP / POD / by hand = back, never picked up or pickup
  cancelled = not counted, else not back; Flipkart has no such source yet, so never; without a master the check is
  skipped and named). Cancelled: Charged on
  cancelled order. In Transit: Not dispatched in 7 days (Myntra Packed / WP and never picked up, Flipkart no dispatch date); Packed, never delivered
  (29 Dec 2026: Myntra leaves an order Packed that its courier picked up and lost; over 45 days after the pickup, or after the order when the file has
  no pickup day, and no claim paid or accepted: ask the courier, then raise the SPF claim. 12 of 13 orders called "Dispatch or cancel" were such.
  The orders master, which reads the newest orders and tickets and asks the couriers, has the last word: `recon.still_out`, 6 of the first 17 were none: come since, or
  their claim paid, accepted or rejected).
  ₹1 tolerance.
* **In Transit with money** (26 Dec 2026): In Transit is the status on the day the month's order report was saved. Myntra pays a sale only once
  it is delivered, so here such a line with its sale paid is Delivered, and with the money taken back too a Customer Return. Flipkart also paid parcels its courier was bringing
  back (27 Dec 2026), so its payment alone is no delivery; paid and taken back is an RTO. The
  monthly report's own tables keep In Transit.
* **A Flipkart sale paid again**: now and then Flipkart takes a sale back and pays it again (one piece, Sale Amount twice, Refund once). The sale is kept, so nothing counts as
  taken back (`PAID AGAIN`); if the piece did come back, it is Return money not taken back yet.
* **A Flipkart item of several pieces** (29 Dec 2026): the Orders report has a line for each state its pieces are in (1 DELIVERED and 1 RETURNED, 4 CANCELLED and 1
  RETURN_REQUESTED). The quantities add up (`one_line_per_item`; until then one line counted and the other pieces were lost): in all 5 such items with a settlement,
  June to Oct 2026, the sum is its Quantity. Cancelled pieces are a Cancelled line with no money. The Returns report writes quantity 1 for a parcel of 2 or 3
  pieces the courier brought back, so the pieces the Orders report calls returned count when they are more (`returned_units`): the refund is for all of them. A refund
  and the claim Flipkart paid (Protection Fund) belong to the returned pieces only (`OF_THE_RETURNED`).
* **A Flipkart sale reversed** (29 Dec 2026): Flipkart also takes a sale back by a Sale Amount below 0, its Refund staying 0. It counts as taken back (`SALE REVERSED`), unless
  the sale was paid again since.
* **A Flipkart settlement of 0** (29 Dec 2026): a delivered or moving order whose settlement has no sale and comes to 0 is not paid yet: NOT DUE YET, and Not paid once due.
* **Due**: a line is due `PAYMENT_DUE_DAYS_<PORTAL>` days after its order date (default Myntra 30, Flipkart 30, AJIO 60),
  counted to the latest payment date in the portal's payment data, not to today, so a payment report not yet fetched never
  shows lines as not paid; newer lines are NOT DUE YET.
* **Left out, never 0**: AJIO lines paid "As per monthly file" / "As per OMSGuru" (no SRM ledger line) and lines with "No
  Payment Report"; their count and months are on the Telegram line.
* **Not caught here**: a commission charged at the wrong rate: such a line is paid what Myntra / Flipkart computed and shows no
  difference. The fee check below reads the rates.
* Telegram: one line per portal (orders and rupees to claim, how many are estimates, missing payouts, what was left out).

## Fee check (24 Dec 2026)

Owner: the agreed rates are the ones the calculators already read of the portals. Made with every portal's business report
(`business_report.pipeline.fee_check`, `workings/fee_check/`) from the same saved PORTAL REPORTS, for the last 6 order months. Not on
`--facts-only`; `--no-upload` builds it without Drive. A failure is a ❌ Telegram line of its own and never stops the report. Nothing
is sent to a portal.

* **Output**: Drive `AGENT WORK/<PORTAL>/FEE CHECK/<PORTAL> FEE CHECK <FIRST MON-YY> TO <LAST MON-YY>.xlsx` (the older one goes to the
  trash). Sheets, a heading row and data only: **SUMMARY** (per order month and account: orders paid, checked, rate not saved, charged
  more, commission %, other fees), **CHARGED MORE** (the order lines on which commission and fixed fee
  together are more than Rs 1 over the saved rates, the largest first) and **NOT ON
  RATE CARD** (fees taken, and not given back by a return, that no calculator has a rate for). Beside it `FEES <PORTAL>.parquet`, what each
  paid order of the last 3 order months paid out: the MIS reads it (`docs/bots/mis.md`).
* **Dashboard**: each portal's Payments, side by side on Money > To claim (`fee_check/dash.py`, keys `fee_myntra`, `fee_flipkart`, `fee_ajio`).
* **Rates by day** (`fee_check/cards.py`): a line is checked against the rate of its own order day. A day, brand or category without a saved
  rate is counted as "rate not saved" and named, never judged.

| Portal | Rate | Since | How the line is checked |
|---|---|---|---|
| Myntra | the Myntra calculator's rate history (`docs/bots/myntra-calc.md`) | 1 Jun 2026 (back-filled 24 Dec 2026; earlier days with `history_from`) | the slab is the one of the order report's seller price; commission = rate x customer_paid_amt, GST in it. The Commission column also holds `commission_discount` and, when the TCS columns are 0, the TCS: both are taken out first. Fixed fee by the same slab, plus 18 % GST. Commission and fixed fee are judged together: in its sales Myntra takes a higher commission with a much lower fixed fee (seen on the first live run, 24 Dec 2026) |
| Flipkart | what Flipkart's own calculator quotes, saved daily by the listing file run (`docs/bots/flipkart-listing-file.md`) | the first run after 24 Dec 2026; past days cannot be read | commission = rate x (sale + offer + my share) + 18 % GST. A rate can change within a day: the highest of the day before, the day and the day after counts. Before the first saved day only the bill's own arithmetic is checked (charged against the rate printed on it) |
| AJIO | none: its margin is in no calculator | | shown, never judged: selling price less invoice value, per brand and month |
| Meesho, Nykaa, Amazon, Snapdeal | none | | no calculator and no payment report yet |

* **Not on the rate card**: Myntra: the extra amount per order (`commission_discount`), royalty and other forward charges, the seller price
  less the price Myntra settles on. Flipkart: franchise fee, shipping, reverse shipping, collection and the other fee columns. Ask the
  portal what they are for: the calculators do not count them, so a price made with them brings that much less.
* **Not checked**: Myntra's pick and pack and return logistics fees (their rates are only in the rate card PDF).
