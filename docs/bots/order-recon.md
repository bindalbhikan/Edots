# Order reconciliation — `python run.py order-recon`

**When**: 11:30 AM IST daily (`order-recon.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), on the order reports the
9 AM batch saved. By hand: `/orderrecon`, or `/orderrecon dry` for a trial that sends and saves nothing.

**Result**: only the orders stuck between two steps (owner, 24 Dec 2026): `AGENT WORK/ORDER RECON/ORDER RECON.xlsx` (the same file every
day: SUMMARY, STUCK ORDERS, NOTES), a short Telegram message with that Excel, and the dashboard's Stuck orders (each portal's own under its Orders). It only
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
| Return to warehouse | a return or RTO that started more than 21 days ago, not back, and no scan at all for 5 days (XpressBees 8), or lost |

Not listed, and why:

* **Late, still moving**: over 10 days on its way (a return over 21), but scanned in the last days. Counted on the SUMMARY sheet, on Telegram and on the
  dashboard beside the list, never in it.
* **Delivered back, not booked in by the warehouse**: that is `return-recon`'s list (Returns > Not received).
* **Not paid**: on each portal's Payments (`business-report`) and, while it can be claimed, in `claims-due`.
* **A return the customer still has**: a pickup that failed its quality check, was cancelled or has not happened yet.

The day limits come from real parcels of October to December 2026. Longest wait between two scans of a parcel that was delivered: for 99 of 100, 4.2
days with Flipkart's courier (666 parcels) and 3.5 with Blue Dart (298); XpressBees up to 7.1 (40).

## Sources

| Source | For |
|---|---|
| OMSGuru order list, every channel | the middle of the way; without it the run fails |
| Order reports: Myntra per account (the partner portal's 30-day job; SJIT / FBM left out), Flipkart (FBF left out), AJIO + returns, from DAILY REPORTS | what the portal says: pickup, delivery, return, cancel |
| AJIO TAT master | pickup times AJIO's own report lacks |
| ERP report 62 (label prints) and GRN | packing; returns back in the warehouse, by AWB, or by the order id in the GRN's item id when the order is one parcel with one piece |
| VMS scans, 15 days; the VMS workbook's hidden Myntra numbers | packing video |
| The couriers' own tracking (`awb_tracker/`): every parcel that looks stuck or cannot be judged, and every one on its way for 5 days or more | where the parcel is |
| Flipkart's and AJIO's return reports; for Myntra `MYNTRA SPF MASTER.xlsx` and EXIM's return delivery report | which returns the portal calls delivered back to us, and the return's own AWB (else OMSGuru's order page) |

OMSGuru and the portals are joined on the AWB, else on the order id when the order is one parcel on the portal.

## Never shown wrong

* A parcel that looks stuck but whose courier does not answer, or does not know the AWB, is NOT JUDGED, never stuck. A courier that did not
  answer is named in the notes. Cocoblu's own courier (12 digits, 37...) has no tracking we can read, and OMSGuru does not follow it either.
* Ekart writes "Dispatched to ..." together with the label: that is no pickup (`awb_tracker/couriers/ekart.py`).
* A return is stuck only where the portal's own return report has it and does not call it delivered back. The courier alone cannot tell: Ekart's and
  Shadowfax's last scan of a return is at their own hub, days before it is handed to us (25 Dec 2026: of the 45 Flipkart returns
  Ekart showed silent, the last 45 days' report alone calls 32 completed). With no line in that report, or the report not read, it is NOT JUDGED.
* AJIO's courier column stays on "Return Intransit" for most returns it calls delivered: Return Status and Return Delivered Date count too, the SPF
  bot's rule (`ajio_spf/claims.py`).
* A source that fails, or whose data ends more than 3 days ago, is left out and named in the notes. Parcels it would have told about are
  NOT JUDGED on the SUMMARY sheet, neither stuck nor fine.
* A portal account with under 90% of its orders found in OMSGuru is left out and named (the ids do not fit).
* A channel with under 70% of its sent parcels labelled in the ERP is packed elsewhere: a missing label is not listed. The same for a VMS
  with under 70% of the labelled parcels scanned.
* A channel with no portal report (Meesho, Nykaa, Amazon ...) is followed past packing only if OMSGuru moved at least 80% of its parcels
  older than 15 days on.
* Myntra orders older than 30 days have no fresh report: only what the GRN, or OMSGuru's delivered / cancelled, shows is judged.
* SUMMARY: PARCELS = steps 2 to 6 + FINISHED + CANCELLED + ON TIME + LATE, STILL MOVING + NOT JUDGED. Step 1 comes from the portal's report and stands beside it.

FIRST LISTED is kept from the last file, so "new today" counts orders not listed before. If the file is deleted, every order starts anew.

CARRIED BY, COURIER SAYS and LAST SCAN stand beside every order, so each line can be checked against the courier's page. The run's log names every
parcel whose place the courier changed.

**On the dashboard**: key `order_recon` (every count, `late`, `not_judged`, and the 300 longest stuck orders of each step) and `run_order_recon`. A run with
`--no-upload` leaves Drive and the dashboard alone; `--no-telegram` sends nothing.

**Settings**: `ORDER_RECON_DAYS`, `ORDER_RECON_WAIT_MINUTES` (3: how long to wait for Myntra's morning job), `ORDER_RECON_TRACK_CAP`
(5000: the most parcels to ask the couriers about; the ones over it are named in the notes).
