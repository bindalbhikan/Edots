# SLA warning — `python run.py sla`

**When**: 12 PM and 3 PM IST (`sla.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: run the workflow.

**Result**: a Telegram message only when there is something to do; nothing is written.

* OMSGuru order list, every channel and warehouse, orders of the last `SLA_ORDER_DAYS` (8) order
  days (`order_lines`, shared with the sale and morning reports; each day its own window, a window
  near the list's ~3,000-line limit read in two halves).
* At risk = status New / Pending / Processing / Packed (not ready to ship yet) and the SLA Date
  column today or earlier. Over = SLA already passed; Today = due later today.
* **Myntra from the Seller API** (owner, 23 Nov 2026: the API is the main source, OMSGuru the backup): the lines of
  MAIN, DBCC, FMCC and EXIM come from the API, live, instead of OMSGuru: its WP lines (to pack = OMSGuru's New) with
  Myntra's own pack-by time as the SLA (`myntra_from_api`, `portals/myntra_api.py`, token read live from OMSGuru).
  Checked on 23 Nov 2026: OMSGuru's 285 open Myntra lines were the API's 285 WP lines, every SLA = packByTime, and
  "Ready to ship" = PK; the run that day gave the same warning both ways. The API's request limit (HTTP 429) is waited
  out, about 90 s, before that (15 Dec 2026). An account whose API call fails keeps
  OMSGuru's lines and is named in the message.
* The message: counts per channel (Over / Today), then the orders by channel (order id, status,
  OVER or the SLA time), at most 40 listed.
* 20 Oct 2026, 4 PM: 7,402 order lines read, 1 at risk.

**On the dashboard**: The run also sends the day so far to the dashboard's Today page (key `day`): units sold up to now per channel against the same weekday last week up to the same time, and the orders due today or late. It does so when nothing is at risk too. Flipkart FBF and Myntra SJIT are not in it (known the next day). The morning brief and the evening summary refresh the same figures with the same code (`publish_day`, `so_far`). A run with `--no-telegram` sends nothing.

**Refresh** (owner, 24 Dec 2026): the button on The day so far starts this working with `refresh=1` (`--refresh`): only the dashboard's figures, no Telegram message, about 3 minutes; the run fails when they could not be sent. The button is there before the day's first run too (25 Dec 2026: until then the whole block was hidden from midnight to the morning brief). It has its own waiting line on GitHub, so it never takes the place of a warning.
