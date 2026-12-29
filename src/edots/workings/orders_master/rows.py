"""The rules of the orders master, no Drive and no portal in them: one row per order line with what happened to the order, what we
have of it ourselves, its money, its claim and its profit.

SCENARIO (owner, 24 Dec 2026): an order is cancelled before dispatch, RTO, delivered or a customer return; one not finished yet is
In Transit. It is the business report's final status (business_report) with these differences, as this sheet follows an order to
its end: a return counts whenever it came, not only up to the next month's 14th; a sale the portal took the money of back is a
return (payment_recon/recon.money); and an order that went out and came back undelivered is an RTO: one Myntra calls cancelled after the
courier took it, or one a portal still calls on its way whose piece the warehouse booked in. (AJIO gives a shipment date to orders that
never left, so there a cancelled order stays cancelled.)

OUR STATUS: whether the piece is back with us, by the warehouse's GRN lines, the SPF masters, OMSGuru and the return reconciliation
(its TO CHECK and BOOK IN ERP rows). A piece is NOT RECEIVED only when a source that would know says so: the SPF master, the return
reconciliation, or the GRN lines of days whose pieces were booked in with their order id or AWB (Register.unsure). A piece booked
with neither that could be the return's makes it NOT KNOWN, as in the return reconciliation. A return
still on its way is ON THE WAY for BACK_DAYS days; one the portal delivered back, for the days the return reconciliation gives the
warehouse to book it in (return_recon.grace_days), or GRN_DAYS from the return when the portal does not say which day. Returns of SJIT,
FBM and FBF orders go to the portal's own warehouse. NOT PICKED UP (AJIO, Flipkart): the courier never took the piece from the customer (Flipkart: its
return never completed and the order still DELIVERED, recon.money's KEPT, BACK_DAYS after it was asked for), so there is
nothing to come back and nothing to claim; its sale stays paid. An order the portal still calls on its way so long before the last payment
read (lost_days) that its sale would have been paid is LOST WITH COURIER once it had gone out (an RTO when the portal's status says so), and
cancelled when it never had. The couriers are asked about such orders first (sources.by_couriers): delivered, back or still moving by their own
scans comes before the portal's old status.

PAYMENT STATUS and the payment claims are the payment reconciliation's (payment_recon/recon.py), so they agree with the daily claim list.

PROFIT / LOSS = what the portal paid in the end, less the product cost of a piece that is gone (delivered, or not received back).
Known only once the money is final: an order not paid yet, or on its way, is PENDING. A return of which nobody knows whether it came
back counts no product cost, as in the P&L; the summary counts these pieces.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import date

import polars as pl
import polars.selectors as cs

from ..business_report import ajio, pnl
from ..order_recon import couriers
from ..payment_recon import recon
from ..return_recon.recon import Register, Return, assign, clean_awb, grace_days, order_key

CANCELLED, RTO, DELIVERED, RETURN, TRANSIT = "CANCELLED BEFORE DISPATCH", "RTO", "DELIVERED", "CUSTOMER RETURN", "IN TRANSIT"
SCENARIOS = (CANCELLED, RTO, DELIVERED, RETURN, TRANSIT)
OF_STATUS = {recon.CANCELLED: CANCELLED, recon.RTO: RTO, recon.DELIVERED: DELIVERED, recon.RETURN: RETURN, recon.TRANSIT: TRANSIT}

RECEIVED, NOT_RECEIVED, ON_THE_WAY, NOT_PICKED, UNKNOWN, AT_PORTAL = (
    "RECEIVED", "NOT RECEIVED", "ON THE WAY", "NOT PICKED UP", "NOT KNOWN", "AT PORTAL WAREHOUSE")
MISSING_HERE, MISSING_AWAY = "NOT RECEIVED: DELIVERED BACK, NOT IN THE ERP", "NOT RECEIVED: LOST ON THE WAY BACK"
NOT_LEFT, BACK_TOO, WAITING, OUT, LOST = "NOT DISPATCHED", "PIECE BACK WITH US", "TO DISPATCH", "WITH COURIER", "LOST WITH COURIER"

PAID, UNPAID, SHORT, TAKEN, NOT_DUE, NO_MONEY, EXTRA_CHARGE, STILL_PAID, BY_FILE = (
    "PAID", "UNPAID", "SHORT PAID", "MONEY TAKEN BACK", "NOT DUE YET", "NOTHING DUE", "CHARGED EXTRA", "PAID, NOT TAKEN BACK YET",
    "AS PER MONTHLY FILE")

PROFIT, LOSS, NIL, PENDING, NO_COST = "PROFIT", "LOSS", "NO PROFIT NO LOSS", "PENDING", "COST NOT KNOWN"

CLAIM_PAID, ACCEPTED, REJECTED, IN_REVIEW, CLOSED, NOT_RAISED, TOO_LATE, REFUSED = (
    "PAID", "ACCEPTED, NOT PAID YET", "REJECTED", "WAITING FOR PORTAL", "CLOSED", "NOT RAISED", "NOT RAISED, TOO LATE", "COULD NOT BE RAISED")
CLAIM_NOW = "TO CLAIM NOW"              # the ORDERS sheet's word for a claim not raised whose window is open
NO_TICKET = "UNABLE TO RAISE TICKET"    # the SPF master's TICKET ID when the portal took none
OPEN, SOON, OVER, NO_DATE = "OPEN", "WINDOW NOT OPEN YET", "OVER", "LAST DATE NOT KNOWN"
TICKET_STATE = {"PAYMENT_COMPLETED": CLAIM_PAID, "ACCEPT": ACCEPTED, "INVOICE_INITIATED": ACCEPTED, "APPROVED": ACCEPTED,
                "REJECT": REJECTED, "REJECTED": REJECTED, "RESOLVED": CLOSED, "CLOSED": CLOSED, "COMPLETED": CLOSED, "AUTO_CLOSED": CLOSED,
                "WITHDRAWN": CLOSED, "CANCELLED": CLOSED, "CANCELED": CLOSED}

# the return reconciliation's sheets and their word on a return. It hands the pieces booked with no id out over the returns of every portal, so
# the one it calls missing is missing (29 Dec 2026: 7 Flipkart returns were NOT KNOWN here, NOT RECEIVED there)
LOOK = {"BOOK IN ERP": RECEIVED, "NO ORDER ID IN ERP": RECEIVED, "TO CHECK": UNKNOWN, "NOT RECEIVED": NOT_RECEIVED}

BACK_DAYS = recon.RETURN_BACK_DAYS      # a return not back this long after it was made is not received
GRN_DAYS = 15                           # the same, once the portal says it was delivered back to us but not which day
TINY = 1.0                              # rupees: AJIO keeps 0.1 % TDS on a returned sale; that is no loss to look at


@dataclass(frozen=True)
class Layout:
    """Where a portal's RAW DATA holds what the rules need, and its money columns (heading, RAW DATA columns summed)."""
    order: str                          # the order id shown
    grn: str                            # the order id the warehouse books by
    ticket: str                         # the order id of a ticket
    sku: str
    portal_status: str
    house: str                          # whose warehouse: the column
    houses: tuple[str, ...]             # its values for the portal's own warehouse
    back_word: str                      # in the portal's return status: delivered back to us
    returned: str                       # the portal's return status
    sent: tuple[str, str]               # (heading, column) of the day it left us
    utr: str
    claim: str                          # the claim money in the payment data
    money: tuple[tuple[str, tuple[str, ...]], ...]
    awbs: tuple[str, str] | None = None     # forward, return
    came: str = ""                          # the day the portal delivered it back to us; Myntra's and AJIO's is in the SPF master


