# SLA reminder, every portal - `python run.py sla-reminder`

**When**: daily 11:30 AM, 1:30 PM, 2:30 PM, 3:30 PM and 11:30 PM, 30 minutes before the portals' SLA times (owner, 31 Dec 2026). On demand: `/slareminder`, Menu > AJIO TAT > Pending orders now, the dashboard.

**Result**: a Telegram message only when a portal has a pending order whose SLA is close; nothing is written anywhere.

| Run | SLA | Portals (read on 31 Dec 2026) |
|---|---|---|
| 11:30 AM | 12:00 | Myntra MAIN, DBCC |
| 1:30 PM | 2:00 PM | Myntra FMCC, Nykaa, Amazon Flex, Cocoblu |
| 2:30 PM | 3:00 PM | AJIO, Myntra EXIM |
| 3:30 PM | 4:00 PM | Flipkart |
| 11:30 PM | 11:59 PM | Meesho |

* The SLA is each order's own: OMSGuru's SLA Date, for Myntra the Seller API's pack-by time (OMSGuru when the API fails, named in the message). A portal
  that changes its time is followed by itself: an order whose SLA would have less than 30 minutes at the next run is already in the run before it
  (Flipkart's few 1:50 PM ones come at 11:30 AM and again at 1:30 PM, Meesho's at 3:30 PM and again at 11:30 PM).
* Pending = New / Pending / Processing / Packed in OMSGuru (not ready to ship), the last `SLA_ORDER_DAYS` (8) order days.
* The message: per portal the orders, pieces, SLA and time left (AJIO also its penalty, Rs 150 a piece), how many of that portal's are past their SLA,
  then each order with SKU and status (an attached Excel when they do not fit). The run reads live, so the message comes 2 to 3 minutes after the time.
* The times are in `SLOTS` (`sla/reminder.py`) and `SCHEDULE` (`worker/src/worker.js`); a test keeps them the same.
* The 12 PM and 3 PM SLA warning (`sla`) stays: it is the whole day's list.
