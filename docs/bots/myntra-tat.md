# Myntra courier scorecard — `python run.py myntra-tat`

**When**: 6:30 PM IST daily (`myntra-tat.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: run the workflow.

**Result**: one Telegram message, nothing written.

* Pickup: the partner portal's Seller_Orders_Report of MAIN, DBCC and FMCC (`MYNTRA_TAT_ACCOUNTS`),
  column "fmpu date" (first-mile pickup): the 30-day orders job of the 9 AM `reports` batch, only read (since
  15 Dec 2026 nothing is asked of Myntra; a day it does not hold is named, waited for up to 15 minutes).
* Deadline: Myntra's own pack-by time from the **Myntra Seller API** (owner, 23 Nov 2026: the API is the main
  source, OMSGuru the backup), read by seller order id for every PPMP order of the window (the order detail reads
  delivered and RTO orders too; `myntra_sla`, `portals/myntra_api.py`, token read live from OMSGuru). Else
  OMSGuru's SLA Date of the same order, matched on the report's "order tracking number" (OMSGuru's AWB for Myntra):
  SJIT / FBM orders (not in the API), an order the API did not answer, an account whose API failed (named).
  Checked on 23 Nov 2026: 1,259 orders scored and 58 late both ways, every SLA equal; the API read took 79 s.
* Orders created in the last `MYNTRA_TAT_DAYS` (7) complete days (up to the day before yesterday),
  cancelled left out. Late = picked after the SLA or still not picked past it; our side = packed
  after the SLA. Per account and courier code: orders, late, on-time %.
* The portal answers 500 now and then: the session check is tried twice; an account that cannot
  be read is noted and the others still count.
* Flipkart has no pickup time source yet: Ekart's tracking gives only the current status, and
  OMSGuru's "In Transit" time is its sync time.
* 20 Oct 2026 (12-18 Oct): DBCC + FMCC 1,012 orders, 90% on time, the 92 late all on the courier side.
* **Rust shadow** (14 Dec 2026, `rust/docs/myntra.md`): the Rust port (`crates/ultron-myntra/src/tat.rs`) scores the same report orders against the same SLAs and builds the same message, compared order by order. It sends nothing and never fails the run; the
  public log shows counts only, the differences are in the encrypted output.
