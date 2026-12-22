# Myntra calculator — `python run.py myntra-calc`

**When**: 2:00 AM IST every day (`myntra-calc.yml`, started by the worker's cron, `SCHEDULE` in
`worker/src/worker.js`), after the 1 AM MasterSheet. By hand: `/mycalc` (every account) or `/mycalc MAIN,DBCC` on
Telegram, the Myntra menu button (🧮 Calculator), or the workflow (inputs `accounts`, `no_upload`). Reads only: no
price is changed on the portal.

**What it is** (owner, 8 Dec 2026: "same to same", no other result; no data given by hand): the owner's own tool,
PRICING/MYNTRA CAL V2, run as is. Its code is copied unchanged into `src/edots/workings/myntra_calc/v2/`
(`update_calculator.py`, `build_gt_report.py`, `verify_calculator.py`, `myntra_common.py`, `account_config.json`) and
runs in the order of its `run.bat`. The one change: the rate card PDF's text is read with pypdfium2 instead of pypdf
(the same Return Fee rows on every rate card PDF of the four accounts, checked 8 Dec 2026). The code uses openpyxl, as
V2 does (the one working allowed to, owner's decision). Since 22 Dec 2026 it also prices the charges per style (below). `v2/` is left out of ruff.

**Result**: per Myntra account (`portals/myntra.py` `ACCOUNTS`: MAIN 19170, DBCC 32207, FMCC 35426, EXIM 109704),
V2's two files in Drive AGENT WORK > MYNTRA > CALCULATOR, replaced in place (same link): `MAIN SELLER ID <id>.xlsx`
(V2's name for every account) and `GT_Report_<id>.xlsx`; one Telegram message with the links, the style counts, the
TP NA count and V2's portal check (`verify_calculator.py`). V2's template for an account with no calculator yet:
CALCULATOR/TEMPLATE/`Myntra Pricing Calculator TEMPLATE.xlsx`.

**V2's inputs, made automatically** (`pipeline.fetch`, into an account folder laid out as V2's `accounts/<id>/`):

| V2 file | Made from |
|---|---|
| `portal_data/portal_slabs_*.txt`, `portal_anchors_*.txt`, `portal_check_*.json` | `scan.py`: the owner's Chrome scanner (`portal_scan_console.js`) line for line in Python, on the bot's own portal session (no Chrome): the same calls (`fetchRecommendationsFilter`, `settlement-pricing/view`, `calculate/CALCULATE_SETTLEMENT_AMOUNT` on style id 1, `CALCULATE_SELLING_PRICE`), the same edge search, numbers written as JavaScript writes them |
| `input/styles_<id>.csv` | one style per Brand x Category: a live one from the portal's style list, else one of the calculator's rows |
| `input/myntra_commission_<id>_*.xlsx` | Rate Cards > Search (`/terms/search/v2/bulk`) of those Brand x Categories, in the portal download's sheets and columns (Commission, Fixed Fee, Seller Marketing); every account's export is there before V2 runs, as V2 reads the others for royalty brands |
| `input/Rate card <name>.pdf` | the Logistics & Other Charges Rate Card in force (Charges and Policies) |
| `output/MAIN SELLER ID <id>.xlsx` | the last calculator on Drive (the template the first time) |

**Rows and TP** (`pipeline.sync_rows`, before V2 runs): V2 itself adds rows only to an empty calculator, so every
live style of the account's brands that TP TO SP lacks gets a row (formulas and format copied down, as V2's
`prefill_rows`): Style id, Brand, Category, Gender (portal), SKU, Return % (the calculator's most common, else 30 %).
Rows are never removed. On every row: SKU = the MasterSheet's MASTER STYLE CODE, **TP = COST × 1.22** (FINAL COST of
the owner's cost sheet AGENT WORK/COST SHEET MERGE WROKING/final_single_sheet.xlsx, Drive id `COST_SHEET_ID`; unreadable:
the MasterSheet's COST), **NA** without a cost (owner, 8 Dec 2026; V2's formulas then show 0 for that row).

**Charges per style** (owner, 22 Dec 2026): Myntra takes more off some styles' settlement than commission and fixed fee.
The first is the **collection cost**: a share of the Sell Price, its own per style, 0 to 2 % + GST. The scan asks on the
clean style id 1, which never shows it, so 49210396 was priced at list price 484 instead of 554. `scan.charges` now asks the
portal's calculator for every style each run and compares: Sell Price - settlement - commission - fixed fee. Whatever is left
is a charge, named by the answer's field (`collectionCostAmount` -> Collection Cost) or "Other Charge", read at three
prices into a share and fixed rupees. **A new Myntra charge gets its own column by itself** (sheet `Style Charges`;
`Myntra <name>` in TP TO SP and SP TO TP), is priced in (`Extra Charges %` / `Extra Charges Rs` in S01-S30, Payout, Desired
Gross Settlement Amount, the anchor and TP limits) and is named 🆕 on Telegram until it is in `pipeline.KNOWN_CHARGES`. The
columns look the style up by its id, so pasted rows get theirs; a style that was not read shows NOT READ, never 0. Only
charges the settlement calculator shows can be found (not marketing, royalty or return fees). The charge is taken as
kept on a returned order too (not confirmed by Myntra). These are changes to V2's own files, marked eDots.

