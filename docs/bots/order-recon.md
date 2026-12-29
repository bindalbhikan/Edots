# Order reconciliation — `python run.py order-recon`

**When**: 11:30 AM IST daily (`order-recon.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), on the order reports the
9 AM batch saved. By hand: `/orderrecon`, or `/orderrecon dry` for a trial that sends and saves nothing.

**Result**: only the orders stuck between two steps (owner, 24 Dec 2026): `AGENT WORK/ORDER RECON/ORDER RECON.xlsx` (the same file every
day: SUMMARY, STUCK ORDERS, NOT JUDGED with the reason of each, NOTES), a short Telegram message with that Excel, and the dashboard's Stuck orders (each portal's own under its Orders). It only
reads: no portal is asked for a report, nothing is changed in OMSGuru, the ERP or VMS.

**The courier has the last word** (owner, 25 Dec 2026: "orders shown as stuck are already in transit"). Until then the list went by OMSGuru's and
the portals' status, which run behind: all 19 Nykaa parcels it called not picked up were delivered or on their way. Now those records only
say which parcels to ask about, and the courier's own scans decide (`couriers.py`). The payment step is gone too: 1,476 of that day's
1,706 lines were unpaid orders, some from May 2025, and no parcel was stuck in any of them.

## The steps

Every parcel (channel, order id, AWB) of the last `ORDER_RECON_DAYS` (60) days is at one place. It is listed when:

| Stuck at | Listed when |
|---|---|
| Portal to OMSGuru | on the portal's order report, not cancelled, ordered before today, and OMSGuru has neither its order id nor its AWB |
| OMSGuru to ERP packing | no ERP label print, and: New / Pending / Processing / Packed past its SLA (no SLA: 2 days after the order), or Ready to ship 2 days after the order |
| ERP packing to video | Myntra: label printed in the last 15 days, before today, no VMS scan, not picked up |
| Packing to pickup | more than 2 days after the courier got the label, and the courier has not scanned the parcel |
| Pickup to delivery | picked up, not delivered, and no scan at all for 5 days (XpressBees 8), or the courier calls it lost |
| Return to warehouse | a return or RTO that started more than 21 days ago, that the portal's own fresh return report calls open, not booked in by us, and no scan for longer than its courier's returns take after their last scan (below), or lost (the courier says so, or Myntra's "RTO Lost") |

Not listed, and why:

* **Late, still moving**: over 10 days on its way (a return over 21), but scanned in the last days. Counted on the SUMMARY sheet, on Telegram and on the
  dashboard beside the list, never in it.
* **Delivered back, not booked in by the warehouse**: that is `return-recon`'s list (Returns > Not received).
* **Not paid**: on each portal's Payments (`business-report`) and, while it can be claimed, in `claims-due`.
* **A return the customer still has**: a pickup that failed its quality check, was cancelled or has not happened yet.
* **An RTO called before the pickup**: the parcel never left us. If the order is not cancelled yet it stands at "Packing to pickup" with its own
  advice (put the piece back in stock), not "ask for the pickup".

The day limits come from real parcels of October to December 2026. Longest wait between two scans of a parcel that was delivered: for 99 of 100, 4.2
days with Flipkart's courier (666 parcels) and 3.5 with Blue Dart (298); XpressBees up to 7.1 (40).

**A return goes silent before it is back** (measured 25 Dec 2026 on about 1,100 returns that did come back). Ekart's page ends at "Picked Up" for 256 of 332
customer returns and at "Marked RTO" for 226 of 350 RTOs, and 98 of 100 of them reach us within 11 and 14 days of that scan (longest 22); Shadowfax shows one scan
("Shipment has been received"), Blue Dart ends at "Returned To Origin At Shipper's Request": 98 of 100 back within 20 days. So a return counts as silent
only after 15 days with Ekart and 21 with Shadowfax and Blue Dart (`couriers.QUIET_BACK`), and even then only if the portal's fresh report still calls it open.

## Sources

| Source | For |
|---|---|
| OMSGuru order list, every channel | the middle of the way; without it the run fails |
| Order reports: Myntra per account (the partner portal's 30-day job; SJIT / FBM left out), Flipkart (FBF left out), AJIO + returns, from DAILY REPORTS | what the portal says: pickup, delivery, return, cancel |
| AJIO TAT master | pickup times AJIO's own report lacks |
| ERP report 62 (label prints) and GRN | packing; returns back in the warehouse, by the parcel's or the return's own AWB, or by the order id in the GRN's item id when the order is one parcel with one piece |
| VMS scans, 15 days; the VMS workbook's hidden Myntra numbers | packing video |
| The couriers' own tracking (`awb_tracker/`): every parcel that looks stuck or cannot be judged, and every one on its way for 5 days or more | where the parcel is |
| Flipkart's (last 135 days) and AJIO's return reports; for Myntra `MYNTRA SPF MASTER.xlsx` and EXIM's return delivery report | which returns the portal calls delivered back to us, and the return's own AWB (else OMSGuru's order page) |
| RETURN IN TRANSIT of the Myntra and AJIO SPF masters; Flipkart's order reports of the months before | open returns of orders older than the 60 days, up to 120; the SPF ticket already raised, which then stands under WHAT TO DO |
| OMSGuru's return page, for the returns about to be listed | whether we booked it in: then it is finished; a page that did not answer: NOT JUDGED. Every SKU of the parcel must be in |

OMSGuru and the portals are joined on the AWB, else on the order id when the order is one parcel on the portal, or when both sides have as many parcels of it left:
the ones without a number yet (not packed) are the same, and so is a last one on each side (it was handed to another courier). A Flipkart return is joined to its order on the
item id: the order report can still say DELIVERED or READY_TO_SHIP while the return is open.

**Which number is asked**: OMSGuru's and the portal's, when they differ. Flipkart hands about 1 in 15 parcels (55 of 836 on their way on 25 Dec 2026) from Ekart to
Delhivery, Shadowfax or XpressBees: Ekart's own page then ends at "Pickup From Seller" and only the number in the order report's
`delivery_tracking_id` is still scanned. Pieces of one parcel that come back on numbers of their own are each asked. The list shows the number that is stuck.

## Never shown wrong

* A parcel that looks stuck but whose courier does not answer, or does not know the AWB, is NOT JUDGED, never stuck. A courier that did not
  answer is named in the notes. Cocoblu's own courier (12 digits, 37...) has no tracking we can read, and OMSGuru does not follow it either.
* Ekart writes "Dispatched to ..." together with the label: that is no pickup (`awb_tracker/couriers/ekart.py`).
* A Flipkart parcel that ends at "Pickup From Seller", and whose number in Flipkart's report is not known or gives no answer, was perhaps handed to another
  courier: NOT JUDGED.
* A return is stuck only where the portal's own return report has it and does not call it delivered back. The courier alone cannot tell (above). With no line in
  that report (Myntra: in the SPF master's RETURN IN TRANSIT), the report not read, or no report at all (Meesho, Nykaa, Amazon ...), it is NOT JUDGED, unless the courier itself calls it lost. The one
  exception: a parcel that turned round on its way out, with XpressBees or Delhivery, which scan the delivery back too.
* A month's Flipkart Returns file says what was so on the day it was saved: an open return in a file older than 10 days is NOT JUDGED.
* AJIO's courier column stays on "Return Intransit" for most returns it calls delivered: Return Status and Return Delivered Date count too, the SPF
  bot's rule (`ajio_spf/claims.py`).
* A source that fails, or whose data ends more than 3 days ago, is left out and named in the notes. Parcels it would have told about are
  NOT JUDGED on the SUMMARY sheet, neither stuck nor fine.
* A portal account with under 90% of its orders found in OMSGuru is left out and named (the ids do not fit).
* A channel with under 70% of its sent parcels labelled in the ERP is packed elsewhere: a missing label is not listed. The same for a VMS
  with under 70% of the labelled parcels scanned.
* A channel with no portal report (Meesho, Nykaa, Amazon ...) is followed past packing only if OMSGuru moved at least 80% of its parcels
  older than 15 days on.
* A parcel booked in under the number it went out on counts as back whole. When only one of its pieces came back, the other is not on this list (one parcel in
  90 days of Flipkart returns, 25 Dec 2026).
* Myntra orders older than 30 days have no fresh report: what the GRN, OMSGuru and the SPF master's RETURN IN TRANSIT show is judged. A return open there is open here
  too, with its day and its own AWB, even where OMSGuru still calls the order delivered; PORTAL ORDER ID and PORTAL STATUS come from it as well.
* SKU and QTY of a return are those of the pieces that are stuck, not of the whole parcel or order. VALUE is the parcel's, so a part of a parcel has none.
* A courier's call back ("Shipper Instructed To Rto", "ShipmentRtoConfirmed") is no pickup. The AJIO TAT master can hold its time as the pickup time: a pickup dated on the
  day of the call back or later is that call itself, and the parcel never left us. A pickup dated before it, with no pickup scan at the courier: NOT JUDGED.
* A piece Flipkart holds (`APPROVAL_HOLD`: the other size of an exchange, until Flipkart releases it) is not to be packed yet, though OMSGuru has it as New past
  its SLA: it is ON TIME, and listed as not packed only from the day Flipkart approves it.
* An AJIO return with an empty SELLER SKU (its newer listings) is named by its JioCode from the order reports (`business_report.ajio.with_skus`).
* An AJIO return with Return QTY 0 and neither a status nor a challan was called off: no parcel exists.
* SUMMARY: PARCELS = steps 2 to 6 + FINISHED + CANCELLED + ON TIME + LATE, STILL MOVING + NOT JUDGED. Step 1 comes from the portal's report and stands beside it.

FIRST LISTED is kept from the last file (the same step and order, with the same SKU or the same AWB), so "new today" counts orders not listed before. If the file is deleted, every order starts anew.

CARRIED BY, COURIER SAYS and LAST SCAN stand beside every order, so each line can be checked against the courier's page. The run's log names every
parcel whose place the courier changed, and why a return the portal still calls open is not on the list: "Settled return:" (the SPF master has it received, paid, accepted
or with the courier's POD) and "Open at the portal, not listed:" (booked in, delivered back, or still moving).

**On the dashboard**: key `order_recon` (every count, `late`, `not_judged`, and the 300 longest stuck orders of each step) and `run_order_recon`. A run with
`--no-upload` leaves Drive and the dashboard alone; `--no-telegram` sends nothing.

**Settings**: `ORDER_RECON_DAYS`, `ORDER_RECON_WAIT_MINUTES` (3: how long to wait for Myntra's morning job), `ORDER_RECON_TRACK_CAP`
(5000: the most parcels to ask the couriers about; the ones over it are named in the notes).
