# Flipkart calculator — `python run.py flipkart-calc`

**When**: 7:00 AM IST every Monday (`flipkart-calc.yml`, started by the worker's cron, `SCHEDULE`
in `worker/src/worker.js`). By hand: `/fkcalc` on Telegram, the Flipkart menu button
(🧮 Calculator), or the workflow. Reads only: no price is changed.

**Result**: `Flipkart Calculator.xlsx` in Drive AGENT WORK > FLIPKART > CALCULATOR (replaced in
place, same link), and a Telegram message with the link. The build preserves the existing workbook if the Final TP input is missing or empty. Layout follows the owner's Myntra
calculator (PRICING/MYNTRA CAL V2).

**How Flipkart settles** (read from Flipkart's own calculator, 14 Nov 2026; Fulfilled by You):

* seller price = SP − customer logistics fee (CLF, by price slab and package: Rs 59–191)
* commission = seller price × commission %, by **brand + category** and price slab (FashFun /
  Serein 14% flat; All About You / Dressberry 0% to 200, 8% to 300, 3% to 499, 2% to 800,
  7% to 1,000, 13% above, for apparel sets). Flipkart's rate card call shows only the base 14%.
* fixed fee Rs 10 (Rs 20 above 1,500); collection fee and forward shipping 0
* settlement = seller price − (commission + fixed + collection + shipping) × 1.18 −
  seller price / (1 + product GST 5%) × 0.6% (TCS 0.5% + TDS 0.1%), rounded

**Fulfilment dropdown**. Choose FBF or NON_FBF in the yellow Fulfilment column on either pricing
sheet. Each row offers the profiles with quotes for its brand, category and package. A mixed
listing starts with NON_FBF when available. Flipkart can return only one split for a mixed
listing. A missing profile or price is marked unavailable.

**Price source**. For each distinct brand, category, package and fulfilment profile the build selects a representative
listing that actually returns the requested national split. It reads Flipkart's national payout
at every whole-rupee SP from 100 through 3,000 for those listings. FBF quotes include the
applicable pick-and-pack fee. TP TO SP returns the lowest quoted SP paying at least the
requested TP. Payout and DELTA show any excess when a fee slab skips the exact target.
SP TO TP reads the quote for the selected SP. These are national-zone quotes for the sampled
package. The listing-level SP and settlement reference columns can blend both fulfilment types.

**Sheets** (laid out like the owner's Myntra calculator, PRICING/MYNTRA CAL V2; owner, 14 Nov 2026)

* *Summary*: build time, tier, how a settlement is made, and per Brand-Category: listings,
  package, commission % / CLF / fixed fee range, and the check (formula = Flipkart), plus how
  often the workbook's SP equals Flipkart's exact SP in TP TO SP.
* *TP TO SP* (`Table5`): every FSN of the Final TP file. TP, Brand-Category, then per price slot
  **P** (price point), **F** (fixed fee × 1.18), **C** (commission % × 1.18), **L** (CLF) and
  **S** (the selected SP in its matching slot); **SP** comes from the national quotes. Then the
  forward check: Sell Price, Slab Slot, Slab Price Point, CLF, Seller Price, Comm %, Comm,
  Fixed Fee, GST on Charges, TDS_TCS, Payout, OG TP, DELTA; and Flipkart's exact SP / status,
  current SP / settlement, MRP, Discount %, REMARK (Rs 109, 90% discount, fee-slab gap, Flipkart
  differs). The hidden _Profile_Quotes sheet contains the forward and reverse lookup tables.
* *SP TO TP* (`Table4`): every live listing; Sell Price (yellow) is yours to change; Payout is
  the settlement, beside Flipkart's own settlement, Delta, the Final TP and a remark.
* *Parameter*: TDS_TCS (0.6% / 1.05 of seller price), GST_On_Charges (18%), and the CLF table
  (CLF_Keys / CLF_Rates) by Brand-Category and slot.
* *Parameter1*: `Commission` and `Fixed_Fee` (incl. collection and shipping) by Brand-Category
  and slot (Commission_Keys / _Rates, Fixed_Fee_Keys / _Rates).
* *Parameter Rate Card*: Flipkart's rate card call, for reference (base rates only).
* *_Calc_Config*: Price_Slots, Price_Thresholds (price < threshold), Slot_Starts. The slots are
  every slab end of any Brand-Category, so the fees are constant inside a slot.

**Flipkart's reverse calculator is Rs 1 off at times** (14 Nov): its forward calculator rounds the
settlement to the nearest rupee (548 → 416.27 → 416, 549 → 417.25 → 417), but its reverse gives
TP 417 → SP 548. Of 6,011 listings the formula SP equalled Flipkart's reverse SP for 2,512 and was
Rs 1 apart for 3,458; the workbook's SP is the one Flipkart's forward calculator pays the TP at.
REMARK names it ("Flipkart reverse SP Rs 1 off"). The scan check is exact (not ±1).

Checked 14 Nov in Excel: SP TO TP gives Flipkart's settlements exactly (110 → 29, 499 → 401,
501 → 371, 1,501 → 1,086, 2,000 → 1,506 for All About You apparel sets); TP TO SP gives
DELTA 0.

Only matching packages have selectable rates. The fee breakdown explains the quote and can differ by rounding.

## Rust shadow (15 Dec 2026)

`rust/docs/shadows.md`: each run records the active listings, every group's quotes (parsed, and the calculator's own
answers at every 100 rupees), the Final TP targets with Flipkart's reverse prices, and the tables and message it
made, in `output/shadow/flipkart-calc/bundle.json` (`RUST_SHADOW`, on). The prebuilt Rust `edots-ops shadow
flipkart-calc` rebuilds the fee slabs, the fee breakdown checks, the TP TO SP and SP TO TP rows and the message and
compares (7 checks). It sends nothing, writes no workbook and never fails the run; the public log shows counts only.