LAYOUTS = {
    "MYNTRA": Layout(
        "STORE ORDER ID", "SELLER ORDER ID", "ORDER RELEASE ID", "SELLER SKU CODE", "PORTAL ORDER STATUS", "PO TYPE", ("SJIT", "FBM"), "DELIVERED",
        "RETURN PORTAL STATUS", ("PICKED UP ON", "PICKED UP DATE"), "FWD UTR", "SPF / NOD AMT",
        (("SALE VALUE", ("SALE PRICE (FINAL AMOUNT)",)), ("CUSTOMER PAID", ("CUSTOMER PAID",)), ("COMMISSION", ("COMMISSION",)),
         ("LOGISTICS", ("FWD LOGISTICS",)), ("TCS + TDS", ("TCS + TDS",)), ("OTHER CHARGES", ("OTHER FWD CHARGES",)),
         ("SALE PAID", ("FWD SETTLED AMT",)), ("RETURN LOGISTICS", ("RETURN LOGISTICS FEE",)), ("TAKEN BACK", ("REVERSE SETTLED AMT",))),
        ("FWD AWB", "RETURN AWB")),
    "FLIPKART": Layout(
        "ORDER ID", "ORDER ID", "ORDER ID", "SKU", "PORTAL ORDER STATUS", "FULFILMENT TYPE", ("FBF",), "COMPLETED", "RETURN STATUS",
        ("DISPATCHED ON", "DISPATCHED DATE"), "NEFT ID", "PROTECTION FUND",
        (("SALE VALUE", ("SALE VALUE",)), ("MARKETPLACE FEE", ("MARKETPLACE FEE",)), ("COMMISSION (IN FEE)", ("COMMISSION",)),
         ("SHIPPING (IN FEE)", ("SHIPPING FEE",)), ("RETURN SHIPPING (IN FEE)", ("REVERSE SHIPPING FEE",)), ("TCS + TDS", ("TCS", "TDS")),
         ("TAKEN BACK", ("REFUND",))),
        ("", "RETURN AWB"), "RETURN BACK ON"),
    "AJIO": Layout(
        "CUST ORDER NO", "SELLER ORDER NO", "SELLER ORDER NO", "SELLER SKU", "PORTAL ORDER STATUS", "FULFILLMENT TYPE", (), "DELIVERED|PROCESSED|CREDIT",
        "RETURN STATUS", ("SHIPMENT DATE", "SHIPMENT DATE"), "SELLER INVOICE NO", "",
        (("SALE VALUE", ("SALE VALUE",)), ("INVOICE VALUE", ("INVOICE VALUE",)), ("SALE PAID", ("INVOICE PAID",)),
         ("TAKEN BACK", ("CREDIT NOTE DEBIT",)))),
}


def _text(raw: pl.DataFrame, name: str) -> pl.Expr:
    """A text column without outer spaces, "" when the cell is empty or the column is not there."""
    return (pl.col(name).cast(pl.Utf8).str.strip_chars().fill_null("") if name in raw.columns else pl.lit(""))


def _num(raw: pl.DataFrame, name: str) -> pl.Expr:
    return (pl.col(name).cast(pl.Float64, strict=False).fill_nan(None) if name in raw.columns else pl.lit(None, dtype=pl.Float64))


def _day(raw: pl.DataFrame, name: str) -> pl.Expr:
    return (pl.col(name).cast(pl.Datetime("us"), strict=False).dt.date() if name in raw.columns else pl.lit(None, dtype=pl.Date))


def lost_days(portal: str) -> int:
    """Days after an order went out in which its sale is paid if it was delivered at all."""
    return max(BACK_DAYS, recon.due_days(portal))


def _sum(raw: pl.DataFrame, names: tuple[str, ...]) -> pl.Expr:
    """The columns added up; null when all of them are empty."""
    cols = [_num(raw, n) for n in names]
    return pl.when(pl.any_horizontal(*(c.is_not_null() for c in cols))).then(pl.sum_horizontal(*(c.fill_null(0) for c in cols)))


# ------------------------------------------------------------------ the payment reconciliation's word on every line

def judged(portal: str, raw: pl.DataFrame, today: date, back: dict[str, str] | None, behind: list[str]) -> pl.DataFrame:
    """recon.money of every line of raw (which has _ROW) with recon.reconcile's judgement of the lines whose payment is known. The accounts
    of `behind` are judged each by itself: what is due is counted to the last payment read."""
    m = recon.money(portal, raw, back).with_columns(pl.col("KNOWN") & ~recon.left_by_owner(portal))
    account = pl.col("ACCOUNT").cast(pl.Utf8).fill_null("")
    parts = [raw.filter(~account.is_in(behind)), *(raw.filter(account == a) for a in behind)] if behind else [raw]
    lines = [recon.reconcile(portal, part, today, back).lines for part in parts if part.height]
    cols = ["_ROW", "SHOULD GET", "DIFFERENCE", "ESTIMATED", "PROBLEM", "CLAIM AMOUNT", "LAST DATE", "CLAIM WINDOW"]
    return m.join(pl.concat([x.select(cols) for x in lines]), on="_ROW", how="left", maintain_order="left")


# ------------------------------------------------------------------ the pieces the warehouse booked in

