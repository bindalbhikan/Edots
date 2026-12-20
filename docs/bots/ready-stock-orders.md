# Ready stock orders - `python run.py ready-stock-orders`

**When**: 10:01 AM daily (`ready-stock-orders.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: Menu > Inventory push > Ready stock orders, `/readystock` (`/readystock 2026-12-01` reads from that day), or the workflow (input `since`).

**What it does** (owner, 8 Dec 2026): every OMSGuru order of a ready stock style goes into the team's order sheet once, and its status is kept up to date.

**Input**: Drive `AGENT WORK/READY STOCK ORDER TRACKING/READY STOCK MASTER SHEET.xlsx`, columns `SKU` (the style, e.g. `DRESS-YC-B40`) and `PARTY NAME`. An order line counts when its SKU is the style or the style with a size (`DRESS-YC-B40-L`). The master is the only list (owner, 20 Dec 2026): a style removed or renamed there leaves `ORDER SHEET.xlsx` on the next run (its rows are removed, whatever their REMARK; Drive keeps the old versions), and Telegram says how many rows went.

**Output**: `ORDER SHEET.xlsx` in the same folder, one sheet per order month (`DEC-26`): DATE (order date and time, `dd-mm-yyyy hh:mm AM/PM`), PACKLOG DATE (when the line was packed: the time of OMSGuru's Pack Log batch, read from the order list's SKU cell; blank until packed; owner, 9 Dec 2026), PORTAL (OMSGuru channel), ORDER ID (channel order id), SKU (with size), QTY, STATUS (OMSGuru's line status), REMARK (the team's: never changed).

**Steps**
1. OMSGuru's order list, every warehouse and channel (`omsguru_orders.order_lines_range`), from `READY_STOCK_DAYS` days back (default 45, never before 1 Dec 2026; `--since` for a back-fill).
2. Rows whose SKU the master no longer lists are removed. Then one row per ORDER ID + SKU: an order already in the sheet gets its new STATUS / QTY, a new one is added to its month's sheet. An order + SKU on the sheet twice keeps its first row only. A row older than the window keeps its last status.
3. Telegram: new orders, pieces, SKUs and statuses changed. Up to 10 SKUs the new orders' SKUs are listed in the message; more come as `NEW ORDERS <date>.xlsx` (BY SKU, NEW ORDERS).

A sheet without the columns above stops the run before anything is written.
