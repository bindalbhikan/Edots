# Reorder list — `python run.py reorder`

**When**: Monday, 11 AM IST (`reorder.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), after the 10 AM stock
update. By hand: `/reorder` on Telegram, Reports > Reorder list, or the workflow.

**Result** (owner, 24 Dec 2026: "what to make, in which size and how many, from sales speed, stock and returns"): Drive
`AGENT WORK/REORDER LIST/REORDER LIST.xlsx` (replaced each run; Drive keeps the old versions), a Telegram message with the first 10
styles and the workbook, and Stock > What to make on the dashboard (key `reorder`). It is a list only: nothing is ordered.

**Pieces to make** of a SKU = net pieces a day x (lead + cover days) - stock - pieces being made, rounded up.

* **Pieces a day**: units on OMSGuru order lines of the last `REORDER_SALE_DAYS` (30) complete days, every channel, cancelled lines left
  out. A SKU with no stock now is divided by the days up to its last sale (at least 7), since it could not sell after it. Earlier gaps
  in the stock are not known, so such a SKU's pace is on the low side.
* **Net**: less the customer-return share, since a returned piece is taken as sold again (a damaged one is not known here). The share
  comes from the return analysis' templates (`RETURN ANALYSIS/Template`) of the last 3 order months whose return window is over: the
  SKU's own from 20 units sold there, else its style's, else that of all (`RETURN % OF` says which). A missing template is named; with
  none at all the quantities are without returns, and the message says so.
* **Stock**: OMSGuru's inventory export of every warehouse, below 0 taken as 0.
* **Pieces being made**: optional, the owner's `AGENT WORK/REORDER LIST/IN PRODUCTION.xlsx` (columns `SKU`, `QTY`). No system the bot
  reads knows them; without the file a piece ordered last week is on the list again, and the message says so.
* **Lead and cover**: `REORDER_LEAD_DAYS` (15) from the order to the stock, `REORDER_COVER_DAYS` (30) of sale after it. Both are
  starting values, not yet confirmed by the owner.

**On the list**: a style that sold `REORDER_MIN_SOLD` (10)+ and has a short size that runs out within the lead time + 7 days (the next list). Then
every short size of the style is given, so it is cut once.

**Sheets**: `SIZE SHEET` (a line a style, a column a size), `REORDER LIST` (a line a SKU with every figure behind it), `READY STOCK`, `NOT IN STOCK
FILE`, `NOTES`.

**Not in the list**
* The SKUs with a QTY on the ready stock list (`AGENT WORK/STOCK UPDATE/MASTER-SKU.xlsx`): their OMSGuru stock is the figure typed there
  every morning (`docs/bots/stock-update.md`), not counted pieces. `READY STOCK` shows what the period needs of them, without
  taking any stock off. A run without that list stops.
* SKUs that OMSGuru's inventory does not have (combos): `NOT IN STOCK FILE`, with their units.
* SJIT and FBF, the portals' own warehouses: neither their sale nor their stock is in OMSGuru's order lines and export.

`--no-upload --no-telegram` keeps the workbook in `output/reorder` and prints the message.