def booked(lines: pl.DataFrame, register: Register | None) -> pl.DataFrame:
    """_ROW -> BOOKED, the GRN day of the line's piece. A piece answers one line, the one of its AWB; without it the returned lines of
    its order and SKU come first, then the cancelled, then the ones the portal calls delivered or on their way. lines: _ROW, _S
    (scenario), _O (order), _P / _F (the portal's and our own SKU), _Q, _A / _R (AWBs), _CAME (the day the portal delivered it back)."""
    rows: list[int] = []
    returns: list[Return] = []
    if register is not None:
        known = lines.filter(pl.col("_O").map_elements(lambda o: order_key(o) in register.by_order, return_dtype=pl.Boolean)
                             | pl.col("_A").is_in(list(register.by_awb)) | pl.col("_R").is_in(list(register.by_awb)))
        for r in known.iter_rows(named=True):
            rows.append(r["_ROW"])
            returns.append(Return("", order=r["_O"], sku=r["_P"], ours=r["_F"], qty=int(r["_Q"]), forward_awb=r["_A"], return_awb=r["_R"],
                                  kind=r["_S"], delivered=r["_CAME"]))
    first = {RTO: 0, RETURN: 0, CANCELLED: 1}
    got = assign(returns, register, lambda r: first.get(r.kind, 2)) if register is not None else []
    out = [(row, r.booked) for row, r, (n, _) in zip(rows, returns, got, strict=True) if n]
    return pl.DataFrame(out, schema={"_ROW": pl.UInt32, "BOOKED": pl.Date}, orient="row").with_columns(pl.lit(True).alias("GRN"))


def words(looked: dict[tuple[str, str], dict[str, str]], lines: list[tuple[str, str, str]]) -> list[str | None]:
    """The word on each line (order, SKU, return AWB): the one of its own AWB. A word whose AWB is another line's of the same order and
    SKU (a replacement) is that line's only; any other holds for the order and SKU."""
    awbs: dict[tuple[str, str], set[str]] = {}
    for order, sku, awb in lines:
        if (order, sku) in looked:
            awbs.setdefault((order, sku), set()).add(awb)
    out = []
    for order, sku, awb in lines:
        said = looked.get((order, sku), {})
        out.append(said[awb] if awb and awb in said else next((v for a, v in said.items() if not a or a not in awbs[order, sku]), None))
    return out


def doubtful(d: pl.DataFrame, register: Register | None, portal: str) -> pl.DataFrame:
    """_ROW of the returns not booked in that a piece with no order id and no AWB, or one of the order under another SKU, could be, the
    oldest first: nobody knows of them. The ones OMSGuru received take their pieces first. One with a ticket is left out: its claim is
    at the portal; so is one the return reconciliation calls missing."""
    if register is None:
        return pl.DataFrame(schema={"_ROW": pl.UInt32})
    day = pl.coalesce("_CAME", "EVENT DATE")
    lines = (d.filter(pl.col("SCENARIO").is_in([RTO, RETURN]) & pl.col("GRN").is_null() & ~pl.col("_HOUSE") & day.is_not_null() & ~pl.col("_TICKET")
                       & pl.col("_LOOKED").ne_missing(NOT_RECEIVED))
              .select("_ROW", "_P", "_F", "_O", day.alias("DAY"), "HOME").sort(["HOME", "DAY", "_ROW"], descending=[True, False, False]))
    found = [(row, home) for row, sku, ours, order, on, home in lines.iter_rows() if register.could_be([sku, ours], on, order, "Flipkart" if portal == "FLIPKART" else portal)]
    return pl.DataFrame([(row,) for row, home in found if not home], schema={"_ROW": pl.UInt32}, orient="row")


# ------------------------------------------------------------------ one row per order line

