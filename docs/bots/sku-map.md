# OMSGuru SKU mapping - `python run.py sku-map`

**When**: by hand only: Menu > Inventory push > SKU mapping, `/skumap`, the dashboard, or the workflow `sku-map.yml` (inputs `upload`, `limit`).

**What it does** (owner, 31 Dec 2026): OMSGuru's Map SKUs page holds the channel listings without a product SKU (UNMAPPED in the MasterSheet). The bot lists them with a suggested SKU each; the owner checks the Excel; only then are they mapped.

1. `/skumap`: reads Map SKUs and the mapped listings export, writes the list, sends it on Telegram. Nothing changes on OMSGuru.
2. The owner checks the Excel: another SKU in `MAP TO SKU`, `NO` in `UPLOAD`. What was typed stays when the list is made again.
3. `/skumap upload 1` maps one listing as a test, `/skumap upload` every row with `UPLOAD` = `YES`. Always asks first.

**File**: Drive `AGENT WORK/MASTER SHEET/SKU MAPPING.xlsx`
* `TO MAP`: UPLOAD, MAP TO SKU, LISTING SKU, LISTING ID, CHANNEL, TITLE, SUGGESTED SKU, WHY. The rows that need the owner stand first.
* `UNMAP`: UPLOAD, LISTING ID, LISTING SKU. Filled by hand only. An unmapped listing is on `TO MAP` the next time the list is made.
* `DONE`: when, what, and the result of every row sent.

**The suggestion** (`suggest`): the listing SKU without its account prefix (the MasterSheet's rules), then the product OMSGuru has for that SKU's other listings. `YES` only when they all go to one product of the same size, or a mapped product has that very name. Different products, a parking SKU (OUT OF STOCK, OOS, DELIST), another size or no such product: left for the owner. Not simply the name, as about 11,000 listings are mapped to another product on purpose; for the same reason a listing is never suggested for unmapping.

**Before sending**: the listing must still be on Map SKUs with the same SKU, be on the list once, and the SKU must be one OMSGuru has mapped listings for. The rest is named, not sent.

**After sending**: Map SKUs is read until the listings are gone (8 minutes at most), then the export must show each with the SKU sent. Only that counts as OK.

**Import types** (`portals/omsguru_import.py`, shared with `stock-update`): 8 maps, 20 unmaps; `docs/PORTALS.md`, "OMSGuru stock import".
