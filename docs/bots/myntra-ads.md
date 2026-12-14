# Myntra Ads report — `python run.py myntra-ads`

**When**: 11:00 AM daily. On demand: `/myntraads` (Telegram, Myntra menu "📣 Ads report"), the app's controls.

**Result**: `AGENT WORK/MYNTRA/MYNTRA ADS/MYNTRA ADS REPORT.xlsx` (since 11 Dec 2026; was `AGENT WORK/MYNTRA ADS`) (replaced each run), a Telegram summary with the Excel,
and the dashboard's Ads tab (`myntra_ads`). Read only: nothing is changed on Myntra.

* Source: the Myntra Ads API (`portals/myntra_ads.py`, calls in `docs/knowledge/myntra-ads.md`), on the owner's
  saved login. Every ad account the login opens (boot call `user.teams`) that spent in the last 30 days.
* **Layout** (owner, 11 Dec 2026): Telegram gives per account the Yday / 7d avg / MTD table, yesterday's ROI against
  the 7-day ROI (⚠️ at 20% or more lower), the wallet with **days left** at the 7-day average spend ("Top up by" when 5
  days or fewer), the best / worst placement (30 days, 500+ spent), ads live on styles with **no stock**, then the
  no-sale / low-ROI / high-ROI styles. The workbook opens on **ACTION**: only the styles to act on (PAUSE: no stock,
  PAUSE: no sale, CHECK: low ROI, BOOST: high ROI), most spend first.
* **STOCK** per style: today's Seller_Inventory_Report of every Myntra account (made by the 9 AM `reports` batch;
  never asked for here), `inventory count` per SKU (the highest any warehouse lists) summed over the sizes. Its
  `sellable inventory count` is not used: it is 0 for styles in stock on www.myntra.com (11 Dec 2026). A style in no
  report, or an account without today's report (named in CHECKS), has no STOCK: never taken as 0. `PAUSE: no stock`
  = live in an ad group with STOCK 0. 11 Dec 2026: stock known for 180 of 449 ad styles, none at 0.
* **Columns** (owner, 11 Dec 2026): no PRODUCT (style name) column; no ACCOUNT column while one ad account spends
  (its name is the first CHECKS line); with two or more ad accounts spending, ACCOUNT is kept so their rows never mix.
* Sheets:
  * `SUMMARY`: per account yesterday, last 7 days, month to date (SPEND, REVENUE, ROI, UNITS, IMPRESSIONS, CLICKS,
    CTR %, CPC, CVR %), and the wallet (paid release-order balance, free PLA credit).
  * `DAILY`: per account and day (summary call), the last 30 days or since the 1st, whichever is longer, with
    `7-DAY ROI` (the 7 days up to that day, from the sums).
  * `STYLES`: per account and style (Myntra style id), last 30 days, summed over its campaigns, with BRAND and
    MASTER STYLE CODE from the one SKU master (MasterSheet `MYNTRA STYLE ID`), and `ACTION`:
    `PAUSE: no sale` (spend from `MYNTRA_ADS_NO_SALE_SPEND`, default 300, and 0 units), `CHECK: low ROI`
    (that spend and ROI under `MYNTRA_ADS_MIN_ROI`, default 2), `BOOST: high ROI` (ROI from `MYNTRA_ADS_GOOD_ROI`,
    default 6, with 2+ units). The three are repository variables; ROI = ad revenue / spend.
    `LIVE IN` = the campaign / ad group where the style still runs (campaign LIVE or DAILY_BUDGET_MET and ad group
    ADGROUP_STATUS_LIVE), `LAST SPEND DATE` = the last day it spent there (today and the 7 days before, single-day
    style views; blank = no spend in those 8 days), `SPEND TODAY` = today so far (owner, 9 Dec 2026: to know what to
    pause). Telegram lists the live no-sale styles with their last spend date and campaign / ad group.
  * `CAMPAIGNS` (live first, ended / expired last), `PLACEMENTS`: last 30 days, with status. `CHECKS`: notes and what was left out.
* Ratios (ROI, CTR, CPC, CVR) are worked out from the sums, never averaged.
* Ad revenue is Myntra's attributed revenue (direct + indirect units of the ad clicks, by order date), not the net
  sale: it is not compared with the sale reports.
* Checks (data is never wrong): a campaign whose styles do not add up to its spend (within ₹1) is left out of
  `STYLES` and named; campaigns that do not add up to the account's spend are named; yesterday's revenue and ROI
  are shown only when Myntra's revenue data is updated past the end of yesterday (`last_updated_revenue_metrics`),
  else "-" and named. The style view is paged and adds up; the downloadable "consolidated product report" is
  not used: it stops at 1,000 rows (a month's file was cut, 9 Dec 2026).
* Login: Myntra refuses a bot's own sign-in and it is never worked around. The owner signs in on
  advertising.myntra.com in Chrome once, copies the Cookie header of a `spectrum-advertising-api` request, and runs
  `python scripts/myntra/myntra_session.py ADS` (from `scripts/myntra/ads.txt` or the clipboard). It goes to the
  worker (KV `myntra_ads_session`, `/api/portal-token?portal=myntra_ads`); each run renews it (boot call) and saves
  it back, so it lasts while the bot runs (30 days from the last use). An ended login (HTTP 403
  "Forbidden:Unauthorized") fails the run with a Telegram message asking for a new one. The bot never signs out.
* First run 9 Dec 2026 (local, test): 1 of 3 ad accounts with spend, 449 styles (all matched in the MasterSheet),
  30-day spend ₹75,472 = the account summary, styles = campaigns.
* **Rust shadow** (14 Dec 2026, `rust/docs/myntra.md`): the Rust port (`crates/ultron-myntra/src/ads.rs`) rebuilds the style rows and their ACTION, every sheet of the workbook and the summary from what the Ads API gave, compared cell by cell. It sends nothing and never fails the run; the
  public log shows counts only, the differences are in the encrypted output.