def build(portal: str, raw: pl.DataFrame, today: date, *, masters: pl.DataFrame | None = None, register: Register | None = None,
          first_grn: date | None = None, tickets: pl.DataFrame | None = None, costs: dict[str, float] | None = None,
          behind: list[str] | None = None, stale: bool = False, looked: dict[tuple[str, str], dict[str, str]] | None = None) -> pl.DataFrame:
    """The full frame of a portal's order lines. behind: the accounts whose data ends at their saved months; stale: all of it does. looked:
    the return reconciliation's word on an open return by (order, SKU), then its return AWB: True = OMSGuru has it, False = to check."""
    at = LAYOUTS[portal]
    raw = raw.with_row_index("_ROW")
    back = dict(masters.select("KEY", "BACK").iter_rows()) if masters is not None else None
    d = judged(portal, raw, today, back, behind or [])
    key = _text(raw, "ORDER LINE ID") if portal == "MYNTRA" else _text(raw, "CUST ORDER NO") + "|" + _text(raw, "SELLER SKU")
    fwd, rev = at.awbs or ("", "")
    if portal == "AJIO":                    # its shipment date is the day the label was made, so the payment reconciliation cannot tell
        d = d.join(raw.select("_ROW", ajio.not_picked_up(raw).alias("_HERE")), on="_ROW", how="left", maintain_order="left").with_columns(
            ((pl.col("STATUS") == recon.TRANSIT) & pl.col("_HERE")).alias("NOT DISPATCHED")).drop("_HERE")
    more = raw.select(
        "_ROW", key.alias("KEY"), _text(raw, at.order).alias("ORDER"), _text(raw, at.grn).alias("_O"), _text(raw, at.ticket).alias("_T"),
        _text(raw, at.sku).alias("_P"), _text(raw, "FINAL SKU").alias("_F"), _text(raw, "FINAL MY SKU").alias("OUR SKU"),
        _text(raw, "BRAND").alias("BRAND"), _text(raw, "ACCOUNT").alias("_ACCOUNT"), _text(raw, fwd).str.to_uppercase().alias("_A"), _text(raw, rev).str.to_uppercase().alias("_R"),
        _text(raw, at.portal_status).alias("PORTAL STATUS"), _text(raw, at.house).alias("SHIPPED FROM"),
        _text(raw, at.house).str.to_uppercase().is_in(list(at.houses)).alias("_HOUSE"),
        _text(raw, at.returned).str.to_uppercase().str.contains(at.back_word).alias("_SAID"),
        (_text(raw, "RETURN COMPLETION").str.to_uppercase() == "LOST").alias("_LOST"),
        (_text(raw, "NEVER LEFT") == "true").alias("_NEVER"),               # Myntra's returns report has an RTO of a packed one too
        _text(raw, "REASON").alias("REASON"), _day(raw, at.came).alias("_CAME"), _day(raw, at.sent[1]).alias("SENT"), _day(raw, "CANCELLED DATE").alias("_CANCELLED"),
        _day(raw, "LAST SCAN").alias("LAST SCAN"), (_text(raw, "NOT SENT") == "true").alias("_NOT_SENT"), _text(raw, "COURIER SAYS").alias("COURIER SAYS"),
        _text(raw, at.utr).alias("UTR"), _text(raw, "PAYMENT STATUS").alias("_PAID"), _num(raw, "NET SETTLEMENT").alias("NET"),
        _num(raw, at.claim).fill_null(0).alias("CLAIM MONEY"), pnl.unit_cost(raw, costs or {}).alias("UNIT COST"),
        *(_sum(raw, cols).alias(f"M.{name}") for name, cols in at.money))
    d = d.join(more, on="_ROW", how="left", maintain_order="left").with_columns(
        pl.col("KEY").replace_strict(back or {}, default="", return_dtype=pl.Utf8).alias("_WORD"))
    if masters is not None:
        # the master knows better than the portal's status text whether a return of its is back
        d = d.join(masters.select("KEY", "CAME", pl.lit(True).alias("_LISTED")), on="KEY", how="left", maintain_order="left").with_columns(
            pl.coalesce("CAME", "_CAME").alias("_CAME"), pl.col("_SAID") & pl.col("_LISTED").is_null())
    picked = pl.col("SENT").is_not_null() & (portal == "MYNTRA")            # AJIO's shipment date is no proof (see above)
    # Myntra's status can stay at Packed after the pickup too, and at Shipped though no courier got it: the courier's word comes first
    d = d.with_columns((pl.col("NOT DISPATCHED") & ~picked & pl.col("LAST SCAN").is_null()) | (pl.col("_NOT_SENT") & (pl.col("STATUS") == recon.TRANSIT)))
    d = d.with_columns(pl.when("_NEVER").then(pl.lit(CANCELLED)).when((pl.col("STATUS") == recon.CANCELLED) & picked).then(pl.lit(RTO))
                         .otherwise(pl.col("STATUS").replace_strict(OF_STATUS, default=TRANSIT)).alias("SCENARIO"))
    d = d.with_columns(pl.coalesce("EVENT DATE", pl.when(pl.col("SCENARIO").is_in([RTO, CANCELLED])).then("_CANCELLED")).alias("EVENT DATE"))
    grn = booked(d.select("_ROW", pl.col("SCENARIO").alias("_S"), "_O", "_P", "_F", pl.col("QTY").alias("_Q"), "_CAME",
                          *(pl.col(c).map_elements(clean_awb, return_dtype=pl.Utf8).alias(c) for c in ("_A", "_R"))), register)
    # OMSGuru's word (in BACK) counts for a return only: it also calls orders received back that the portal paid as delivered and
    # the warehouse never booked in
    ours = pl.col("GRN").fill_null(False) | (pl.col("_WORD") == "Return Received").fill_null(False)
    d = d.join(grn, on="_ROW", how="left", maintain_order="left").with_columns(
        (ours | (pl.col("SCENARIO").is_in([RTO, RETURN]) & pl.col("BACK").fill_null(False))).alias("HOME"))
    # an RTO of AJIO's the courier never took from us, by the SPF master's pickup scans: it never left, so it is no RTO and no loss. One AJIO
    # paid for is another matter: the piece may be with the customer
    d = d.with_columns(pl.when((portal == "AJIO") & (pl.col("SCENARIO") == RTO) & (pl.col("_WORD") == "Not Picked Up") & ~pl.col("HOME") & ~kept_sale())
                         .then(pl.lit(CANCELLED)).otherwise("SCENARIO").alias("SCENARIO"))
    if looked:
        # by the portal's own order id, as that report writes it, else by the seller's (_O, the one of the GRN lines): Myntra EXIM's rows
        # carry that one (29 Dec 2026)
        said = [own or sellers for own, sellers in zip(*(words(looked, [(order_key(o), s.upper(), r) for o, s, r in d.select(i, "_P", "_R").iter_rows()])
                                                         for i in ("ORDER", "_O")), strict=True)]
        # the reconciliation's NOT RECEIVED is more than OMSGuru's word that it came (29 Dec 2026)
        d = d.with_columns(pl.Series("_LOOKED", said, dtype=pl.Utf8)).with_columns(
            (ours | (pl.col("HOME") & pl.col("_LOOKED").ne_missing(NOT_RECEIVED))
             | (pl.col("SCENARIO").is_in([RTO, RETURN]) & pl.col("_LOOKED").eq_missing(RECEIVED))).alias("HOME"))
    else:
        d = d.with_columns(pl.lit(None, dtype=pl.Utf8).alias("_LOOKED"))
    # only by today's word of the portal: in older data such an order may have been delivered and returned since
    now = pl.lit(not stale) & (~pl.col("_ACCOUNT").is_in(behind or []) if behind else pl.lit(True))
    d = d.with_columns(pl.when((pl.col("SCENARIO") == TRANSIT) & pl.col("HOME") & now).then(pl.lit(RTO)).otherwise("SCENARIO").alias("SCENARIO"))
    read = pl.min_horizontal(pl.lit(today), pl.col("PAY DATE").max().over("_ACCOUNT"))
    old = (read - pl.coalesce("SENT", "ORDER DATE")).dt.total_days() > lost_days(portal)
    still = (read - pl.col("LAST SCAN")).dt.total_days() <= lost_days(portal)
    way = (pl.col("SCENARIO") == TRANSIT) & pl.col("KNOWN")
    d = d.with_columns((way & old).fill_null(False).alias("_OLD"),
                       (way & (old & ~still.fill_null(False) | (pl.col("COURIER SAYS") == couriers.LOST))).fill_null(False).alias("_LATE")).with_columns(
        pl.when(pl.col("_LATE") & pl.col("NOT DISPATCHED") & ~pl.col("HOME")).then(pl.lit(CANCELLED))
          .when(pl.col("_OLD") & pl.col("PORTAL STATUS").str.to_uppercase().str.contains(RTO)).then(pl.lit(RTO))     # no line in its returns report
          .otherwise("SCENARIO").alias("SCENARIO"))
    asked = masters.filter(pl.col("TICKET").fill_null("") != "")["KEY"].implode() if masters is not None else pl.lit([], dtype=pl.List(pl.Utf8))
    d = d.with_columns(pl.col("KEY").is_in(asked).fill_null(False).alias("_TICKET"))
    d = d.join(doubtful(d, register, portal).with_columns(pl.lit(True).alias("_DOUBT")), on="_ROW", how="left", maintain_order="left")
    d = d.with_columns(our_status(today, first_grn, register).alias("OUR STATUS")).with_columns(payment_status().alias("PAYMENT STATUS"))
    d = with_tickets(d, portal, masters, tickets)
    return with_profit(with_claims(d, portal, today))


