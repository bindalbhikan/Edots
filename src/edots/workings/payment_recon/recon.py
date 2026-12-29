"""Payment reconciliation: order by order, what each portal should pay for the line's status against what it paid,
from the business report's own order lines (RAW DATA), so its statuses and payments are the report's.

SHOULD GET per order line, by its FINAL STATUS (owner, 12 Dec 2026):
  Delivered        the sale less the portal's own fees on that line
                   (Myntra: what the customer paid (customer_paid_amt; the final amount when not known) less
                   commission, logistics, TCS + TDS and the other forward charges (royalty, marketing:
                   fwdAdditionalCharges), the final amount above that (mostly the delivery charge the customer paid) counted in `coupon`;
                   on an order from Myntra's own warehouse (FBM) plus the zone rebate it pays: `zone_rebate`;
                   Flipkart: the settlement before any
                   refund or reverse shipping; AJIO: the invoice value less 0.1 % TDS, paid by a G4 once it is cleared; an
                   invoice posted and not cleared is no payment yet: TO COME)
  Customer Return  0 less what the portal keeps on that line (the money paid on the sale is taken back; AJIO: the 0.1 %
                   TDS kept on the G4, as the IC takes back the full invoice value)
                   (Myntra: the forward + return logistics fee only (less the zone rebate, which it does not take back): its reverse settlement gives commission, TCS, TDS and
                   the other forward charges back, checked to the paisa on every reverse line of 7 payment files)
                   (Flipkart: its marketplace fee, which holds the reverse shipping fee, plus 18 % GST on it, TCS, TDS)
  RTO              the same
  Cancelled        0: nothing paid, nothing charged
  any of these     plus the claim the portal paid on the line (Myntra: SPF in its NOD lines; Flipkart: its Protection Fund): right money, never
                   "received more than due"
  In Transit       nothing due; listed once it is not dispatched NOT_DISPATCHED_DAYS after the order (AJIO: not known here)

Money is due DUE_DAYS after the order date, counted to the latest payment date in the portal's payment data (not to
today: payment reports that have not come yet would show every newer line as not paid); newer lines are NOT DUE YET
and get no payment problem.

A due Delivered line with no payment line has no fees to work from: its SHOULD GET is an ESTIMATE, the sale value times
what the paid Delivered lines of the same account and order month got per rupee of sale value (`estimate`); ESTIMATED says so.

Claim window (owner, 24 Dec 2026): Myntra and Flipkart take a claim only within CLAIM_DAYS (7) days of the settlement. LAST DATE of a claim
is the line's own last payment date plus 7. A line never paid has no settlement of its own: the portal pays the lines of one
delivery day together, so its settlement is the payout that paid that day's other lines (`payout_day`), LAST DATE FROM says which. CLAIM
WINDOW: Open, Over, or Not known. So that a claim is seen inside its window, a line of these portals is also due before DUE_DAYS once it is settled,
or once the payout of its delivery day has come without it.
With no delivery date the last date is taken from the order date and the longest usual payout time.

PROBLEM per order line (the first that fits):
  Delivered        Not paid (no payment line), Not paid, payout missing (so many of the lines delivered that day have no
                   payment that a whole payout is not in the payment reports: check the payout first, no claim yet), Payment taken back (refund / reverse / credit note), Short paid
  Return / RTO     Charged more than return fee / RTO fee; Debited, item not received (the item is known not back,
                   only where a source says so: the Myntra / AJIO SPF master; no claim paid.
                   Flipkart has no such source yet, so it never gets this problem)
  Cancelled        Charged on cancelled order
  In Transit       Not dispatched in NOT_DISPATCHED_DAYS days (Myntra: not picked up either); Packed, never delivered (Myntra leaves an order Packed
                   that the courier picked up and lost: no delivery RETURN_BACK_DAYS days after the pickup, no claim paid or accepted)
  any              Return money not taken back yet (the sale was paid and the return not deducted), Received more than due
                   (over EXTRA_FROM rupees): the portal paid more, nothing to claim

Myntra / Flipkart: a Delivered line (the report's month-end / return-window status) whose money the portal took back
by a reverse settlement / refund was returned after that window: a Customer Return here, not "Payment taken back".
Their status can be as old as the month's saved file. Myntra pays a sale for "packet_delivered" only, so its In Transit line whose sale is paid is
Delivered, and a Customer Return once the money was taken back; claim money alone says neither. Flipkart's payment is no such proof: it also
paid parcels the courier was bringing back (26 Dec 2026: 5 of 8), so only a sale paid and taken back tells, an RTO.
Flipkart now and then takes a sale back and pays it again: the sale is kept then, so nothing is taken back (PAID AGAIN).
It also takes a sale back by a Sale Amount below 0, with no refund (SALE REVERSED). A Flipkart settlement of 0 with no sale in it is no payment of a
delivered order: nothing is received yet.
A return the customer kept the piece of (KEPT; AJIO: the SPF master's "Not Picked Up", Flipkart: never completed and the order still DELIVERED) with
the sale paid and nothing taken back should get what the sale pays: it is right money, not "not taken back yet". It stays in RETURN + RTO, as in
the business report (the returns report's word). Before 29 Dec 2026: 21 AJIO and 38 Flipkart orders, Rs 25,614, stood as received too much.
AJIO: a return whose line in the AJIO SPF master already has a ticket has its claim raised: never "Raise SPF claim".
AJIO: a line Delivered by the RTV report whose money AJIO took back by credit note while OMSGuru or the return report
shows a return (OMS status with RETURN, or a return created date), or its SPF master has it (not "Not Picked Up"), is taken as a return here (RTO when OMSGuru says
cancelled): the money back is right, no payment ticket. A delivered line with no invoice value (0 in the order report, and AJIO's ledger
does not tell it: ajio.invoiced) has no SHOULD GET: not known, counted in `no_value` with the money it got (`no_value_paid`, in no total),
never "should get 0".

A line whose payment is not known is left out and counted in `left_out`, never shown as 0 (AGENTS.md):
AJIO lines whose payment is the monthly file's or OMSGuru's (no SRM ledger line) and lines of a month the business
report marks as having no payment report.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import date, datetime

import polars as pl

from ..core.config import num

TOLERANCE = 1.0                        # rupees: a paisa rounding is no problem
NOT_DISPATCHED_DAYS = 7
RETURN_BACK_DAYS = 45                  # after the return / RTO date, a debited item not back is a problem; after the pickup, a parcel not delivered
DUE_DAYS = {"MYNTRA": 30, "FLIPKART": 30, "AJIO": 60}
EXTRA_FROM = 50.0                      # rupees: less than this too much is not listed as a problem
CLAIM_SHARE = 0.40                     # Flipkart's Protection Fund pays 50 to 80 % of the sale value for a lost or damaged item, else a small fee back
ZONE_REBATE = (22.0, 27.0)             # rupees Myntra adds to an FBM order sent within the zone / the state (zone_rebate)
MISSING_LINES, MISSING_SHARE = 10, 0.10    # unpaid lines of one account and delivery day that mean a missing payout
CLAIM_DAYS = {"MYNTRA": 7, "FLIPKART": 7}  # days after the settlement in which the portal takes a claim (owner, 24 Dec 2026)
PAYOUT_LINES, PAYOUT_SHARE = 5, 0.80   # delivered lines of a day that tell its payout: that share of them is paid
USUAL_LINES = 20                       # paid lines of an account that tell how long its payout usually takes
GST_ON_FEES = 0.18                     # Flipkart's GST on its marketplace fee, kept apart in its Taxes
AJIO_TDS = 0.001                       # AJIO's G4 pays the invoice less 0.1 % TDS (194-O); an IC takes back the full value
NOT_KNOWN = {"As per monthly file", "As per OMSGuru", "No Payment Report"}

DELIVERED, RETURN, RTO, CANCELLED, TRANSIT = "Delivered", "Customer Return", "RTO", "Cancelled", "In Transit"
NOT_PAID, PAYOUT_MISSING = "Not paid", "Not paid, payout missing"
NOT_BACK_YET, EXTRA = "Return money not taken back yet", "Received more than due"
LOST, NEVER_CAME = "Debited, item not received", "Packed, never delivered"
TODO = {
    NOT_PAID: "Ask portal for payment",
    PAYOUT_MISSING: "Check the payout in the portal first",
    NOT_BACK_YET: "Nothing to claim",
    EXTRA: "Nothing to claim",
    "Payment taken back": "Raise payment ticket",
    "Short paid": "Raise payment ticket",
    "Charged more than return fee": "Raise payment ticket",
    "Charged more than RTO fee": "Raise payment ticket",
    LOST: "Raise SPF claim",
    NEVER_CAME: "Ask the courier, then raise SPF claim",
    "Charged on cancelled order": "Raise payment ticket",
}
# (portal, account): the delivery days of a payout missing from the payment reports that the owner said to leave (24 Dec 2026): MAIN's prepaid
# payout of 23 Jun 2025. Its orders are counted, but their payment is not known: no money, no payout to look for.
LEFT_BY_OWNER = {("MYNTRA", "MAIN"): (date(2025, 6, 7), date(2025, 6, 9))}
OF_PROBLEM = ("PROBLEM", "CLAIM AMOUNT", "LAST DATE", "LAST DATE FROM", "CLAIM WINDOW")     # empty in a line without one
OPEN, OVER, NOT_KNOWN_DAY = "Open", "Over", "Not known"
LATE = "Nothing, the time to claim is over"
OWN_DAY, PEERS_DAY, ORDER_DAY = "Its own settlement", "The payout of its delivery day", "Its order date and the longest usual payout time"
PUT_RIGHT = (NOT_PAID, PAYOUT_MISSING, NOT_BACK_YET, EXTRA, "Payment taken back", "Short paid", "Charged more than return fee",
             "Charged more than RTO fee", "Charged on cancelled order")     # what a later settlement can put right (settled_since)
CLAIM = ("Ask portal for payment", "Raise payment ticket")    # what the claim file holds; SPF claims go through the SPF bots


SUMMARY_COLS = ["ORDER MONTH", "ORDERS", "DELIVERED", "RETURN + RTO", "CANCELLED", "IN TRANSIT", "NOT DISPATCHED", "SHOULD GET",
                "RECEIVED", "DIFFERENCE", "TO CLAIM", "TOO LATE TO CLAIM", "PAYOUT MISSING", "RECEIVED EXTRA", "PROBLEM ORDERS", "NOT DUE YET"]


def due_days(portal: str) -> int:
    return num(f"PAYMENT_DUE_DAYS_{portal}", DUE_DAYS.get(portal, 30))


def claim_days(portal: str) -> int | None:
    """Days after the settlement in which the portal takes a claim; None: no such limit known (AJIO)."""
    return num(f"PAYMENT_CLAIM_DAYS_{portal}", CLAIM_DAYS[portal]) if portal in CLAIM_DAYS else None


def _col(raw: pl.DataFrame, name: str, dtype=pl.Float64) -> pl.Expr:
    return (pl.col(name) if name in raw.columns else pl.lit(None)).cast(dtype, strict=False)


def _abs0(raw: pl.DataFrame, *names: str) -> pl.Expr:
    """The fees of a line, sign as the portal writes it or not: the sum of their sizes, 0 when none."""
    return pl.sum_horizontal(*(_col(raw, n).abs().fill_null(0) for n in names))


def _day(raw: pl.DataFrame, name: str) -> pl.Expr:
    return _col(raw, name, pl.Datetime("us")).dt.date() if name in raw.columns else pl.lit(None, dtype=pl.Date)


def zone_rebate(raw: pl.DataFrame, over: pl.Expr) -> pl.Expr:
    """Myntra: what it adds to the settlement of an order from its own warehouse (PO TYPE FBM) that stays near that warehouse: Rs 27 in the
    same state, Rs 22 in the same zone, nothing further away (our reading of the orders' states). Its payment file has no column for it, so it
    is told by the settlement itself: over (settled less what the listed fees leave) is one of the two amounts. Checked on 63,000 lines of 8 payment files of 2026:
    an FBM line is over by exactly 0, 22 or 27, a line from our own warehouse (PPMP) by 0. Any other amount is no rebate."""
    near = pl.any_horizontal(*((over - r).abs() <= TOLERANCE for r in ZONE_REBATE))
    return pl.when((_col(raw, "PO TYPE", pl.Utf8) == "FBM") & near).then(over).otherwise(0.0)


def money(portal: str, raw: pl.DataFrame, back: dict[str, str] | None = None) -> pl.DataFrame:
    """One row per RAW DATA line in the same columns for every portal:
    ACCOUNT, ORDER DATE, ORDER MONTH, DELIVERED DATE, ORDER ID, LINE ID, SKU, STATUS, QTY, SALE VALUE, SHOULD DELIVERED (what a delivered line
    should get, null when not known), RETURN FEES, RECEIVED (null: no payment line), SALE PAID (the sale itself is in it), TAKEN BACK (refund / reverse /
    credit note, 0 or minus), EVENT DATE (return / RTO), PAY DATE, NOT DISPATCHED, PACKED (or picked up; null: not known here),
    LEFT ON (the courier's pickup), KEPT (the return never came through: the customer has the piece), BACK (item back: True / False / null not known),
    COVERED (an SPF claim paid it), CLAIM PAID (the claim money in RECEIVED, 0 when none), KNOWN (payment known), and _ROW when raw has it (the orders master finds the line again by it)."""
    status = pl.col("FINAL STATUS").cast(pl.Utf8)
    pstatus = _col(raw, "PAYMENT STATUS", pl.Utf8)
    known = ~pstatus.is_in(list(NOT_KNOWN)).fill_null(False)
    common = [
        _col(raw, "ORDER DATE", pl.Datetime("us")).dt.date().alias("ORDER DATE"),
        _col(raw, "ORDER MONTH", pl.Datetime("us")).dt.date().alias("ORDER MONTH"),
        _day(raw, "DELIVERED DATE").alias("DELIVERED DATE"),
        pl.coalesce(_col(raw, "ORDER LINE ID", pl.Utf8), _col(raw, "ORDER ITEM ID", pl.Utf8)).alias("LINE ID"),
        status.alias("STATUS"),
        _col(raw, "QTY").fill_null(1).alias("QTY"),
        *([pl.col("_ROW")] if "_ROW" in raw.columns else []),
    ]
    if portal == "MYNTRA":
        fees = _abs0(raw, "COMMISSION", "FWD LOGISTICS", "TCS + TDS", "OTHER FWD CHARGES")
        paid = _col(raw, "FWD SETTLED AMT")
        # Myntra settles on what the customer paid (customer_paid_amt), less than the order's final amount when a
        # coupon or offer came off it; that gap is no short payment (counted in `coupon`)
        base = pl.coalesce(_col(raw, "CUSTOMER PAID"), _col(raw, "SALE PRICE (FINAL AMOUNT)"))
        rebate = zone_rebate(raw, paid - (base - fees))
        back_of = (pl.col("ORDER LINE ID").cast(pl.Utf8).replace_strict(back, default=None, return_dtype=pl.Utf8)
                   if back is not None else pl.lit(None, dtype=pl.Utf8))
        nod = _col(raw, "SPF / NOD AMT").fill_null(0)
        portal_status = _col(raw, "PORTAL ORDER STATUS", pl.Utf8)
        left = _day(raw, "PICKED UP DATE")
        cols = [
            _col(raw, "ACCOUNT", pl.Utf8).alias("ACCOUNT"),
            _col(raw, "STORE ORDER ID", pl.Utf8).alias("ORDER ID"),
            _col(raw, "SELLER SKU CODE", pl.Utf8).alias("SKU"),
            _col(raw, "SALE PRICE (FINAL AMOUNT)").alias("SALE VALUE"),
            pl.when(paid.is_not_null()).then(base - fees + rebate + nod.clip(0)).alias("SHOULD DELIVERED"),
            (_col(raw, "SALE PRICE (FINAL AMOUNT)") - _col(raw, "CUSTOMER PAID")).alias("COUPON"),
            (_abs0(raw, "FWD LOGISTICS", "RETURN LOGISTICS FEE") - rebate).alias("RETURN FEES"),
            _col(raw, "NET SETTLEMENT").alias("RECEIVED"),
            paid.is_not_null().alias("SALE PAID"),
            pl.min_horizontal(_col(raw, "REVERSE SETTLED AMT").fill_null(0), pl.lit(0.0)).alias("TAKEN BACK"),
            pl.coalesce(_day(raw, "RETURN CREATED DATE"), _day(raw, "RTO DATE")).alias("EVENT DATE"),
            pl.max_horizontal(_day(raw, "FWD PAYMENT DATE"), _day(raw, "REVERSE PAYMENT DATE")).alias("PAY DATE"),
            # Myntra leaves an order Packed when the courier picked it up and lost it: only one never picked up is ours to dispatch
            ((status == TRANSIT) & portal_status.is_in(["Packed", "WP"]) & left.is_null()).fill_null(False).alias("NOT DISPATCHED"),
            left.alias("LEFT ON"),
            ((portal_status == "Packed") | left.is_not_null()).fill_null(False).alias("PACKED"),
            pl.lit(False).alias("KEPT"),
            pl.when(back_of == "Return Received").then(True)
              .when(back_of.is_in(["", "Payment Received"])).then(False).otherwise(None).alias("BACK"),
            ((nod > 0) | back_of.is_in(["SPF Paid", "SPF Accepted"])).fill_null(False).alias("COVERED"),
            nod.clip(0).alias("CLAIM PAID"),
        ]
    elif portal == "FLIPKART":
        nothing = (status.is_in([DELIVERED, TRANSIT]) & (_col(raw, "NET SETTLEMENT").abs() <= TOLERANCE)
                   & ~(_col(raw, "SETTLED SALE") > 0).fill_null(False)).fill_null(False)
        received = pl.when(~nothing).then(_col(raw, "NET SETTLEMENT"))
        again = _col(raw, "PAID AGAIN", pl.Boolean).fill_null(False)
        refund = pl.when(again).then(0.0).otherwise(pl.min_horizontal(_col(raw, "REFUND").fill_null(0), pl.lit(0.0))
                                                         + _col(raw, "SALE REVERSED").fill_null(0))
        reverse = _abs0(raw, "REVERSE SHIPPING FEE")
        fund = _col(raw, "PROTECTION FUND").fill_null(0).clip(0)
        oms = _col(raw, "OMS STATUS", pl.Utf8).fill_null("").str.to_uppercase()
        cols = [
            pl.lit(None, dtype=pl.Utf8).alias("ACCOUNT"),
            _col(raw, "ORDER ID", pl.Utf8).alias("ORDER ID"),
            _col(raw, "SKU", pl.Utf8).alias("SKU"),
            _col(raw, "SALE VALUE").alias("SALE VALUE"),
            # Flipkart's sale amount less its fees: the item's settlement before any money taken back (a claim paid is in it)
            pl.when(received.is_not_null()).then(received - refund + reverse).alias("SHOULD DELIVERED"),
            # the marketplace fee already holds the reverse shipping fee; GST on it is charged on top (its Taxes)
            (_abs0(raw, "MARKETPLACE FEE") * (1 + GST_ON_FEES) + _abs0(raw, "TCS", "TDS")).alias("RETURN FEES"),
            received.alias("RECEIVED"),
            # the settlement's own sale row (SALE VALUE may come from the tax report); a refund row has no sale amount
            (_col(raw, "SETTLED SALE") > 0).fill_null(False).alias("SALE PAID"),
            refund.alias("TAKEN BACK"),
            _day(raw, "RETURN DATE").alias("EVENT DATE"),
            pl.when(~nothing).then(_day(raw, "PAYMENT DATE")).alias("PAY DATE"),
            ((status == TRANSIT) & _col(raw, "DISPATCHED DATE", pl.Utf8).is_null()).fill_null(False).alias("NOT DISPATCHED"),
            pl.lit(None, dtype=pl.Date).alias("LEFT ON"),
            pl.lit(None, dtype=pl.Boolean).alias("PACKED"),
            # asked back, never completed, and the order itself still says DELIVERED. Neither alone tells: "init" also stays on returns that came
            # back (2,300 of Feb to Aug 2026, their orders RETURNED), and an order can say DELIVERED for days after its return is completed
            ((status == RETURN) & (_col(raw, "RETURN STATUS", pl.Utf8).str.to_lowercase() != "completed")
             & (_col(raw, "PORTAL ORDER STATUS", pl.Utf8) == "DELIVERED") & ~oms.str.contains("RECEIVED")).fill_null(False).alias("KEPT"),
            pl.when(oms.str.contains("RECEIVED")).then(True).otherwise(None).alias("BACK"),
            ((fund > 0) & (fund >= CLAIM_SHARE * _col(raw, "SALE VALUE"))).fill_null(False).alias("COVERED"),
            fund.alias("CLAIM PAID"),
            pl.lit(None, dtype=pl.Float64).alias("COUPON"),
            pl.lit(None, dtype=pl.Float64).alias("TO COME"),
        ]
    elif portal == "AJIO":
        invoice_paid, credit = _col(raw, "INVOICE PAID"), _col(raw, "CREDIT NOTE DEBIT")
        posted = pl.coalesce(credit, _col(raw, "CREDIT NOTE TO COME"))      # a credit note counts once it is posted, paid invoice or not
        value = pl.when(_col(raw, "INVOICE VALUE") > 0).then(_col(raw, "INVOICE VALUE"))
        oms = oms_of(raw)
        # the AJIO SPF master's return result of the line (key "Cust Order No|Seller SKU", as ajio.py joins returns)
        key = (_col(raw, "CUST ORDER NO", pl.Utf8).str.strip_chars() + "|"
               + _col(raw, "SELLER SKU", pl.Utf8).str.strip_chars())
        back_of = (key.replace_strict(back, default=None, return_dtype=pl.Utf8) if back is not None
                   else pl.lit(None, dtype=pl.Utf8))
        cols = [
            pl.lit(None, dtype=pl.Utf8).alias("ACCOUNT"),
            _col(raw, "CUST ORDER NO", pl.Utf8).alias("ORDER ID"),
            _col(raw, "SELLER SKU", pl.Utf8).alias("SKU"),
            _col(raw, "SALE VALUE").alias("SALE VALUE"),
            # an invoice value of 0 is a line the order report gave no value: not known, never "should get 0"
            (value * (1 - AJIO_TDS)).alias("SHOULD DELIVERED"),
            (value * AJIO_TDS).fill_null(0).alias("RETURN FEES"),   # the TDS kept on the G4 is not given back
            # the SRM ledger itself: G4 cleared + IC reversed
            pl.when(invoice_paid.is_not_null() | credit.is_not_null())
              .then(invoice_paid.fill_null(0) + credit.fill_null(0)).alias("RECEIVED"),
            invoice_paid.is_not_null().alias("SALE PAID"),
            pl.min_horizontal(posted.fill_null(0), pl.lit(0.0)).alias("TAKEN BACK"),
            _day(raw, "RETURN CREATED DATE").alias("EVENT DATE"),
            _day(raw, "PAYMENT DATE").alias("PAY DATE"),
            # not known here: AJIO fills the shipment date when the label is made, and the pickup scans are the orders master's
            pl.lit(None, dtype=pl.Boolean).alias("NOT DISPATCHED"),
            pl.lit(None, dtype=pl.Date).alias("LEFT ON"),
            pl.lit(None, dtype=pl.Boolean).alias("PACKED"),
            # an RTO never picked up is a parcel that never left us: not kept by anyone else, so not here
            ((status == RETURN) & (back_of == "Not Picked Up") & ~oms.str.contains("RECEIVED")).fill_null(False).alias("KEPT"),
            pl.when(oms.str.contains("RECEIVED") | (back_of == "Return Received")).then(True)
              .when(back_of.is_in(["", "Claim Raised"])).then(False).otherwise(None).alias("BACK"),
            (back_of == "Claim Raised").fill_null(False).alias("COVERED"),
            pl.lit(0.0).alias("CLAIM PAID"),                       # AJIO's ledger shows no claim payment
            pl.lit(None, dtype=pl.Float64).alias("COUPON"),
            _col(raw, "INVOICE TO COME").alias("TO COME"),
        ]
    else:
        raise ValueError(f"no payment reconciliation for {portal}")
    if portal != "AJIO":
        # a Delivered line (the report's month-end / window status) whose money the portal took back by a reverse /
        # refund line was returned after that window: a return here, not a payment to chase
        # Flipkart, no payment, no line in the returns reports (Feb and Mar 2026 have only part of theirs): what its own order report calls
        # returned is no unpaid delivery, an RTO when it has no delivery day; an item only the Sales Report has may have come back too, not known
        said = _col(raw, "PORTAL ORDER STATUS", pl.Utf8).is_in(["RETURNED", "RETURN_REQUESTED"]).fill_null(False)
        unpaid = (status == DELIVERED) & received.is_null() if portal == "FLIPKART" else pl.lit(False)
        elsewhere = (_col(raw, "SOURCE", pl.Utf8) != "Orders report").fill_null(False)
        sale = _col(raw, "FWD SETTLED AMT" if portal == "MYNTRA" else "SETTLED SALE") > TOLERANCE
        out = raw.select(*common, *cols, (known & ~(unpaid & elsewhere)).alias("KNOWN"), (unpaid & said).alias("_BACK"),
                         ((status == TRANSIT) & sale).fill_null(False).alias("_SOLD"))
        sold, undone = pl.col("_SOLD"), pl.col("TAKEN BACK") < -TOLERANCE
        late = ((pl.col("STATUS") == DELIVERED) | sold) & undone
        fk = pl.lit(portal == "FLIPKART")
        rto = (pl.col("_BACK") & pl.col("DELIVERED DATE").is_null()) | (sold & undone & fk)
        return out.with_columns(pl.when(rto).then(pl.lit(RTO)).when(late | pl.col("_BACK")).then(pl.lit(RETURN))
                                  .when(sold & ~fk).then(pl.lit(DELIVERED)).otherwise(pl.col("STATUS")).alias("STATUS"),
                                pl.col("NOT DISPATCHED") & ~sold).drop("_BACK", "_SOLD")
    # Delivered by the RTV report, yet AJIO took the money back by credit note and OMSGuru / the return report show
    # the item came back or a return was raised: a return the RTV report missed, not a payment to chase
    # (the SPF master holds returns the saved return reports miss: 4 parcels of Aug 2026, back with us, stood as payment tickets)
    sign = (oms_of(raw).str.contains("RETURN") | _day(raw, "RETURN CREATED DATE").is_not_null()
            | back_of.is_in(["", "Return Received", "Claim Raised"]).fill_null(False)).fill_null(False)
    out = raw.select(*common, *cols, known.alias("KNOWN"), sign.alias("_SIGN"),
                     oms_of(raw).str.contains("CANCEL").alias("_CANCEL"))
    came_back = (pl.col("STATUS") == DELIVERED) & (pl.col("TAKEN BACK") < -TOLERANCE) & pl.col("_SIGN")
    return out.with_columns(pl.when(came_back).then(pl.when(pl.col("_CANCEL")).then(pl.lit(RTO)).otherwise(pl.lit(RETURN)))
                              .otherwise(pl.col("STATUS")).alias("STATUS")).drop("_SIGN", "_CANCEL")


def oms_of(raw: pl.DataFrame) -> pl.Expr:
    return _col(raw, "OMS STATUS", pl.Utf8).fill_null("").str.to_uppercase()


@dataclass
class Recon:
    portal: str
    lines: pl.DataFrame                 # every known line with SHOULD GET, RECEIVED, DIFFERENCE, PROBLEM
    left_out: int = 0                   # lines whose payment is not known (not in lines, but for the owner's own, LEFT_BY_OWNER)
    left_out_months: list = field(default_factory=list)
    no_value: int = 0                   # due delivered lines with payment known but no value to check it against
    coupon: float = 0.0                 # Myntra: final amount less customer_paid_amt on due delivered lines, mostly the delivery charge
    paid_to: date | None = None         # the latest payment in the portal's payment data
    no_estimate: int = 0                # due delivered lines with no payment and no sale value to estimate from
    no_value_paid: float = 0.0          # what the no_value lines received: in neither SHOULD GET nor RECEIVED

    @property
    def problems(self) -> pl.DataFrame:
        return self.lines.filter(pl.col("PROBLEM").is_not_null())

    @property
    def claims(self) -> pl.DataFrame:
        """The lines to ask the portal for: not paid, short paid, charged too much, with their CLAIM AMOUNT; their window not over."""
        return self._ask.filter(pl.col("CLAIM WINDOW").ne_missing(OVER))

    @property
    def too_late(self) -> pl.DataFrame:
        """The lines that could have been claimed, whose window is over."""
        return self._ask.filter(pl.col("CLAIM WINDOW") == OVER)

    @property
    def _ask(self) -> pl.DataFrame:
        return self.problems.filter(pl.col("WHAT TO DO").is_in(CLAIM) & (pl.col("CLAIM AMOUNT") > 0))


def estimate(m: pl.DataFrame) -> pl.DataFrame:
    """m with SHOULD DELIVERED of a Delivered line that has no payment line filled from its sale value, and ESTIMATED. The
    rate: what the paid Delivered lines of the same account and order month should get per rupee of sale value; the
    account's, then the portal's own when that month has none. No rate or no sale value: left not known."""
    paid = m.filter((pl.col("STATUS") == DELIVERED) & pl.col("RECEIVED").is_not_null() & pl.col("SHOULD DELIVERED").is_not_null()
                    & (pl.col("SALE VALUE") > 0))
    rate = pl.col("SHOULD DELIVERED").sum() / pl.col("SALE VALUE").sum()
    every = paid.select(rate).item() if paid.height else None
    m = (m.join(paid.group_by("ACCOUNT", "ORDER MONTH").agg(rate.alias("_month")), on=["ACCOUNT", "ORDER MONTH"],
                how="left", nulls_equal=True, maintain_order="left")
          .join(paid.group_by("ACCOUNT").agg(rate.alias("_account")), on="ACCOUNT", how="left", nulls_equal=True, maintain_order="left"))
    guess = (pl.when(pl.col("SALE VALUE") > 0)
               .then(pl.col("SALE VALUE") * pl.coalesce("_month", "_account", pl.lit(every, dtype=pl.Float64))))
    need = (pl.col("STATUS") == DELIVERED) & pl.col("RECEIVED").is_null() & pl.col("SHOULD DELIVERED").is_null() & guess.is_not_null()
    return (m.with_columns(need.fill_null(False).alias("ESTIMATED"))
             .with_columns(pl.when("ESTIMATED").then(guess).otherwise(pl.col("SHOULD DELIVERED")).alias("SHOULD DELIVERED"))
             .drop("_month", "_account"))


def payout_missing(m: pl.DataFrame) -> pl.Expr:
    """True for the unpaid Delivered lines of an account and delivery day on which at least MISSING_LINES lines and
    MISSING_SHARE of the day's have no payment. Portals pay the lines of a delivery day together, so single unpaid orders
    are spread over the days, while a payout that is not in the payment reports takes a block of one or a few days."""
    unpaid = (pl.col("STATUS") == DELIVERED) & pl.col("RECEIVED").is_null()
    day = ["ACCOUNT", "DELIVERED DATE"]
    n = unpaid.sum().over(day)
    return (pl.col("DELIVERED DATE").is_not_null() & unpaid & (n >= MISSING_LINES)
            & (n >= MISSING_SHARE * (pl.col("STATUS") == DELIVERED).sum().over(day))).fill_null(False)


def payout_day(m: pl.DataFrame) -> pl.DataFrame:
    """m with _PAYOUT, the day the portal paid the Delivered lines of the line's account and delivery day, and _CAME, that day when it is
    sure enough to call a line without a payment missed. A day of PAYOUT_LINES or more lines: when PAYOUT_SHARE of them were
    paid (checked on three order months of Myntra: all but a few lines of a day are paid on one date). A smaller day: the delivery day plus the
    days nine of ten paid lines of the account took. A day whose payout has not come has no _CAME.
    _LONGEST, for a line with no delivery date: its order date plus the days 99 of 100 paid lines of the account took from the order,
    so an old order is not shown as one that can still be claimed. It never makes a line a claim (not in _CAME)."""
    key = ["ACCOUNT", "DELIVERED DATE"]
    done = m.filter((pl.col("STATUS") == DELIVERED) & pl.col("DELIVERED DATE").is_not_null())
    days = (done.group_by(key).agg(pl.len().alias("_n"), pl.col("PAY DATE").drop_nulls().sort().alias("_paid"))
                .with_columns(pl.col("_paid").list.get((pl.col("_n") * PAYOUT_SHARE).ceil().cast(pl.Int64) - 1, null_on_oob=True).alias("_peers"))
                .select(*key, "_n", "_peers"))
    took = (pl.col("PAY DATE") - pl.col("DELIVERED DATE")).dt.total_days()
    usual = (done.filter(pl.col("PAY DATE").is_not_null()).group_by("ACCOUNT")
                 .agg(took.quantile(0.9, "higher").cast(pl.Int64).alias("_took"), pl.len().alias("_known"))
                 .filter(pl.col("_known") >= USUAL_LINES).select("ACCOUNT", "_took"))
    whole = (pl.col("PAY DATE") - pl.col("ORDER DATE")).dt.total_days()
    longest = (m.filter((pl.col("STATUS") == DELIVERED) & pl.col("PAY DATE").is_not_null() & pl.col("ORDER DATE").is_not_null())
                .group_by("ACCOUNT").agg(whole.quantile(0.99, "higher").cast(pl.Int64).alias("_whole"), pl.len().alias("_known"))
                .filter(pl.col("_known") >= USUAL_LINES).select("ACCOUNT", "_whole"))
    many = pl.col("_n") >= PAYOUT_LINES
    return (m.join(days, on=key, how="left", nulls_equal=True, maintain_order="left")
             .join(usual, on="ACCOUNT", how="left", nulls_equal=True, maintain_order="left")
             .join(longest, on="ACCOUNT", how="left", nulls_equal=True, maintain_order="left")
             .with_columns((pl.col("DELIVERED DATE") + pl.duration(days=pl.col("_took"))).cast(pl.Date).alias("_usual"),
                           pl.when(pl.col("DELIVERED DATE").is_null())
                             .then((pl.col("ORDER DATE") + pl.duration(days=pl.col("_whole"))).cast(pl.Date)).alias("_LONGEST"))
             .with_columns(pl.when(many).then("_peers").otherwise("_usual").alias("_CAME"),
                           pl.when(many).then(pl.coalesce("_peers", "_usual")).otherwise("_usual").alias("_PAYOUT"))
             .drop("_n", "_peers", "_took", "_usual", "_whole"))


def left_by_owner(portal: str) -> pl.Expr:
    """The unpaid orders of a missing payout the owner said to leave (LEFT_BY_OWNER)."""
    days = [(pl.col("ACCOUNT") == a) & pl.col("DELIVERED DATE").is_between(first, last) for (p, a), (first, last) in LEFT_BY_OWNER.items() if p == portal]
    return (pl.any_horizontal(pl.lit(False), *days) & (pl.col("STATUS") == DELIVERED) & pl.col("RECEIVED").is_null()).fill_null(False)


def reconcile(portal: str, raw: pl.DataFrame, today: date, back: dict[str, str] | None = None) -> Recon:
    m = money(portal, raw, back).with_columns(left_by_owner(portal).alias("_LEFT"))
    unknown = m.filter(~pl.col("KNOWN") | pl.col("_LEFT"))
    m = payout_day(estimate(m.filter(pl.col("KNOWN"))))
    paid_to = m["PAY DATE"].max()
    as_of = min(today, paid_to) if isinstance(paid_to, date) else None      # no payment at all: nothing is due
    due = (pl.col("ORDER DATE") <= pl.lit(as_of).dt.offset_by(f"-{due_days(portal)}d")) if as_of else pl.lit(False)
    status, recv = pl.col("STATUS"), pl.col("RECEIVED")
    window = claim_days(portal)
    # settled before DUE_DAYS: judged now, or its claim window would be over first. Money taken back only once its sale is paid too:
    # Myntra and Flipkart now and then take it back some days before they pay the sale (Flipkart NOV-26: 7 days in the middle)
    settled = recv.is_not_null() & pl.col("PAY DATE").is_not_null() & (
        pl.when(status == RTO).then(pl.col("SALE PAID") | (pl.col("TAKEN BACK") >= -TOLERANCE))
          .when(status == RETURN).then(pl.col("SALE PAID") & pl.col("SHOULD DELIVERED").is_not_null())
          .otherwise(pl.col("SHOULD DELIVERED").is_not_null() | (status == CANCELLED)))
    missed = (status == DELIVERED) & recv.is_null() & (pl.col("_CAME") < pl.lit(as_of, dtype=pl.Date))
    early = ((settled | missed).fill_null(False) & ~due.fill_null(False)) if window is not None and as_of else pl.lit(False)
    # paid, not taken back, and the customer has the piece: the sale's own money, nothing to give back
    kept = (pl.col("KEPT") & (status == RETURN) & pl.col("SALE PAID") & (pl.col("TAKEN BACK") >= -TOLERANCE)).fill_null(False)
    ret = status.is_in([RETURN, RTO]) & ~kept
    should = (pl.when((status == DELIVERED) | kept).then(pl.col("SHOULD DELIVERED"))
                .when(ret).then(pl.col("CLAIM PAID") - pl.col("RETURN FEES"))
                .when(status == CANCELLED).then(pl.col("CLAIM PAID")))
    got = recv.fill_null(0)
    long_ago = pl.lit(today).dt.offset_by(f"-{RETURN_BACK_DAYS}d")
    old_event = pl.col("EVENT DATE") <= long_ago
    # packed this long ago and still Packed: the courier has it or lost it (its pickup day is now and then not in the file, 1 Jan 1970)
    gone = ((status == TRANSIT) & pl.col("PACKED") & (pl.coalesce("LEFT ON", "ORDER DATE") <= long_ago)).fill_null(False)
    problem = (
        pl.when("_LEFT").then(None)
          .when(gone).then(pl.when(~pl.col("COVERED")).then(pl.lit(NEVER_CAME)))
          .when(pl.col("NOT DISPATCHED") & (pl.col("ORDER DATE") <= pl.lit(today).dt.offset_by(f"-{NOT_DISPATCHED_DAYS}d")))
          .then(pl.lit(f"Not dispatched in {NOT_DISPATCHED_DAYS} days"))
          .when(~due & ~early).then(None)
          .when((status == DELIVERED) & recv.is_null()).then(pl.when("_MISSING").then(pl.lit(PAYOUT_MISSING)).otherwise(pl.lit(NOT_PAID)))
          .when((status == DELIVERED) & (pl.col("TAKEN BACK") < -TOLERANCE)).then(pl.lit("Payment taken back"))
          .when(((status == DELIVERED) | kept) & (got < pl.col("SHOULD GET") - TOLERANCE)).then(pl.lit("Short paid"))
          .when((status == RETURN) & (got < pl.col("SHOULD GET") - TOLERANCE)).then(pl.lit("Charged more than return fee"))
          .when((status == RTO) & (got < pl.col("SHOULD GET") - TOLERANCE)).then(pl.lit("Charged more than RTO fee"))
          .when(ret & (pl.col("TAKEN BACK") < -TOLERANCE) & (pl.col("BACK") == False) & ~pl.col("COVERED")  # noqa: E712
                & old_event.fill_null(False)).then(pl.lit(LOST))
          .when((status == CANCELLED) & (got < -TOLERANCE)).then(pl.lit("Charged on cancelled order"))
          # claim money alone (Flipkart gives a small fee back) is no sale that is still paid
          .when(ret & (pl.col("TAKEN BACK") >= -TOLERANCE) & (got - pl.col("CLAIM PAID") > TOLERANCE) & ~pl.col("COVERED")).then(pl.lit(NOT_BACK_YET))
          .when((got > pl.col("SHOULD GET") + EXTRA_FROM) & ~pl.col("COVERED")).then(pl.lit(EXTRA))
          .otherwise(None))
    lines = (m.with_columns(pl.when(~pl.col("_LEFT")).then(should.round(2)).alias("SHOULD GET"), pl.col("ESTIMATED") & ~pl.col("_LEFT"),
                            due.fill_null(False).alias("DUE"), payout_missing(m).alias("_MISSING"), early.alias("_EARLY"))
              .with_columns(problem.alias("PROBLEM"), pl.col("NOT DISPATCHED") & ~gone)
              # before DUE_DAYS only a claim counts: a return not taken back yet, or too much paid, may still be put right
              .with_columns(pl.when(~pl.col("_EARLY") | (pl.col("PROBLEM") == PAYOUT_MISSING)
                                    | pl.col("PROBLEM").replace_strict(TODO, default="", return_dtype=pl.Utf8).is_in(CLAIM))
                              .then("PROBLEM").alias("PROBLEM"))
              .with_columns((pl.col("DUE") | (pl.col("_EARLY") & pl.col("PROBLEM").is_not_null())).alias("DUE"))
              .with_columns((got - pl.col("SHOULD GET")).round(2).alias("DIFFERENCE"),
                            pl.col("PROBLEM").replace_strict(TODO, default="Dispatch or cancel", return_dtype=pl.Utf8)
                              .alias("WHAT TO DO"),
                            (pl.lit(today) - pl.col("ORDER DATE")).dt.total_days().alias("DAYS"))
              .with_columns(pl.when(pl.col("WHAT TO DO").is_in(CLAIM) & pl.col("PROBLEM").is_not_null())
                              .then(-pl.col("DIFFERENCE")).alias("CLAIM AMOUNT"))
              .with_columns(pl.when(pl.col("CLAIM AMOUNT").is_not_null()).then(pl.coalesce("PAY DATE", "_PAYOUT", "_LONGEST")).alias("_FROM"))
              .with_columns(last_date(window).alias("LAST DATE"),
                            pl.when(pl.col("_FROM").is_not_null() & (window is not None))
                              .then(pl.when(pl.col("PAY DATE").is_not_null()).then(pl.lit(OWN_DAY))
                                      .when(pl.col("_PAYOUT").is_not_null()).then(pl.lit(PEERS_DAY)).otherwise(pl.lit(ORDER_DAY)))
                              .alias("LAST DATE FROM"))
              .with_columns(pl.when(pl.col("CLAIM AMOUNT").is_null() | (window is None)).then(None)
                              .when(pl.col("LAST DATE").is_null()).then(pl.lit(NOT_KNOWN_DAY))
                              .when(pl.col("LAST DATE") < pl.lit(today)).then(pl.lit(OVER)).otherwise(pl.lit(OPEN)).alias("CLAIM WINDOW"))
              .drop("_LEFT", "_MISSING", "_EARLY", "_CAME", "_PAYOUT", "_LONGEST", "_FROM"))
    months = sorted(unknown["ORDER MONTH"].drop_nulls().unique().to_list())
    no_value = lines.filter(pl.col("DUE") & (pl.col("STATUS") == DELIVERED) & pl.col("RECEIVED").is_not_null() & pl.col("SHOULD GET").is_null())
    coupon = float(lines.filter(pl.col("DUE") & (pl.col("STATUS") == DELIVERED))["COUPON"].fill_null(0).sum() or 0)
    no_estimate = lines.filter(pl.col("PROBLEM").is_in([NOT_PAID, PAYOUT_MISSING]) & pl.col("SHOULD GET").is_null()).height
    return Recon(portal, lines, unknown.height, months, no_value.height, round(coupon, 2),
                 paid_to if isinstance(paid_to, date) else None, no_estimate, round(float(no_value["RECEIVED"].sum() or 0), 2))


def settled_since(rec: Recon, later: pl.DataFrame) -> int:
    """Take off rec the problems the portal put right after its newest payment file; how many. later: ORDER ID, SKU, PAID ON, NET of the
    order lines the orders master (which reads the settlements up to yesterday) finds right. A line of an order with two of a SKU
    is left as it is: nobody knows which one was paid. Until 25 Dec 2026 an order paid in December stood as not paid till January's files."""
    if rec.paid_to is None:
        return 0
    key = ["ORDER ID", "SKU"]
    since = later.filter(pl.col("PAID ON") > rec.paid_to, pl.col("NET").is_not_null()).unique(key, keep="none")
    x = rec.lines.join(since.select(*key, "PAID ON", "NET"), on=key, how="left", maintain_order="left")
    net, should = pl.col("NET"), pl.col("SHOULD GET")
    right = (net.is_not_null() & pl.col("PROBLEM").is_in(PUT_RIGHT) & (pl.len().over(key) == 1)
             & ((pl.col("PROBLEM") != EXTRA) | (net <= should + EXTRA_FROM))).fill_null(False)
    x = x.with_columns(right.alias("_RIGHT")).with_columns(
        # nothing is short any more, so a sum we had estimated, or fees charged since, are what the portal's own settlement says
        pl.when(pl.col("_RIGHT") & (pl.col("ESTIMATED") | should.is_null() | (net < should))).then(net).otherwise(should).alias("SHOULD GET"),
        pl.when("_RIGHT").then(net).otherwise(pl.col("RECEIVED")).alias("RECEIVED"),
        pl.when("_RIGHT").then("PAID ON").otherwise(pl.col("PAY DATE")).alias("PAY DATE"),
        (pl.col("ESTIMATED") & ~pl.col("_RIGHT")).alias("ESTIMATED"),
        *(pl.when(~pl.col("_RIGHT")).then(c).alias(c) for c in OF_PROBLEM))
    x = x.with_columns(pl.when("_RIGHT").then((pl.col("RECEIVED") - pl.col("SHOULD GET")).round(2)).otherwise(pl.col("DIFFERENCE")).alias("DIFFERENCE"))
    n = int(x["_RIGHT"].sum())
    rec.lines = x.drop("_RIGHT", "PAID ON", "NET")
    rec.no_estimate = rec.lines.filter(pl.col("PROBLEM").is_in([NOT_PAID, PAYOUT_MISSING]) & pl.col("SHOULD GET").is_null()).height
    return n


def still_out(rec: Recon, orders: pl.DataFrame) -> int:
    """Take off rec the "Packed, never delivered" lines the orders master knows better: it reads the portal's newest orders, settlements and
    tickets and asks the couriers. How many. orders: ORDER ID, SKU, OUT (still with the courier or lost, its claim still to raise). A line it
    does not have stays. 29 Dec 2026: 6 of 17 had been delivered since, or their claim was accepted, paid or rejected."""
    key = ["ORDER ID", "SKU"]
    x = rec.lines.join(orders.group_by(key).agg(pl.col("OUT").any()), on=key, how="left", maintain_order="left")
    back = (pl.col("PROBLEM") == NEVER_CAME) & ~pl.col("OUT").fill_null(True)
    n = x.filter(back).height
    rec.lines = x.with_columns(pl.when(~back.fill_null(False)).then(c).alias(c) for c in OF_PROBLEM).drop("OUT")
    return n


def last_date(window: int | None) -> pl.Expr:
    return (pl.col("_FROM") + pl.duration(days=window)).cast(pl.Date) if window is not None else pl.lit(None, dtype=pl.Date)


def summary(rec: Recon) -> pl.DataFrame:
    """One row per order month, then TOTAL: units by status, money of the due lines (empty in a month with none due), problem lines, units
    not due. RECEIVED EXTRA is the problem list's own orders of that kind: until 27 Dec 2026 it added up every line above 0, so SPF claims
    paid and Myntra's zone rebates stood as money received too much."""
    x = rec.lines
    q = pl.col("QTY")
    st = pl.col("STATUS")
    due = pl.col("DUE")
    known = due & pl.col("SHOULD GET").is_not_null()
    # AJIO's old months: only the cancelled orders are known, the rest is left out. That month has nothing to say either
    told = (st != CANCELLED) | (pl.col("RECEIVED").fill_null(0) != 0)
    some = lambda e, of: pl.when(of.any()).then(e)  # noqa: E731 - a month with no order due has nothing to say: empty, not 0
    by = (x.filter(pl.col("ORDER MONTH").is_not_null()).group_by("ORDER MONTH").agg(
        q.sum().alias("ORDERS"),
        q.filter(st == DELIVERED).sum().alias("DELIVERED"),
        q.filter(st.is_in([RETURN, RTO])).sum().alias("RETURN + RTO"),
        q.filter(st == CANCELLED).sum().alias("CANCELLED"),
        q.filter(~st.is_in([DELIVERED, RETURN, RTO, CANCELLED]).fill_null(False)).sum().alias("IN TRANSIT"),    # the rest: the four add up to ORDERS
        some(q.filter(pl.col("NOT DISPATCHED")).sum(), pl.col("NOT DISPATCHED").is_not_null()).alias("NOT DISPATCHED"),
        some(pl.col("SHOULD GET").filter(known).sum().round(2), known & told).alias("SHOULD GET"),
        some(pl.col("RECEIVED").filter(known).fill_null(0).sum().round(2), known & told).alias("RECEIVED"),
        some(pl.col("DIFFERENCE").filter(known).sum().round(2), known & told).alias("DIFFERENCE"),
        some(pl.col("CLAIM AMOUNT").filter(pl.col("CLAIM WINDOW").ne_missing(OVER)).sum().round(2), due & told).alias("TO CLAIM"),
        some(pl.col("CLAIM AMOUNT").filter(pl.col("CLAIM WINDOW") == OVER).sum().round(2), due & told).alias("TOO LATE TO CLAIM"),
        some((-pl.col("DIFFERENCE")).filter(pl.col("PROBLEM") == PAYOUT_MISSING).sum().round(2), due & told).alias("PAYOUT MISSING"),
        some(pl.col("DIFFERENCE").filter(pl.col("PROBLEM").is_in([NOT_BACK_YET, EXTRA])).sum().round(2), known & told).alias("RECEIVED EXTRA"),
        pl.col("PROBLEM").is_not_null().sum().alias("PROBLEM ORDERS"),
        q.filter(~due).sum().alias("NOT DUE YET"),
    ).sort("ORDER MONTH"))
    by = by.with_columns(pl.col("ORDER MONTH").cast(pl.Utf8).alias("ORDER MONTH"))
    if not by.height:
        return pl.DataFrame(schema={c: pl.Utf8 if c == "ORDER MONTH" else pl.Float64 for c in SUMMARY_COLS})
    total = by.select(pl.lit("TOTAL").alias("ORDER MONTH"), *[pl.when(pl.col(c).is_not_null().any()).then(pl.col(c).sum()).alias(c) for c in SUMMARY_COLS[1:]])
    return pl.concat([by.select(SUMMARY_COLS), total.select(SUMMARY_COLS)], how="vertical_relaxed")


def to_do() -> pl.Expr:
    """WHAT TO DO as people read it: a claim whose window is over is none to raise (29 Dec 2026: 730 such lines said "Raise payment ticket")."""
    return pl.when(pl.col("CLAIM WINDOW") == OVER).then(pl.lit(LATE)).otherwise("WHAT TO DO").alias("WHAT TO DO")


def problem_list(rec: Recon) -> pl.DataFrame:
    cols = ["ORDER DATE"] + (["ACCOUNT"] if rec.portal == "MYNTRA" else []) + [
        "ORDER ID", "SKU", "STATUS", "SALE VALUE", "SHOULD GET", "ESTIMATED", "RECEIVED", "DIFFERENCE", "PROBLEM", "WHAT TO DO", "DAYS"]
    return rec.problems.sort(["ORDER DATE", "ORDER ID"], nulls_last=True).with_columns(yes_no("ESTIMATED"), to_do()).select(cols)


def yes_no(name: str) -> pl.Expr:
    return pl.when(pl.col(name)).then(pl.lit("Yes")).otherwise(pl.lit("")).alias(name)


def claim_list(rec: Recon, rows: pl.DataFrame | None = None) -> pl.DataFrame:
    """The claim file's rows (rec.claims, or these): the earliest last date first (a portal with no window: none), then the largest amount.
    ESTIMATED: the portal's own figure may differ."""
    window = claim_days(rec.portal) is not None
    cols = (["ACCOUNT"] if rec.portal == "MYNTRA" else []) + ["ORDER ID"] + ([] if rec.portal == "AJIO" else ["LINE ID"]) + [
        "SKU", "ORDER DATE", "DELIVERED DATE", "STATUS", "PROBLEM", "SALE VALUE", "SHOULD GET", "RECEIVED", "CLAIM AMOUNT",
        "ESTIMATED"] + (["LAST DATE", "LAST DATE FROM"] if window else []) + ["WHAT TO DO"]
    return ((rec.claims if rows is None else rows)
            .sort(["LAST DATE", "CLAIM AMOUNT", "ORDER ID"], descending=[False, True, False], nulls_last=True)
            .with_columns(yes_no("ESTIMATED"), pl.col("RECEIVED").fill_null(0), to_do()).select(cols))


def month_text(months) -> str:
    return ", ".join(f"{m:%b-%y}" for m in months if isinstance(m, (date, datetime)))
