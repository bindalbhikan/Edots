# Return reconciliation - `python run.py return-recon`

**When**: 9 PM daily (`return-recon.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), after the 8 PM ERP to
OMSGuru run. By hand: Menu > Reports & MIS > Returns not received, `/returnrecon`, or the workflow. On a PC: `--no-upload` (nothing on Drive or the
dashboard), `--no-telegram`.

**What it does** (owner, 24 Dec 2026): finds the returns a portal, or its courier, calls delivered back to us that the warehouse never booked
in, for every portal. **It only reads**: no claim is raised and nothing is written on a portal or in OMSGuru. The SPF bots still raise the
Myntra and AJIO claims.

**What the warehouse booked in**: the GRN lines of `AGENT WORK/ERP TO OMSGURU RETURN.xlsx` (8 PM run). Older than 48 hours, or missing: the run
fails, since every return would look missing.

| Portal | Delivered back, from | Reaches back to |
|---|---|---|
| Flipkart | Returns report: the last 90 days of the 9 AM batch's files and the months in PORTAL REPORTS; `completed`, not FBF | the last 3 months and this one |
| Myntra MAIN, DBCC, FMCC | `MYNTRA SPF MASTER.xlsx`, what it already found included; SJIT and FBM go to Myntra's warehouses and are left out | the master |
| Myntra EXIM | the Returns and Return Delivery jobs the 9 AM batch made on the portal | those jobs |
| AJIO | `AJIO MASTER.xlsx`, sheet RETURN DELIVERED | the master |
| Every other OMSGuru channel (Meesho, Nykaa, Amazon, Snapdeal ...) | no portal report: OMSGuru's open returns (Return Init, Cancel Init) of the last `RETURN_RECON_ORDER_DAYS` (90) days of orders whose courier says they are back. One with no return AWB, or whose courier does not know it, is counted in a note, not guessed | 90 days |

**Matching** (`recon.assign`, the orders master's too): by return AWB, then forward AWB (an RTO comes back on it); once every return has the pieces of its own AWBs, by the order with
the same SKU, to the return that came back nearest before the booking (25 Dec 2026: Flipkart's replacement is a second line of the same order and SKU, and
its piece could be taken by the line it replaced). One booked piece answers
one return. A Flipkart order and its items share the first 16 digits. The order id is read from the sheet's ITEM ID too (`order_of_item`, 25 Dec 2026):
Flipkart's, Meesho's and Amazon's lines often have it only there, and until then the orders master called 236 booked Flipkart returns of Oct to Dec 2026 not received.

**Our own SKU** (25 Dec 2026, `sources.our_skus`): the ERP books a piece by MasterSheet's MASTER SKU, and a design listed again under a new
name keeps its first one there. Each return carries both SKUs, and the sale value is looked up by ours. A piece booked in for the order
under another SKU, which no other return took, makes the return TO CHECK (a wrong size or design typed in), not missing. On the Flipkart
returns of Oct to Dec 2026 the missing ones went from 309 to 184 before OMSGuru was asked.

**Pieces booked with no id at all** (no order, item or AWB): one can be any return of its SKU that came with that day's courier batch (each batch has its
day in the remark). They are compared last, after OMSGuru was asked (`without_id`): a return OMSGuru received is that piece; one still missing, with no
ticket, is TO CHECK with the piece's day in the note, never a claim.
Text the warehouse scanned from a label in place of an AWB ("(30 X 25 X 3) CM", "PREPAID: DO NOT COLLECT CASH"; 579 of 41,417 GRN lines on 29 Dec 2026) is no
AWB: such a piece has no id. Stock back from a portal's own warehouse (SJIT, FBF in the remark) with no real id is no return. An ITEM ID that is a Flipkart FSN
tells the piece is a return of Flipkart's: it can be one delivered back up to 3 days before its GRN, and is never another portal's.

| Status | Meaning | Sheet |
|---|---|---|
| NOT RECEIVED | delivered back, no GRN, not received in OMSGuru either: search the warehouse, then claim | NOT RECEIVED |
| FEWER PIECES BOOKED | its AWB or order was booked in with fewer pieces than came back | NOT RECEIVED |
| LOST PER PORTAL | the portal itself calls it lost | NOT RECEIVED |
| IN OMSGURU, NOT IN ERP | received in OMSGuru, by the courier's POD or by hand, no GRN: book it, do not claim it | BOOK IN ERP |
| TO CHECK | no delivery date, OMSGuru could not be asked or has the order without this SKU, a piece of the SKU was booked in that day with no id, or one of the order under another SKU | TO CHECK |
| WAITING FOR GRN | delivered in the last `RETURN_RECON_GRACE_DAYS` (3) days | WAITING |

**BOOK IN ERP of AJIO and Myntra** (25 Dec 2026, `recon.match`): their SPF masters bring their returns already received, so until then this stood at 0,
which was not true. A return its master calls received is now looked for in the GRN sheet too, and is to book in when no piece can be it. Not
counted: one paid by the portal or never picked up, one whose master says the ERP has it, one that came back before the sheet's first day
(1 Aug 2026), in the last 3 days, or in days when over a quarter of the pieces were booked with no id. It is never a claim.

**A claim Flipkart has paid** (27 Dec 2026, `recon.claims_paid`): a return still missing after OMSGuru was asked whose claim Flipkart paid (CLAIM RECEIVED of its
ORDERS MASTER, 40 % of the sale value or more) is settled, as one Myntra paid is. It leaves the list, and a note gives the number and the money. On 26 Dec
these were 6 of 61, all LOST PER PORTAL. One payment settles one return. When the master cannot be read they stay on the list and a note says so.

**An AJIO RTO the courier never took from us** (29 Dec 2026, `ajio_spf.claims.never_left`): AJIO marks it delivered back, but no parcel ever left. It is not listed; a note
gives the number and the orders, to look for the pieces in the warehouse (3 of 109 that day).

**NO ORDER ID IN ERP** (25 Dec 2026), a fifth sheet: returns OMSGuru received whose GRN has no order id, or another SKU. They are received and count
so; the sheet tells the orders master, which calls a return with no GRN of its own not received (43 of Flipkart's 90 were these).

**Result**: Drive `AGENT WORK/RETURN RECON/RETURN RECONCILIATION.xlsx` (SUMMARY and the five sheets above), one Telegram message with the list
as Excel, and the dashboard's Returns > Not received, and each portal's own (key `return_recon`: the figures per portal and the latest 300 rows). VALUE is the sale value where
known (Flipkart: the saved OMSGURU REPORT months); not known is empty, never 0, and the total says for how many pieces it is known.

**Open rows stay open**: a row its source no longer shows (older than the window, or the source failed) is read back from the last workbook
and checked again until a piece is booked in. Not for the SPF masters, which hold every return themselves.

**Failures**: a portal whose source failed or is older than 48 hours is named on Telegram and shown as a dash on the dashboard, never as 0; the others
still go out. No portal readable: the run fails.