def our_status(today: date, first_grn: date | None, register: Register | None) -> pl.Expr:
    s, event, came = pl.col("SCENARIO"), pl.col("EVENT DATE"), pl.col("_CAME")
    word = pl.when(s == RTO).then(pl.lit("RTO ")).otherwise(pl.lit("RETURN "))
    # who would know: the SPF master (BACK is False), else the GRN lines, for a piece that came back since their first day, unless
    # too many pieces of those days have no id
    day = pl.coalesce(came, event)
    grn = pl.lit(False)
    if register is not None:
        unsure = day.map_elements(register.unsure, return_dtype=pl.Boolean, strategy="thread_local").fill_null(True)
        grn = (day >= pl.lit(first_grn, dtype=pl.Date)).fill_null(False) & ~unsure
    known = (((pl.col("BACK") == False).fill_null(False) | grn) & ~pl.col("_DOUBT").fill_null(False) & pl.col("_LOOKED").ne_missing(UNKNOWN)  # noqa: E712
             | pl.col("_LOOKED").eq_missing(NOT_RECEIVED))
    age = (pl.lit(today) - pl.coalesce(came, event)).dt.total_days()
    wait = pl.when(came.is_not_null()).then(grace_days()).when(pl.col("_SAID")).then(GRN_DAYS).otherwise(BACK_DAYS)
    moving = (age <= wait).fill_null(False) & ~pl.col("_LOST")
    home = (pl.when(pl.col("HOME")).then(pl.lit(RECEIVED)).when((pl.col("_WORD") == "Not Picked Up") | (pl.col("KEPT") & ~moving)).then(pl.lit(NOT_PICKED)).when(pl.col("_HOUSE")).then(pl.lit(AT_PORTAL)).when(pl.col("_LOST")).then(pl.lit(NOT_RECEIVED))
              .when(moving).then(pl.lit(ON_THE_WAY)).when(known).then(pl.lit(NOT_RECEIVED)).otherwise(pl.lit(UNKNOWN)))
    return (pl.when(s.is_in([RTO, RETURN])).then(word + home)
              .when(s == CANCELLED).then(pl.when(pl.col("HOME")).then(pl.lit("CANCEL " + RECEIVED)).otherwise(pl.lit(NOT_LEFT)))
              .when(pl.col("HOME")).then(pl.lit(BACK_TOO))
              .when(s == TRANSIT).then(pl.when(pl.col("NOT DISPATCHED") & pl.col("_HOUSE")).then(pl.lit(AT_PORTAL))
                                         .when(pl.col("NOT DISPATCHED")).then(pl.lit(WAITING)).when(pl.col("_LATE")).then(pl.lit(LOST)).otherwise(pl.lit(OUT)))
              .otherwise(pl.lit(DELIVERED)))


def unseen(d: pl.DataFrame) -> list[str]:
    """The orders called LOST WITH COURIER of which the courier has no record (any more): only the portal's silence says so."""
    return d.filter((pl.col("OUR STATUS") == LOST) & pl.col("COURIER SAYS").is_in(["", couriers.UNKNOWN, couriers.ABSENT]))["ORDER"].unique().sort().to_list()


def unread(portal: str, d: pl.DataFrame) -> str:
    """What NOTES says of the orders whose payment is not known ("" when there is none): how many, of which days, and a payout the owner said to leave."""
    x = d.filter(pl.col("PAYMENT STATUS") == UNKNOWN)
    if not x.height:
        return ""
    left = [f"{account}'s payout for the orders delivered {a:%d %b} to {b:%d %b %Y} is missing from its payment report, and the owner said to leave it."
            for (p, account), (a, b) in recon.LEFT_BY_OWNER.items() if p == portal
            and x.filter((pl.col("ACCOUNT") == account) & pl.col("DELIVERED DATE").cast(pl.Date).is_between(a, b)).height]
    return " ".join([f"{x['QTY'].sum():,.0f} pieces ordered {x['ORDER DATE'].min():%d %b %Y} to {x['ORDER DATE'].max():%d %b %Y}: no file of ours says what was paid for them, "
                     "so they have no profit or loss.", *left])


def kept_sale() -> pl.Expr:
    """The portal paid the sale and has not taken it back."""
    return (pl.col("SALE PAID") & (pl.col("RECEIVED") > recon.TOLERANCE) & (pl.col("TAKEN BACK") >= -recon.TOLERANCE)).fill_null(False)


def payment_status() -> pl.Expr:
    s, got, problem = pl.col("SCENARIO"), pl.col("RECEIVED"), pl.col("PROBLEM").fill_null("")
    ret, kept = s.is_in([RTO, RETURN]), pl.col("OUR STATUS").str.ends_with(NOT_PICKED)
    return (pl.when(~pl.col("KNOWN")).then(pl.when(pl.col("NET").is_not_null()).then(pl.lit(BY_FILE)).otherwise(pl.lit(UNKNOWN)))
              .when(problem.str.starts_with("Charged")).then(pl.lit(EXTRA_CHARGE))
              .when(ret & (got > recon.TOLERANCE) & (pl.col("TAKEN BACK") >= -recon.TOLERANCE) & ~pl.col("COVERED"))
              .then(pl.when(kept).then(pl.lit(PAID)).otherwise(pl.lit(STILL_PAID)))
              .when(ret | (s == CANCELLED) | ((pl.col("OUR STATUS") == LOST) & ~kept_sale())).then(pl.lit(NO_MONEY))
              .when(problem == "Payment taken back").then(pl.lit(TAKEN))
              .when(problem == "Short paid").then(pl.lit(SHORT))
              .when(got.is_not_null()).then(pl.lit(PAID))
              .when(problem.is_in([recon.NOT_PAID, recon.PAYOUT_MISSING])).then(pl.lit(UNPAID))
              .otherwise(pl.lit(NOT_DUE)))


# ------------------------------------------------------------------ the claim and its ticket