**Three more price errors fixed** (22 Dec 2026, found by asking the portal for every priced style):
* **Incentive limit**: Myntra drops a style's fixed fee / commission incentive above the style's own price. The recommendation
  gives that price only roughly (35089215: 935.65, the portal 931-933) and not for every style, so `scan.incentive_limit` measures it
  per style on the portal (`portal_limits_<seller>_<date>.txt`, `Max List Price` in Style Anchor; styles with a TP event keep V2's).
* **A Brand x Category without an answer** (DressBerry Shirts) was priced with GT 0: it is asked again with up to 5 other
  styles; still nothing = the calculator's last GT stays and the scan error is on Telegram.
* **A TP that no price pays exactly** (the price falls between two slabs): SP took a price that paid less than the TP; now
  the slab's first price, which pays a little more.
V2's own check still lists a few prices of 1 to 10 rupees difference there: settlements no price gives exactly.

**Array formulas** (22 Dec 2026): a copied row gets its own array formula and range. Before, rows added to MAIN's file shared
one (`EC2278` on 1,750 rows) and Excel opened it with "Repaired Records: sheet2.xml"; `own_arrays` puts such rows right
on every run.

**Brands** (owner, 8 Dec 2026): Fashfun, Murcia, DressBerry, all about you; EXIM every brand.

**Failures**: an account that fails (no session, a portal error, a V2 script error) is named in the message; its Drive
files stay as they were. A Brand x Category the scan cannot read is an `# ERROR` line in portal_slabs (as V2's scanner
wrote it) and named in the message. FMCC's login is refused by Pricing > Recommendations ("PartnerType or userId is
null or invalid", 8 Dec 2026): its anchors file has no anchors / TP events, and the message says so.

**Rate history** (`history.py`; owner, 8 Dec 2026: kept in one place, monthly, all accounts): every run also puts what
it read into Drive AGENT WORK > MYNTRA > CALCULATOR > HISTORY > `MYNTRA RATE HISTORY <MON-YY>.xlsx`, one file per month
for every account (Seller ID column), for the CTA / incentive claim working. Sheets: TP EVENTS (style, event from / to,
cohort, opt-in, TP settlement, TP comm % and fixed fee incl GST), INCENTIVE ANCHORS, COMMISSION, FIXED FEE (with
Incentive Value), SELLER MARKETING (the rate card by date, as the portal's Rate Card Search download), RATE CARD PDFS;
the PDFs themselves in HISTORY/PDF. A record is one row with From Date / Till Date (the days it was on the portal; same rates are never repeated):
past TP events leave Recommendations, so these copies are their only record. Back-filled 8 Dec 2026 from the owner's
V2 files (anchors of 4/5/14/21 Oct, rate card exports of 29/30 Sep, the 10 Sep rate card PDF); TP events before
4 Oct 2026 are not on record.
**Back-fill** (owner, 8 Dec 2026: Nov onward): `run.py myntra-calc --history-from YYYY-MM-DD` (workflow input
`history_from`) puts the rate card and logistics PDF in force on every day from that day to today, every account, into
the monthly files; the calculators are not run. The portal answers the rate card for a past day; past TP events and
incentive anchors are gone from Recommendations, so those sheets are not back-filled.

**PDF layout** (1 Nov 2026 card): "Reverse Logistics Charges", "6–47", "1,191", "Old Level 10" are turned into the
13 Apr 2026 card's "Return Fee", "6-47", "1191", "10" before V2 reads it (`v2/myntra_common.py`, marked eDots); the
same 15 Return Fee rows from both cards.

**Check, 8 Dec 2026** (MAIN, V2's `verify_calculator.py` against the portal): 34 Brand-Categories OK, 8 off by a few
rupees at some prices (V2's own run by hand, 21 Oct: 33 OK, 9 off); TP TO SP 2,277 -> 3,986 rows, same sheets and
headers as V2's file; TPs differ from the owner's 21 Oct file only where the cost sheet's cost changed since.
First V2 run on GitHub (8 Dec, run 48041886631): about 38 min for the four accounts (V2 scans every
Brand-Category on the portal, ~120 calls each; the earlier 16 min run was the pre-V2 code). Verify: MAIN 30 OK / 6 off,
32207 15 / 7, 35426 21 / 6, EXIM 0 / 4.
**Incentive anchors** (owner, 8 Dec 2026: "correct calculator in all accounts"): the anchor the portal applies is the
listing's `currentListingPriceBreakdown.anchorSettlement`, not `recommendedSettlementAmount` (Myntra's suggestion; the
owner's scanner read that one). A bag recommendation (`bagConfigId`) without an anchorSettlement is no anchor: the
portal gives the incentive rates at every price. With the listing's anchor (checked on the same run): EXIM 4 / 0,
MAIN 32 / 4, 32207 17 / 5. Left: TP styles (DressBerry Tops), a 1-rupee rounding at a few prices, two styles that turn
STANDARD with no anchor on the listing (MAIN DressBerry Shirts, 32207 Murcia Dresses), and FMCC (35426), whose login is
refused Recommendations, so its anchors cannot be read. A Brand-Category scan that fails is asked once more (EXIM
Chemistry Dresses was left with no GT, so its SP lacked the delivery charge). V2's formulas are unchanged.
* **Rust shadow** (14 Dec 2026, `rust/docs/myntra.md`): before the owner's V2 scripts run, the live styles, the styles file (one style per Brand x Category) and every TP TO SP row's Style ID, Brand, Category, Gender, SKU, TP and Return % after the row sync are worked out again in Rust from the portal's style list, the calculator's rows and the costs Python read, and compared cell by cell (the daily run only, not the back-fill); V2 itself stays Python. It sends nothing and never fails the run; the
  public log shows counts only, the differences are in the encrypted output.
