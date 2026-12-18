# Stock update - `python run.py stock-update`

**When**: 10 AM daily (`stock-update.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: Menu > Inventory push > Stock update, `/stockupdate` (`/stockupdate dry` only shows), or the workflow (input `dry_run`).

**What it does** (owner, 3 Dec 2026): OMSGuru's ready stock rack (`STOCK_UPDATE_RACK`, `READY-STOCK`, in warehouse `STOCK_UPDATE_WAREHOUSE`, Warehouse 4; a setting with no default, the run stops when it is missing) gets the owner's stock list every morning. First the last run's stock is taken out, then today's is put in.

**Input**: Drive `AGENT WORK/STOCK UPDATE/MASTER-SKU.xlsx`, columns `SKU` and `QTY`. The team changes it whenever it likes; the same list again is fine (the rack is filled up to QTY). A missing file or column, a QTY that is no whole number or a SKU listed twice stops the run before anything changes.

**Files**: `AGENT WORK/STOCK UPDATE/<YEAR>/<MONTH>/<DD-MM-YYYY>/`
* `STOCK REMOVED.xlsx`: SKU, PUT IN, PUT IN ON, IN RACK (before), SOLD / BLOCKED, REMOVED, STATUS (`PLANNED` while the run works, `DONE` after).
* `STOCK ADD.xlsx`: SKU, QTY that went in; sheet `NOT ADDED` names each SKU OMSGuru refused and why. The next run removes by this file.

**Steps** (`oms.py`)
1. The newest earlier day with a `STOCK ADD.xlsx` is the last stock (a missed day does not matter). Of each SKU, what is still in the rack goes out, at most what was put in: pieces sold or blocked by an order are not touched, nor another rack or SKU. The plan is saved on Drive before it is sent.
2. Import Data > "Update InStock Qty" with `REMOVE`; the rack is read again. Nothing removed: the run stops and nothing is added. Part of it: named, the run goes on.
3. The same import with `ADD`. OMSGuru puts the pieces on a **putaway**; the run checks that it holds only today's rack, SKUs and quantities, takes it and completes it: only then is the stock live.
4. The rack is read again and Telegram gets the counts.

**List changed after the day's run** (18 Dec 2026): run it again (`/stockupdate`; `/stockupdate dry` shows it first). Only SKUs whose QTY differs from what went in today are touched: the rack goes to the new QTY (0 or a deleted row = taken out, never more than was put in; higher or new = added). Unchanged SKUs are left alone, sold pieces are not topped up. `STOCK CHANGED.xlsx` holds the plan, `STOCK ADD.xlsx` is rewritten to what is in now, for the next day's removal. Editing the file alone changes nothing until a run.

**Never twice**: a day with `STOCK ADD.xlsx` and the same list is done. A run that broke off goes on from the saved plan. A stock is taken out once: when a later day's `STOCK REMOVED.xlsx` names it (PUT IN ON) and that day's ADD then failed, the next run removes nothing (it says so), or goes on with that day's plan if it broke off (12 Dec 2026: the same stock was taken out again and returns / hand putaways left the rack); such a record that cannot be read stops the run. A putaway of today for the rack (the bot's, or one made by hand) counts as today's stock; a second one is never made. While OMSGuru still works on an earlier stock import nothing is sent. Not in the watcher's automatic retry.

**The first "last stock"** is the owner's own upload of 3 Dec 2026 (200 SKUs, 100 each), recorded as that day's `STOCK ADD.xlsx`.