def with_tickets(d: pl.DataFrame, portal: str, masters: pl.DataFrame | None, tickets: pl.DataFrame | None) -> pl.DataFrame:
    """TICKET, TICKET STATUS, RAISED: the SPF master's of the line, else the order's in TICKET MASTER, for a line that came back, is lost or has a
    payment problem (a ticket of an order is no word on its other lines)."""
    empty = {"M.TICKET": pl.Utf8, "M.STATUS": pl.Utf8, "OPENS": pl.Date, "LAST": pl.Date}
    if masters is not None:
        m = masters.select("KEY", pl.col("TICKET").alias("M.TICKET"), pl.col("TICKET STATUS").alias("M.STATUS"), "OPENS", "LAST")
        d = d.join(m, on="KEY", how="left", maintain_order="left")
    else:
        d = d.with_columns(*(pl.lit(None, dtype=t).alias(c) for c, t in empty.items()))
    if tickets is not None:
        t = tickets.select(pl.col("ORDER").alias("_T"), pl.col("TICKET").alias("T.TICKET"), pl.col("TICKET STATUS").alias("T.STATUS"),
                           pl.col("RAISED").alias("T.RAISED"))
        by_id = tickets.select(pl.col("TICKET").alias("M.TICKET"), pl.col("RAISED").alias("I.RAISED")).unique("M.TICKET", keep="first")
        d = (d.join(t.unique("_T", keep="first"), on="_T", how="left", maintain_order="left")
              .join(by_id, on="M.TICKET", how="left", maintain_order="left"))
    else:
        d = d.with_columns(*(pl.lit(None, dtype=pl.Date if c.endswith("RAISED") else pl.Utf8).alias(c)
                             for c in ("T.TICKET", "T.STATUS", "T.RAISED", "I.RAISED")))
    own = pl.col("M.TICKET").fill_null("") != ""
    came_back = pl.col("SCENARIO").is_in([RTO, RETURN]) | (pl.col("STATUS") == recon.RTO)      # the portal's RTO that never left has one too
    order = ~own & (came_back | (pl.col("OUR STATUS") == LOST) | pl.col("PROBLEM").is_not_null())
    pick = lambda a, b: pl.when(own).then(a).when(order).then(b)  # noqa: E731
    ticket = pick(pl.col("M.TICKET"), pl.col("T.TICKET")).fill_null("")
    return d.with_columns(ticket.alias("TICKET ID"),
                          pl.when((ticket == "") & (pl.col("M.STATUS") == NO_TICKET)).then(pl.lit(NO_TICKET))
                            .otherwise(pick(pl.col("M.STATUS"), pl.col("T.STATUS")).fill_null("")).alias("TICKET STATUS"),
                          pick(pl.col("I.RAISED"), pl.col("T.RAISED")).alias("TICKET DATE"))


def is_lost(column: str) -> pl.Expr:
    """A piece we have not got and the portal did not deliver, by OUR STATUS or CLAIM FOR."""
    return pl.col(column).str.ends_with(NOT_RECEIVED) | (pl.col(column) == LOST)


def with_claims(d: pl.DataFrame, portal: str, today: date) -> pl.DataFrame:
    """CLAIM FOR, its amount, last day and window, and what became of it. A payment claim is the reconciliation's; a return not received is
    claimed within the SPF bot's days (Myntra, AJIO), or the claim days after the settlement that took the money back (Flipkart). AJIO
    has no last day we know of for a payment claim, or for a return it delivered back.
    A lost piece the portal also charged too much for has two claims. The line shows the lost piece's until that one has come to its end,
    then the payment claim, still to be raised. TICKET CLAIM: what became of the claim the ticket is for."""
    lost = is_lost("OUR STATUS") & ~((pl.col("OUR STATUS") == LOST) & kept_sale())      # one that is paid all the same is no loss
    money = pl.col("CLAIM AMOUNT").is_not_null()
    charged = (money & pl.col("PROBLEM").str.starts_with("Charged")).fill_null(False)
    window = recon.claim_days(portal)
    settled = pl.when(pl.col("TAKEN BACK") < -recon.TOLERANCE).then(pl.col("PAY DATE") + pl.duration(days=window or 0)).cast(pl.Date)
    last = pl.col("LAST") if portal in ("MYNTRA", "AJIO") else settled if window else pl.lit(None, dtype=pl.Date)
    day = pl.lit(today)
    d = d.with_columns(
        (lost & charged & pl.col("CLAIM WINDOW").ne_missing(recon.OVER)).alias("_BOTH"),
        pl.col("CLAIM AMOUNT").alias("_EXTRA"),
        pl.when(lost).then("OUR STATUS").when(money).then(pl.col("PROBLEM").str.to_uppercase()).otherwise(pl.lit("")).alias("CLAIM FOR"),
        # a lost piece: what the portal took back for it, else nothing is known to be owed yet
        pl.when(lost).then(pl.when(pl.col("TAKEN BACK") < -recon.TOLERANCE).then(-pl.col("TAKEN BACK") - pl.when(charged).then("CLAIM AMOUNT").otherwise(0))).when(money).then("CLAIM AMOUNT").alias("CLAIM AMOUNT"),
        pl.when(lost).then(last).when(money).then("LAST DATE").alias("CLAIM LAST DATE"),
        pl.when(lost & pl.lit(portal != "FLIPKART")).then("OPENS").alias("_OPENS"))
    state = pl.col("TICKET STATUS").replace_strict(TICKET_STATE, default=IN_REVIEW, return_dtype=pl.Utf8)
    wanted = pl.col("CLAIM FOR") != ""
    d = d.with_columns(
        pl.when(~wanted | (pl.lit(window is None) & pl.col("_OPENS").is_null())).then(pl.lit(""))
          .when(pl.col("CLAIM LAST DATE").is_null() & pl.lit(window is not None)).then(pl.lit(NO_DATE))
          .when(pl.col("CLAIM LAST DATE") < day).then(pl.lit(OVER))
          .when(pl.col("_OPENS") > day).then(pl.lit(SOON)).otherwise(pl.lit(OPEN)).alias("CLAIM WINDOW"))
    paid = pl.col("CLAIM MONEY") > recon.TOLERANCE
    d = d.with_columns(
        pl.when(paid).then(pl.lit(CLAIM_PAID)).when(pl.col("TICKET ID") != "").then(state)
          .when(~wanted).then(pl.lit("")).when(pl.col("TICKET STATUS") == NO_TICKET).then(pl.lit(REFUSED)).when(pl.col("CLAIM WINDOW") == OVER).then(pl.lit(TOO_LATE)).otherwise(pl.lit(NOT_RAISED)).alias("TICKET CLAIM"),
        pl.when(paid).then("CLAIM MONEY").alias("CLAIM PAID"))
    second = pl.col("_BOTH") & pl.col("TICKET CLAIM").is_in([CLAIM_PAID, REJECTED, CLOSED, TOO_LATE, REFUSED])
    return d.with_columns(
        pl.when(second).then(pl.col("PROBLEM").str.to_uppercase()).otherwise("CLAIM FOR").alias("CLAIM FOR"),
        pl.when(second).then("_EXTRA").otherwise("CLAIM AMOUNT").alias("CLAIM AMOUNT"),
        pl.when(second).then("LAST DATE").otherwise("CLAIM LAST DATE").alias("CLAIM LAST DATE"),
        pl.when(second).then(pl.lit("" if window is None else OPEN)).otherwise("CLAIM WINDOW").alias("CLAIM WINDOW"),
        pl.when(second).then(pl.lit(NOT_RAISED)).otherwise("TICKET CLAIM").alias("CLAIM STATUS"))


