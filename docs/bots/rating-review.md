# Rating review master — `python run.py rating-review`

**When**: the 14th of every month at 9:00 AM IST, so the file is there before 10 AM (`rating-review.yml`, started by
the worker's cron, `SCHEDULE` in `worker/src/worker.js`; owner, 15 Dec 2026). By hand: `/ratingreview` on Telegram, Reports > Rating
review, or run the workflow. Also GitHub's own schedule at 9:15 AM on the 14th (a second start: with `--skip-if-done` it does
nothing when today's file is already there), and a commit that changes `.github/run-requests/rating-review` starts a
run (how a session that cannot dispatch workflows asks for one).

**Result**: `AGENT WORK/RATING REVIEW MASTER/RATING REVIEW MASTER DD-MM-YYYY.xlsx` and one Telegram message with the
count per portal and every source that was not read. Counts only, never a review's text. It only reads the portals.

Sheets MYNTRA, AJIO, FLIPKART (one row per portal style code; Myntra's accounts merged, so a style id comes once), SUMMARY
and NOTES. Columns:

| Column | From |
|---|---|
| PORTAL | MasterSheet MASTER DATA Channel Name |
| BRAND, MY SKU, MASTER STYLE CODE | MASTER DATA, one value per cell: when a code has rows with different values, the ACTIVE rows' most frequent value wins (ties alphabetical) and REMARK says how many MY SKUs the code has (owner, 15 Dec 2026) |
| PORTAL STYLE CODE | MYNTRA STYLE ID, AJIO JIOCODE (jio colour code), FLIPKART FSN |
| STAR RATING, REVIEW COUNT, RATING COUNT | Myntra: partner portal Catalog > Product Rating (`POST seller-performance/style/ratings`, `MyntraPortal.style_ratings`), every account; a style's rating is the style's, whichever account read it. AJIO: the product page `www.ajio.com/p/<jio colour code>` (`numUserRatings`, `averageRating`, `textReview.totalReviews`), codes not PERMANENT INACTIVE (`--all-ajio` for all). Flipkart: no source yet, blank |
| LAST 30 DAYS SALE | OMSGuru order lines of the last `RATING_SALE_DAYS` (30) complete days, cancelled lines left out, on that portal (Myntra: every account) for the code's SKUs |
| TOTAL INVENTORY | OMSGuru inventory export of every warehouse, summed over the code's SKUs |
| STATUS, REMARK | MASTER DATA STATUS (ACTIVE when any row is); why a cell is blank |

* OMSGuru's sale and stock are by SKU: a code whose SKUs are also listed under another code of the same portal shows those SKUs' totals, and REMARK says how many codes share them (so do not add such rows up).
* A source that fails (a Myntra account logged out, AJIO refusing the runner, OMSGuru down) leaves its cells blank
  and is named on NOTES and in the message, never 0. AJIO: when the first `AJIO_BLOCK_STOP` (25) pages all fail the
  rest is not asked. `AJIO_RATING_WORKERS` (6) pages at a time.
* RATING COUNT is how many buyers gave a star rating; REVIEW COUNT how many also wrote a review.
* Options: `--no-upload`, `--no-telegram`, `--skip-ratings` (sale and stock only), `--limit N` (first N AJIO pages).
