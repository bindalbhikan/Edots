# Order reconciliation — `python run.py order-recon`

**When**: 11:30 AM IST daily (`order-recon.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), on the order reports the
9 AM batch saved. By hand: `/orderrecon`, or `/orderrecon dry` for a trial that sends and saves nothing.

**Result**: only the orders stuck between two steps (owner, 24 Dec 2026): `AGENT WORK/ORDER RECON/ORDER RECON.xlsx` (the same file every
day: SUMMARY, STUCK ORDERS, NOTES), a short Telegram message with that Excel, and the dashboard's Stuck orders (each portal's own under its Orders). It only
reads: no portal is asked for a report, nothing is changed in OMSGuru, the ERP or VMS.

## The steps

Every parcel (channel, order id, AWB) of the last `ORDER_RECON_DAYS` (60) days is at one place. It is listed when:

| Stuck at | Listed when |
|---|---|
| Portal to OMSGuru | on the portal's order report, not cancelled, ordered before today, and OMSGuru has neither its order id nor its AWB |
| OMSGuru to ERP packing | no ERP label print, and: New / Pending / Processing / Packed past its SLA (no SLA: 2 days after the order), or Ready to ship 2 days after the order |
| ERP packing to video | Myntra: label printed in the last 15 days, before today, no VMS scan, not picked up |
| Packing to pickup | more than 2 days after the label (else OMSGuru's pack log, else the order) and not picked up |
| Pickup to delivery | more than 10 days after the pickup, neither delivered nor returned |
| Return to warehouse | more than 21 days after the return, the RTO or a cancel after pickup started, not in the ERP's GRN nor received in OMSGuru |
| Delivery to payment | "Not paid" in the portal's newest PAYMENT RECON workbook, the same lines, so the two numbers agree (all its months, not only 60 days) |

The day limits come from real parcels of October to December 2026, where 98 of 100 are quicker. When only an earlier date is known (the
order's, not the pickup's), 14 days are added.

## Sources

| Source | For |
|---|---|
| OMSGuru order list, every channel | the middle of the way; without it the run fails |
| Order reports: Myntra per account (the partner portal's 30-day job; SJIT / FBM left out), Flipkart (FBF left out), AJIO + returns, from DAILY REPORTS | what the portal says: pickup, delivery, return, cancel |
| AJIO TAT master | pickup times AJIO's own report lacks |
| ERP report 62 (label prints) and GRN | packing, returns back in the warehouse |
| VMS scans, 15 days; the VMS workbook's hidden Myntra numbers | packing video |
| PAYMENT RECON workbooks | not paid |

OMSGuru and the portals are joined on the AWB, else on the order id when the order is one parcel on the portal.

## Never shown wrong

* A source that fails, or whose data ends more than 3 days ago, is left out and named in the notes. Parcels it would have told about are
  NOT JUDGED on the SUMMARY sheet, neither stuck nor fine.
* A portal account with under 90% of its orders found in OMSGuru is left out and named (the ids do not fit).
* A channel with under 70% of its sent parcels labelled in the ERP is packed elsewhere: a missing label is not listed. The same for a VMS
  with under 70% of the labelled parcels scanned.
* A channel with no portal report (Meesho, Nykaa, Amazon ...) is followed past packing only if OMSGuru moved at least 80% of its parcels
  older than 15 days on.
* Myntra orders older than 30 days have no fresh report: only what the GRN, or OMSGuru's delivered / cancelled, shows is judged.
* SUMMARY: PARCELS = steps 2 to 6 + FINISHED + CANCELLED + ON TIME + NOT JUDGED. Steps 1 and 7 come from other lists and stand beside it.

FIRST LISTED is kept from the last file, so "new today" counts orders not listed before. If the file is deleted, every order starts anew.

**On the dashboard**: key `order_recon` (every count, and the 300 longest stuck orders of each step) and `run_order_recon`. A run with
`--no-upload` leaves Drive and the dashboard alone; `--no-telegram` sends nothing.

**Settings**: `ORDER_RECON_DAYS`, `ORDER_RECON_WAIT_MINUTES` (3: how long to wait for Myntra's morning job).