# ------------------------------------------------------------------ profit or loss

def with_profit(d: pl.DataFrame) -> pl.DataFrame:
    s, ours, pay = pl.col("SCENARIO"), pl.col("OUR STATUS"), pl.col("PAYMENT STATUS")
    gone = (s == DELIVERED) & (ours != BACK_TOO) | is_lost("OUR STATUS") | ours.str.ends_with(NOT_PICKED)
    cost = pl.when(gone).then(pl.col("UNIT COST") * pl.col("QTY")).when(s != TRANSIT).then(pl.lit(0.0))
    open_ = ((s == TRANSIT) & (ours != LOST) | ours.str.ends_with(ON_THE_WAY) | pay.is_in([UNPAID, NOT_DUE, STILL_PAID])
             | ((s == DELIVERED) & (ours == BACK_TOO)))
    net = pl.col("NET").fill_null(0)
    d = d.with_columns(pl.when(~open_).then(cost).alias("PRODUCT COST"), open_.alias("_OPEN"), gone.alias("_GONE"))
    d = d.with_columns(pl.when(~pl.col("_OPEN") & (pay != UNKNOWN)).then(net - pl.col("PRODUCT COST")).round(2).alias("PROFIT / LOSS"))
    pl_ = pl.col("PROFIT / LOSS")
    return d.with_columns(pl.when(pl.col("_OPEN")).then(pl.lit(PENDING)).when(pay == UNKNOWN).then(pl.lit(UNKNOWN))
                            .when(pl.col("PRODUCT COST").is_null()).then(pl.lit(NO_COST))
                            .when(pl_ > TINY).then(pl.lit(PROFIT)).when(pl_ < -TINY).then(pl.lit(LOSS)).otherwise(pl.lit(NIL)).alias("RESULT"))


# ------------------------------------------------------------------ the sheets

def year_of(day: date) -> int:
    """The financial year (April to March) by the year it starts in."""
    return day.year if day.month > 3 else day.year - 1


def year_name(year: int) -> str:
    return f"{year}-{(year + 1) % 100:02d}"


def orders(portal: str, d: pl.DataFrame) -> pl.DataFrame:
    """The ORDERS sheet: only what the owner reads an order by (25 Dec 2026: no column that is of no use). What happened to it, our
    status, the payment, the amounts down to the profit, and the claim; the dates, fees and ids behind them are in the business report's
    RAW DATA. A column the portal has nothing for is not there: Flipkart's tickets, AJIO's last claim date and claim money."""
    text = lambda c: pl.when(pl.col(c) != "").then(pl.col(c))  # noqa: E731 - an empty cell, not ""
    claimed = [pl.when(pl.col("CLAIM MONEY") != 0).then("CLAIM MONEY").round(2).alias("CLAIM RECEIVED")] if LAYOUTS[portal].claim else []
    out = d.sort(["ORDER DATE", "ORDER", "_ROW"], nulls_last=True).select(
        "ORDER DATE", *(["ACCOUNT"] if portal == "MYNTRA" else []), text("ORDER").alias("ORDER ID"), text("_P").alias("SKU"), "QTY",
        "SCENARIO", "OUR STATUS", "PAYMENT STATUS", pl.col("PAY DATE").alias("PAID ON"),
        pl.col("M.SALE VALUE").round(2).alias("SALE VALUE"), pl.col("NET").round(2).alias("NET RECEIVED"), pl.col("PRODUCT COST").round(2), "PROFIT / LOSS",
        text("CLAIM FOR"), pl.col("CLAIM AMOUNT").round(2), *(["CLAIM LAST DATE"] if recon.claim_days(portal) is not None else []),
        *([] if portal == "FLIPKART" else [text("TICKET ID"), text("TICKET STATUS")]),
        pl.when(to_claim()).then(pl.lit(CLAIM_NOW)).when(pl.col("CLAIM STATUS") == NOT_RAISED).then(pl.concat_str(pl.lit("NOT RAISED, "), "CLAIM WINDOW"))
          .otherwise(text("CLAIM STATUS")).alias("CLAIM STATUS"), *claimed)
    return out.with_columns(cs.float() + 0.0)           # no "-0" in a cell


def _pieces(where: pl.Expr) -> pl.Expr:
    return pl.col("QTY").filter(where).sum()


def _money(name: str, where: pl.Expr | None = None) -> pl.Expr:
    e = pl.col(name) if where is None else pl.col(name).filter(where)
    return e.sum()


def to_claim() -> pl.Expr:
    """A claim not raised whose window is open; AJIO's payment claims have none we know of."""
    return (pl.col("CLAIM STATUS") == NOT_RAISED) & pl.col("CLAIM WINDOW").is_in([OPEN, ""])


