# Orders master — `python run.py orders-master`

**When**: 1:00 PM IST daily (`orders-master.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), after the 9 AM batch and the claims
list. The current financial year every day, the year before it on Mondays too: its returns, payments and claims still move. The daily run
writes on Telegram only when something could not be read.
By hand: `/ordersmaster` (this year), `/ordersmaster 2025-26`, `/ordersmaster all`, `/ordersmaster ajio`, and `dry` with any of them for a trial.

**Why** (owner, 24 Dec 2026): there was no yearly sheet of the orders. An order can only be cancelled before dispatch, an RTO, delivered or a customer
return; beside it the owner wants our own status (cancel, RTO or return received; paid or unpaid), inside the claim window its ticket, the ticket's
status and the claim's payment, every amount, and the profit or loss against the cost. A file for each portal, with a summary.

**Result**: `AGENT WORK/<PORTAL>/ORDERS MASTER/<PORTAL> ORDERS MASTER <YYYY-YY>.xlsx` for Myntra, Flipkart and AJIO, April to March, and
each portal's Whole year on the dashboard. Nothing is sent to a portal.

| Sheet | What |
|---|---|
| SUMMARY | SECTION, PARTICULAR, a column for each order month, TOTAL: orders by scenario, our status, payment, amounts, claims, profit or loss. Pieces, but for rupees and the tickets (order lines) |
| ORDERS | one row per order line; an order of two styles has two |
| NOTES | when it was made, up to which day, what could not be read, and what the words mean |

## The columns

ORDERS has only the columns an order is read by (owner, 25 Dec 2026: no column that is of no use): ORDER DATE, ACCOUNT (Myntra), ORDER ID, SKU (the seller's), QTY, SCENARIO,
OUR STATUS, PAYMENT STATUS, PAID ON, SALE VALUE, NET RECEIVED, PRODUCT COST, PROFIT / LOSS, CLAIM FOR, CLAIM AMOUNT, CLAIM LAST DATE (not AJIO), TICKET ID and
TICKET STATUS (not Flipkart), CLAIM STATUS, CLAIM RECEIVED (not AJIO): 20 for Myntra, 17 for Flipkart and AJIO each. The portal's own status, the other dates, the reason, the UTR
and the single fees are in the business report's RAW DATA. `rows.build()` still works them all out, for SUMMARY and the checks; `rows.orders()` picks the sheet's.

* **SCENARIO**: the business report's final status with four differences, as this sheet follows an order to its end. A return counts whenever it
  came (the monthly report stops at the next month's 14th); a sale whose money the portal took back is a return; and a piece that went out and came back
  undelivered is an RTO, also when Myntra calls it cancelled after pickup, or when a portal still calls it on its way though the warehouse
  has it (only by the portal's word of today, not by an older saved report). A Myntra order packed and then cancelled that no courier took (no pickup, hub
  scan, shipped or RTO day) is CANCELLED BEFORE DISPATCH: Myntra's returns report, and so the business report, has it as an RTO, but the owner's RTO is one that
  came back after the pickup (audit, 25 Dec 2026: the courier has no pickup of any of the 24 asked). AJIO gives a shipment date to orders that never left, so there a
  cancelled order stays cancelled.
* **OUR STATUS**: RECEIVED by the warehouse's GRN lines (`ERP TO OMSGURU RETURN.xlsx`: the order, or for Myntra and Flipkart the AWB the piece came
  back on), the SPF masters, and OMSGuru for a return. NOT RECEIVED only when a source that would know says so: the SPF master, or the GRN lines for a
  piece that came back since their first day (August 2026). The lines carry the portal's order id in ITEM ID when they have no other (checked
  25 Dec 2026: right on every Flipkart and Meesho line that has both). A piece booked with no id at all could be any return of its SKU of that day's courier
  batch: a return it could be is NOT KNOWN, no claim (`return_recon.recon`, the same rule there); one with a ticket keeps NOT RECEIVED, and so does one on
  the return reconciliation's NOT RECEIVED sheet, as that gives each such piece to one return of all portals together (29 Dec 2026); there OMSGuru's word that it came does
  not count either, only a GRN line or the SPF master. Its rows are found by the portal's own order id, else by the seller's (Myntra EXIM's carry that one). It is counted from the day the portal delivered the piece back (Flipkart's Returns report, the
  SPF masters): over `RETURN_RECON_GRACE_DAYS` (3) days ago, as in `return-recon`, so both say the same. No such day known: 45 days after the
  return was made, or 15 when the portal says it is back and no SPF master has the return. Before that it is ON THE WAY; without a source NOT KNOWN. SJIT, FBM and FBF returns go
  to the portal's warehouse. AJIO's NOT PICKED UP: the courier never took it from the customer; also
  a return AJIO has neither a status nor a challan for when its claim days (90 from the request) are over, its sale paid and nothing taken back
  (`ajio_spf.claims.never_handed_over`), whatever the team wrote for its ticket: nothing comes back and nothing is to claim. Until then it is claimed, as AJIO mostly takes the money back later. An RTO of AJIO's the courier never took from us (29 Dec 2026) never left:
  CANCELLED BEFORE DISPATCH, NOT DISPATCHED, no product cost lost (unless AJIO paid it and kept it paid). Flipkart's NOT PICKED UP (29 Dec 2026): a customer's
  return never completed whose order still says DELIVERED, over 45 days after it was asked for: its sale is PAID. PIECE BACK WITH US: booked in, though the portal calls it
  delivered. OMSGuru alone does not say that: it calls orders received back that AJIO paid as delivered and the warehouse never booked in.
  IN TRANSIT is three things, all also in the SUMMARY (25 Dec 2026): TO DISPATCH is still with us, AT PORTAL WAREHOUSE is the same for an SJIT, FBM or FBF order, which the
  portal sends from its own warehouse (27 Dec 2026), WITH COURIER has left. Not left is, for Myntra, status
  Packed and no pickup day; for Flipkart, no dispatch day; for AJIO, a status before Shipped and no pickup time in its order report or in the AJIO TAT master (its shipment
  date is the day the label was made). A booked piece belongs to the line whose AWB it came back on; only without one does the order id with the SKU decide.
  A month's order report is saved early in the next month, so an order of its last days kept its In Transit for good (26 Dec 2026). Now two others tell. Its money: Myntra's
  sale paid = DELIVERED, a sale paid and taken back = CUSTOMER RETURN (Flipkart: RTO); claim money alone is no delivery, nor is Flipkart's payment, as it also paid parcels
  that were on their way back. Then the courier (27 Dec 2026, `sources.by_couriers`, as in `order-recon`): every order out over 20 days that is still on its way is asked about. Delivered =
  DELIVERED, turned round or brought back = RTO, no scan and no pickup day = TO DISPATCH (NOT DISPATCHED once it is late), scanned lately = WITH COURIER.
  LOST WITH COURIER: the courier says so, or it went out over 45 days (AJIO 60) before the last payment read, was not scanned in as many days, and the portal has not
  called it delivered, cancelled or returned (its status RTO = RTO). Couriers forget old parcels: the NOTES sheet names the lost ones the courier has no record of, to be looked at on the
  portal before a claim. A lost one's product cost is a loss and its claim's last date is not known to us; one whose sale stays paid is PAID and no claim. A courier that does not answer is named, and
  the portal's files alone decide.
  Flipkart's replacement is a second line of the same order and SKU, and until 25 Dec 2026 its piece could stand on the line it replaced (checked
  on the returns of Aug to Dec 2026: none is left).
* **NET RECEIVED of AJIO** is what AJIO cleared; an invoice posted and not paid yet stands in the SUMMARY's INVOICED BY AJIO, NOT PAID YET, and its order is
  NOT DUE YET and PENDING (`docs/bots/business-report.md`).
* **PAYMENT STATUS** and the payment claims are the payment reconciliation's (`payment_recon/recon.py`), so they agree with `claims-due`.
  An order of a payout the owner said to leave (`recon.LEFT_BY_OWNER`) has a payment not known. The NOTES sheet says how many pieces have a payment not known, of which days, and names such a payout (29 Dec 2026).
* **PRODUCT COST, PROFIT / LOSS**: net received less the MasterSheet's cost (of today) of a piece that is gone: delivered, not received, not picked up. A
  piece that is back costs nothing. An order whose money is not final is PENDING, one without a cost COST NOT KNOWN; neither is in the totals
  and both have an empty PROFIT / LOSS cell.
  A return of which nobody knows whether it is back counts no cost, as in the P&L.
* **CLAIM**: what for, the amount (a lost piece: what the portal took back for it), the last date, ticket, and CLAIM STATUS, where TO CLAIM NOW is a claim not raised whose
  window is open: filter on it for the list. A lost Myntra return is
  claimed within the SPF bot's days (7 after it was delivered back, else 60 to 120 after it was made); Flipkart's 7 days count from the settlement that
  took the money back; AJIO's lost return the SPF bot's days (from 6 after it was delivered back, else 60 to 90 after it was made); its payment claims have no last date we know of. SUMMARY's TO CLAIM NOW counts only what is not raised and still open, in two parts: PAYMENT (not
  paid, short paid, charged too much: the same claims as the daily `claims-due` list) and NOT RECEIVED (pieces the portal took the money back for that the
  warehouse never got; not in that list). The SPF bots raise Myntra's and AJIO's lost returns; Flipkart's are raised by hand. A lost piece also
  charged too much (AJIO took the same return's money twice) has two claims on one line: it shows the lost piece's, without the extra charge, until that ticket is closed,
  rejected or paid, or its window is over; then the charge is TO CLAIM NOW, and the old ticket stays beside it.
  `return-recon` lists only what the portal says it delivered back, so a piece lost on its way back (no delivery day) is NOT RECEIVED here and not there; that is
  no mismatch. The SUMMARY and the dashboard's Whole year say how many are which: DELIVERED BACK, NOT IN THE ERP and LOST ON THE WAY BACK (29 Dec 2026).
* **An order stands in one year only** (29 Dec 2026): Flipkart's Sales Report dates an item it invoices again by that day, up to 17 days after its order, so a run of this
  year alone took 38 orders of March for April's. It now reads the Orders report of the month before the year too (`sources.orders_before`) and leaves that month out.
* **Several pieces of one Flipkart item** (29 Dec 2026): the pieces cancelled, returned and kept are a line each, with their own money (`docs/bots/business-report.md`).

## Sources

| Source | For |
|---|---|
| PORTAL REPORTS from April on | the orders, returns and settlements of the saved months, read by the business report's own builders |
| `claims_due/sources.py` | Myntra's and Flipkart's days after them: the 9 AM batch and the portals' own settlements |
| The 9 AM batch and the SRM ledger | the same for AJIO. Of Flipkart and AJIO the batch's returns (90 days) and orders (60 days) also bring the saved months up to date: a month saved early misses returns and credit notes AJIO gave later, and returns Flipkart cancelled since |
| `AJIO_TAT_MASTER.xlsx` | the courier's pickup scan where AJIO's order report has no pickup time |
| the couriers' tracking (`awb_tracker`) | where an order out over 20 days and not finished is |
| `ERP TO OMSGURU RETURN.xlsx`, the SPF masters, `TICKET MASTER.xlsx`, MasterSheet | received pieces, tickets, costs |

## Never shown wrong

* A portal that cannot be made is named, its last file stays, and the run ends failed so the watcher sees it. No cost at all: nothing is made.
* The days after the saved months cannot be read (a Myntra account by itself): the lines end there, named in NOTES, on Telegram and on the dashboard.
* Only Flipkart's newest settlements cannot be read (its report centre failed on 26 Dec 2026): its new orders and returns are there, the payment of what is still open is NOT KNOWN.
* **A file that has more stays** (29 Dec 2026): when a run cannot read a part that the file on Drive has (an account's or portal's days after the saved months, a month's
  payments, the GRN lines, the SPF master, the return reconciliation), that file and the dashboard's numbers stay, Telegram names what was missing and the run ends as failed.
  Only after 2 days (`pipeline.KEEP_DAYS`) does a file without that part take its place, with the gap under LEFT OUT (`pipeline.kept`).
* No GRN lines or no SPF master: named; no piece is called not received by a source that was not read.

**Not in it yet**: Flipkart's ticket ids (no file of ours has them; the claim money paid is shown), and Flipkart's sale value before the settlement. AJIO's
ledger does not say which payment is a claim's, so a closed AJIO ticket is CLOSED, not PAID. Meesho, Nykaa, Amazon, Snapdeal and Myntra EXIM
have no payment report. Flipkart's saved reports start in February 2026.

**On the dashboard**: keys `orders_master_myntra`, `orders_master_flipkart`, `orders_master_ajio` (this year's SUMMARY and every year's file) and `run_orders_master`.