def particulars(portal: str) -> list[tuple[str, str, pl.Expr]]:
    """(section, particular, figure) of the SUMMARY, in order. Pieces, but for the tickets (order lines) and rupees."""
    s, ours, pay, claim, result = (pl.col(c) for c in ("SCENARIO", "OUR STATUS", "PAYMENT STATUS", "CLAIM STATUS", "RESULT"))
    out = [("ORDERS", "TOTAL ORDERS", pl.col("QTY").sum()), *(("ORDERS", x, _pieces(s == x)) for x in SCENARIOS)]
    out += [("OUR STATUS", x, _pieces(ours == x)) for x in
            ("CANCEL " + RECEIVED, *(f"{kind} {x}" for kind in ("RTO", "RETURN") for x in (RECEIVED, NOT_RECEIVED, ON_THE_WAY, NOT_PICKED, AT_PORTAL, UNKNOWN)),
             BACK_TOO, WAITING, AT_PORTAL, OUT, LOST)]
    # the pieces not received once more, by where they stand: only the first ones are on the Not received page, by return_recon (owner's 186 and 118)
    missing = s.is_in([RTO, RETURN]) & ours.str.ends_with(NOT_RECEIVED)
    came = (pl.col("_CAME").is_not_null() | pl.col("_SAID").fill_null(False)) & ~pl.col("_LOST").fill_null(False)
    out += [("OUR STATUS", MISSING_HERE, _pieces(missing & came)), ("OUR STATUS", MISSING_AWAY, _pieces(missing & ~came))]
    out += [("PAYMENT", f"DELIVERED: {x}", _pieces((s == DELIVERED) & (pay == x))) for x in
            (PAID, UNPAID, SHORT, TAKEN, NOT_DUE, BY_FILE, UNKNOWN)]
    out += [("PAYMENT", f"RETURNED: {x}", _pieces(s.is_in([RTO, RETURN]) & (pay == x))) for x in (EXTRA_CHARGE, STILL_PAID)]
    out += [("AMOUNT", "SALE VALUE, ALL ORDERS", _money("M.SALE VALUE")), ("AMOUNT", "SALE VALUE, DELIVERED", _money("M.SALE VALUE", s == DELIVERED)),
            ("AMOUNT", "DELIVERED, SALE VALUE NOT KNOWN YET (PIECES)", _pieces((s == DELIVERED) & pl.col("M.SALE VALUE").is_null())),
            ("AMOUNT", "NET RECEIVED FROM PORTAL", _money("NET")),
            *([("AMOUNT", "INVOICED BY AJIO, NOT PAID YET", _money("TO COME"))] if portal == "AJIO" else []),
            ("AMOUNT", "UNPAID, SHOULD GET", _money("SHOULD GET", (s == DELIVERED) & (pay == UNPAID)))]
    lost = is_lost("CLAIM FOR")                             # the payment claims are the ones of the daily claim list
    for name, of in (("PAYMENT", to_claim() & ~lost), (NOT_RECEIVED, to_claim() & lost)):
        out += [("CLAIMS", f"TO CLAIM NOW: {name} (PIECES)", _pieces(of)), ("CLAIMS", f"TO CLAIM NOW: {name} (KNOWN AMOUNT)", _money("CLAIM AMOUNT", of))]
    dated = recon.claim_days(portal) is not None
    out += [("CLAIMS", f"NOT RAISED: {x} (PIECES)", _pieces((claim == NOT_RAISED) & (pl.col("CLAIM WINDOW") == x))) for x in ((SOON, NO_DATE) if dated else (SOON,))]
    out += [("CLAIMS", "TOO LATE TO CLAIM (PIECES)", _pieces(claim == TOO_LATE)), ("CLAIMS", "TOO LATE TO CLAIM (KNOWN AMOUNT)", _money("CLAIM AMOUNT", claim == TOO_LATE))]
    out += [("CLAIMS", f"{REFUSED} (PIECES)", _pieces(claim == REFUSED))]
    if portal != "FLIPKART":                                # Flipkart's tickets are in no source of ours
        out += [("CLAIMS", "TICKETS RAISED", (pl.col("TICKET ID") != "").sum()),
                *(("CLAIMS", f"TICKETS: {x}", ((pl.col("TICKET ID") != "") & (pl.col("TICKET CLAIM") == x)).sum()) for x in (CLAIM_PAID, ACCEPTED, IN_REVIEW, REJECTED, CLOSED))]
    if portal != "AJIO":                                    # AJIO's ledger does not say which payment is a claim's
        out += [("CLAIMS", "CLAIM MONEY RECEIVED", _money("CLAIM MONEY"))]
    out += [("PROFIT / LOSS", f"PIECES: {x}", _pieces(result == x)) for x in (PROFIT, LOSS, NIL, PENDING, NO_COST, UNKNOWN)]
    final = result.is_in([PROFIT, LOSS, NIL])
    out += [("PROFIT / LOSS", "NET RECEIVED, FINAL ORDERS", _money("NET", final)), ("PROFIT / LOSS", "PRODUCT COST, FINAL ORDERS", _money("PRODUCT COST", final)),
            ("PROFIT / LOSS", "TOTAL PROFIT", _money("PROFIT / LOSS", final & (pl.col("PROFIT / LOSS") > 0))),    # with the paise of NIL: the two add up to the net
            ("PROFIT / LOSS", "TOTAL LOSS", _money("PROFIT / LOSS", final & (pl.col("PROFIT / LOSS") < 0))),
            ("PROFIT / LOSS", "NET PROFIT / LOSS", _money("PROFIT / LOSS", final))]
    return out


def is_money(section: str, name: str) -> bool:
    """A figure of the summary in rupees; the others are pieces (tickets: order lines)."""
    return (section in ("AMOUNT", "PROFIT / LOSS") and "PIECES" not in name) or "AMOUNT" in name or name == "CLAIM MONEY RECEIVED"


def summary(portal: str, d: pl.DataFrame) -> pl.DataFrame:
    """The SUMMARY sheet: a row per figure, a column per order month and the year's total. A particular that is 0 all year is left out,
    but for the scenarios, the money and what is received, not received, paid and unpaid."""
    items = particulars(portal)
    keep = {"TOTAL ORDERS", *SCENARIOS, "CANCEL RECEIVED", "RTO RECEIVED", "RTO NOT RECEIVED", "RETURN RECEIVED", "RETURN NOT RECEIVED",
            f"DELIVERED: {PAID}", f"DELIVERED: {UNPAID}"}
    figures = [e.cast(pl.Float64).fill_null(0).round(2).alias(str(i)) for i, (_, _, e) in enumerate(items)]
    month = d.group_by("ORDER MONTH").agg(figures).filter(pl.col("ORDER MONTH").is_not_null()).sort("ORDER MONTH")
    total = d.select(figures).row(0)
    heads = [f"{m:%b-%y}".upper() for m in month["ORDER MONTH"]]
    rows = []
    for i, (section, name, _) in enumerate(items):
        values = month[str(i)].to_list()
        if total[i] or any(values) or name in keep or section == "AMOUNT" or name.startswith(("TOTAL", "NET", "PRODUCT", "TO CLAIM")):
            rows.append((section, name, *values, total[i]))
    return pl.DataFrame(rows, schema={"SECTION": pl.Utf8, "PARTICULAR": pl.Utf8, **{h: pl.Float64 for h in heads}, "TOTAL": pl.Float64}, orient="row")
