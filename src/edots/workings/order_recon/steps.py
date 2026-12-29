"""Order reconciliation: where each parcel stands on its way, and which ones are stuck between two steps.

The way: portal -> OMSGuru -> ERP packing -> packing video -> courier pickup -> delivery or return.
Every parcel (channel, order id, AWB) gets exactly one STATE: a step it is stuck at, or Finished, Cancelled, On time (its next
step is not late yet), Late, still moving (the courier scanned it in the last days) or Not judged (a source that would tell is missing:
never guessed). The channel table adds up to its parcels.

`judge` reads our own and the portals' records. They run behind, so what looks stuck there is only a question for the courier:
couriers.settle has the last word on every parcel with an AWB (owner, 25 Dec 2026: orders in transit were listed as stuck).

  1 Portal to OMSGuru         on the portal's order report (not cancelled, not sent, ordered before today), not in OMSGuru
  2 OMSGuru to ERP packing    no ERP label print: New / Pending / Processing / Packed past its SLA (no SLA: PACK_DAYS after
                              the order), or Ready to ship PACK_DAYS after the order
  3 ERP packing to video      Myntra: label printed before today, no scan in VMS, not picked up yet
  4 Packing to pickup         packed over PICKUP_DAYS ago, no courier scan
  5 Pickup to delivery        on its way, no courier scan for couriers.STILL_DAYS
  6 Return to warehouse       return or RTO started over RETURN_DAYS ago that the portal itself does not call delivered back, no courier
                              scan for couriers.QUIET_BACK days; also of an order older than the list, as long as its return is open

A return the portal or the courier calls delivered back, but the warehouse did not book in, is return-recon's (Returns > Not received).
An order not paid is no parcel on its way: it is on the Payments page (business-report) and, while it can be claimed, in claims-due.

The day limits come from real parcels of Oct to Dec 2026 (98 in 100 are quicker): pickup 2 days after packing, delivery 8 to 9
days after pickup, a return back in the warehouse 17 to 19 days after it started.
"""
from __future__ import annotations

from datetime import date, datetime

import polars as pl

from ..return_recon.recon import order_key

STEPS = ["Portal to OMSGuru", "OMSGuru to ERP packing", "ERP packing to video", "Packing to pickup", "Pickup to delivery",
         "Return to warehouse"]
NOT_IN_OMS, NOT_PACKED, NO_VIDEO, NOT_PICKED, NOT_DELIVERED, NOT_BACK = STEPS
FINISHED, CANCELLED, ON_TIME, LATE, NOT_JUDGED = "Finished", "Cancelled", "On time", "Late, still moving", "Not judged"
STATES = [FINISHED, CANCELLED, ON_TIME, LATE, NOT_JUDGED]
TODO = {
    NOT_IN_OMS: "Bring the order into OMSGuru, then pack it",
    NOT_PACKED: "Pack it today, or cancel it",
    NO_VIDEO: "Find the parcel and scan it in VMS before it leaves",
    NOT_PICKED: "Ask the courier for the pickup",
    NOT_DELIVERED: "Ask the courier where it is; if it is lost, raise a claim",
    NOT_BACK: "Ask the courier where the return is; if it is lost, raise a claim",
}
PACK_DAYS, PICKUP_DAYS, TRANSIT_DAYS, RETURN_DAYS = 2, 2, 10, 21
PORTAL_LOST = "The portal itself calls it lost: raise a claim"
CALLED_BACK = "Called back before the pickup: put the piece back in stock and check on the portal that the order is cancelled"
NO_DATE_EXTRA = 14          # more days when only an earlier date is known (the order's or the label's, not the step's own)
MATCHED = 0.90              # under this share of a portal account's orders found in OMSGuru, the ids do not fit: not judged
LABELLED = 0.70             # under this share of a channel's moved parcels with an ERP label: packed outside the ERP, not judged
FOLLOWED = 0.80             # a channel with no portal report: share of its old parcels OMSGuru must have moved on

OPEN = ["new", "pending", "processing", "packed"]
READY = ["ready to ship"]
MOVING = ["in transit", "shipped"]
DELIVERED = ["delivered", "return rejected"]
RETURN_OPEN = ["return init", "cancel init", "partial return received", "partial cancelled return received"]
RECEIVED = ["return received", "cancelled return received"]
CANCEL = ["cancelled", "cancelled before shipping", "removed before shipping"]
KNOWN = OPEN + READY + MOVING + DELIVERED + RETURN_OPEN + RECEIVED + CANCEL

PORTAL_SCHEMA = {"PORTAL": pl.Utf8, "ACCOUNT": pl.Utf8, "ORDER": pl.Utf8, "PORTAL ORDER ID": pl.Utf8, "AWB": pl.Utf8,
                 "SKU": pl.Utf8, "QTY": pl.Float64, "DAY": pl.Date, "PORTAL STATUS": pl.Utf8, "p_cancelled": pl.Boolean,
                 "p_picked": pl.Date, "p_moving": pl.Boolean, "p_delivered": pl.Boolean, "p_returned": pl.Boolean,
                 "p_return_day": pl.Date, "COURIER": pl.Utf8, "p_return_awb": pl.Utf8, "p_return_courier": pl.Utf8, "p_back": pl.Boolean,
                 "p_order_qty": pl.Float64, "p_hold": pl.Boolean}
# p_back: the portal calls the return delivered back to us, null = it does not say; COURIER / p_return_courier: only where the portal names it;
# p_return_awb: several as "A, B" when the pieces of a parcel come back apart; p_awb: the portal's own number of the parcel (portal_parcels);
# p_order_qty: the pieces of the whole order, where these lines are only a part of it; p_hold: the portal has not released the piece yet, so there is
# nothing to pack (Flipkart's APPROVAL_HOLD: the other size of an exchange); p_qty: the pieces of the parcel; p_open: those coming back and not here yet
FROM_PORTAL = ["ACCOUNT", "p_awb", "PORTAL ORDER ID", "PORTAL STATUS", "p_cancelled", "p_picked", "p_moving", "p_delivered", "p_returned", "p_return_day",
               "COURIER", "p_return_awb", "p_return_courier", "p_back", "p_order_qty", "p_hold", "p_qty", "p_open"]
ROW_COLUMNS = ["STUCK AT", "CHANNEL", "ORDER ID", "PORTAL ORDER ID", "AWB", "SKU", "QTY", "VALUE", "ORDER DATE", "STUCK SINCE", "DAYS",
               "CARRIED BY", "COURIER SAYS", "LAST SCAN", "OMSGURU STATUS", "PORTAL STATUS", "WHAT TO DO", "FIRST LISTED"]


def portal_of(channel: str) -> str:
    """The portal whose order report covers an OMSGuru channel; "" when there is none."""
    low = channel.casefold()
    return next((p for p in ("MYNTRA", "AJIO", "FLIPKART") if low.startswith(p.casefold())), "")


def oms_parcels(lines: list[dict], names: dict[str, str]) -> pl.DataFrame:
    """OMSGuru's order lines (edots.portals.omsguru_orders) as parcels; names: channel id -> the seller's channel name."""
    rows = [{"CHANNEL": names.get(r["channel"], r["channel"]), "ORDER": r["order"].strip(), "AWB": (r["awb"] or "").strip().upper(),
             "SKU": ", ".join(s for s, _ in r["skus"]), "QTY": float(r["qty"]), "VALUE": float(r["value"] or 0), "DAY": r["day"],
             "SLA": r["sla"], "PACKED": r["packed"], "S": r["status"].strip()} for r in lines]
    df = pl.DataFrame(rows, schema={"CHANNEL": pl.Utf8, "ORDER": pl.Utf8, "AWB": pl.Utf8, "SKU": pl.Utf8, "QTY": pl.Float64,
                                    "VALUE": pl.Float64, "DAY": pl.Date, "SLA": pl.Datetime("us"), "PACKED": pl.Datetime("us"),
                                    "S": pl.Utf8})
    s = pl.col("S").str.to_lowercase()
    live = ~s.is_in(CANCEL)
    return (df.group_by(["CHANNEL", "ORDER", "AWB"], maintain_order=True).agg(
        pl.col("SKU").unique(maintain_order=True).str.join(", "), pl.col("QTY").sum(), pl.col("VALUE").sum(), pl.col("DAY").min(),
        pl.col("SLA").min(), pl.col("PACKED").min(), pl.col("S").unique(maintain_order=True).str.join(", ").alias("OMSGURU STATUS"),
        s.is_in(KNOWN).all().alias("o_known"),
        s.is_in(CANCEL).all().alias("o_cancelled"),
        s.filter(live).is_in(OPEN).any().alias("o_open"),
        s.is_in(MOVING).any().alias("o_moving"),
        s.is_in(DELIVERED).any().alias("o_delivered"),
        s.is_in(RETURN_OPEN + RECEIVED).any().alias("o_return"),
        (s.is_in(RECEIVED).any() & ~s.is_in(RETURN_OPEN).any()).alias("o_received"))
        .with_columns(pl.col("CHANNEL").map_elements(portal_of, return_dtype=pl.Utf8).alias("PORTAL")))


def portal_parcels(lines: pl.DataFrame) -> pl.DataFrame:
    """The portals' order lines (PORTAL_SCHEMA) as parcels."""
    coming = (pl.col("p_returned") | (pl.col("p_cancelled") & pl.col("p_picked").is_not_null())) & ~pl.col("p_back").fill_null(False)
    hold = pl.col("p_hold").fill_null(False)
    return lines.group_by(["PORTAL", "ACCOUNT", "ORDER", "AWB"], maintain_order=True).agg(
        pl.col("PORTAL ORDER ID").first(), pl.col("SKU").unique(maintain_order=True).str.join(", "), pl.col("QTY").sum(),
        pl.col("DAY").min(), pl.col("PORTAL STATUS").unique(maintain_order=True).str.join(", "), pl.col("p_cancelled").all(),
        pl.col("p_picked").min(), pl.col("p_moving").any(), pl.col("p_delivered").any(), pl.col("p_returned").any(),
        pl.col("p_return_day").min(), pl.col("COURIER").drop_nulls().first(),
        pl.col("p_return_awb").filter(~pl.col("p_back").fill_null(False)).drop_nulls().unique(maintain_order=True).str.join(", ").replace("", None),
        pl.col("p_return_courier").drop_nulls().first(),
        # back only when every returned piece is; null: the portal's return report does not have the return
        pl.when(pl.col("p_returned").any() & ~(pl.col("p_returned") & pl.col("p_back").is_null()).any())
          .then((pl.col("p_back") | ~pl.col("p_returned")).all()).alias("p_back"),
        pl.col("p_order_qty").max(), (hold.any() & (hold | pl.col("p_cancelled")).all()).alias("p_hold"), pl.struct(awb="p_return_awb", sku="SKU", qty="QTY").filter(coming).alias("p_open")) \
        .with_columns(pl.col("AWB").alias("p_awb"), pl.col("QTY").alias("p_qty"))


def match(oms: pl.DataFrame, portal: pl.DataFrame) -> tuple[pl.DataFrame, pl.DataFrame]:
    """(every OMSGuru parcel with its portal parcel's columns, `has_portal`; the portal parcels whose order OMSGuru lacks).
    By portal and AWB; then by order id where the order is one parcel on the portal; then `_left_over`."""
    order, number = ["PORTAL", "ORDER"], ["PORTAL", "AWB"]
    awbs = oms.filter(pl.col("AWB") != "").select(number).unique()
    by_awb = portal.filter(pl.col("AWB") != "").unique(number, keep="first", maintain_order=True)
    alone = portal.filter(pl.len().over(order) == 1)
    pairs = _left_over(oms.join(by_awb, on=number, how="anti"), portal.join(awbs, on=number, how="anti"))
    x = oms.with_columns(pl.lit(False).alias("has_portal"), *[pl.lit(None, dtype=portal.schema[c]).alias(c) for c in FROM_PORTAL])
    for table, on in ((by_awb, number), (alone, order), (pairs, [*order, "AWB"])):
        x = x.join(table.select(*on, *[pl.col(c).alias(f"_{c}") for c in FROM_PORTAL], pl.lit(True).alias("_has")), on=on, how="left", maintain_order="left")
        new = pl.col("_has").fill_null(False) & ~pl.col("has_portal")
        x = x.with_columns(*[pl.when(new).then(pl.col(f"_{c}")).otherwise(pl.col(c)).alias(c) for c in FROM_PORTAL],
                           (pl.col("has_portal") | new).alias("has_portal")).drop("_has", *[f"_{c}" for c in FROM_PORTAL])
    lost = portal.join(oms.select(order).unique(), on=order, how="anti").join(awbs, on=number, how="anti")
    return x, lost


def _left_over(ours: pl.DataFrame, theirs: pl.DataFrame) -> pl.DataFrame:
    """The parcels of an order that no AWB joined, where both sides have as many of them: the two without a number (not packed yet) are
    the same, and so is the last one left on each side (it was handed to a courier with a number of its own). theirs, with our AWB."""
    order = ["PORTAL", "ORDER"]
    n = lambda d: d.group_by(order).agg(pl.len().alias("n"))  # noqa: E731
    same = n(ours).join(n(theirs), on=[*order, "n"], how="semi")
    ours, theirs = (d.join(same, on=order, how="semi") for d in (ours.select(*order, "AWB"), theirs))
    bare = pl.col("AWB") == ""
    both = ours.filter(bare).join(theirs.filter(bare), on=order, how="semi").select(*order, pl.lit(True).alias("_both"))
    rest = lambda d: d.join(both, on=order, how="left", maintain_order="left").filter(~(bare & pl.col("_both").fill_null(False))).drop("_both") \
                      .filter(pl.len().over(order) == 1)  # noqa: E731
    last = rest(theirs).drop("AWB").join(rest(ours), on=order, how="inner")
    return pl.concat([theirs.filter(bare).join(both, on=order, how="semi"), last.select(theirs.columns)])


def with_open_returns(x: pl.DataFrame, register: pl.DataFrame) -> pl.DataFrame:
    """The returns Myntra's register holds as open (portal_parcels) on the parcels whose order report does not tell of them: it covers 30
    days, and OMSGuru can still call such an order delivered. Its day and its own AWB are the register's."""
    known = match(x.drop(*FROM_PORTAL, "has_portal"), register)[0]
    here = known["has_portal"]
    new = here & ~x["p_returned"].fill_null(False)
    take = lambda c, where: pl.when(where).then(known[c]).otherwise(pl.col(c)).alias(c)  # noqa: E731
    return x.with_columns(take("p_returned", new), take("p_back", new), take("p_return_day", here & x["p_return_day"].is_null()),
                          take("p_return_awb", here & x["p_return_awb"].is_null()))


def older_parcels(older: pl.DataFrame, x: pl.DataFrame) -> pl.DataFrame:
    """The open returns of orders from before the list (portal_parcels) as rows of x, `match`'s frame: OMSGuru is not asked for orders that
    old, so its columns say nothing. The channel is the one the portal account's other orders have in OMSGuru."""
    names = {(p, a): c for p, a, c in x.filter(pl.col("has_portal")).group_by("PORTAL", "ACCOUNT").agg(pl.col("CHANNEL").mode().sort().first()).iter_rows()}
    here = older.join(x.select("PORTAL", "ORDER"), on=["PORTAL", "ORDER"], how="anti").join(x.select("PORTAL", "AWB"), on=["PORTAL", "AWB"], how="anti")
    name = pl.struct("PORTAL", "ACCOUNT").map_elements(lambda r: names.get((r["PORTAL"], r["ACCOUNT"])) or f"{r['PORTAL'].title()} {r['ACCOUNT']}".strip(),
                                                       return_dtype=pl.Utf8)
    flags = [pl.lit(c == "o_known").alias(c) for c in x.columns if c.startswith("o_")]
    here = here.with_columns(name.alias("CHANNEL"), pl.lit(True).alias("has_portal"), *flags)
    return here.with_columns(pl.lit(None, dtype=t).alias(c) for c, t in x.schema.items() if c not in here.columns).select(x.columns).cast(dict(x.schema))


def matched_share(portal: pl.DataFrame, lost: pl.DataFrame, today: date) -> dict[tuple[str, str], tuple[int, int]]:
    """(portal, account) -> (its orders before today that are not cancelled, those OMSGuru lacks)."""
    due = ~pl.col("p_cancelled") & (pl.col("DAY") < today)
    count = lambda d: {(p, a): n for p, a, n in d.filter(due).group_by("PORTAL", "ACCOUNT").len().iter_rows()}  # noqa: E731
    gone = count(lost)
    return {k: (n, gone.get(k, 0)) for k, n in count(portal).items()}


def with_erp(x: pl.DataFrame, labels: dict[str, date] | None, back: set[str] | None, scans: set[str] | None,
             alias: dict[str, str], orders: set[str] | None = None) -> pl.DataFrame:
    """The parcels with their ERP label day, GRN and video. orders: the orders booked back in the GRN, which tell of an order that is one
    parcel with one piece. alias: the AWB OMSGuru shows -> the number the ERP and VMS know it by
    (Myntra parcels carried by another courier). None: that source was not read."""
    x = x.with_columns(pl.col("AWB").replace_strict(alias, default=pl.col("AWB"), return_dtype=pl.Utf8).alias("KEY"))
    # a Myntra parcel with only the other courier's number cannot be looked up in the ERP or VMS
    usable = (pl.col("KEY") != "") & ((pl.col("PORTAL") != "MYNTRA") | pl.col("KEY").str.contains(r"^MY[A-Z]{2}\d{6,}$"))
    lab = pl.DataFrame({"KEY": list(labels or {}), "LABEL": list((labels or {}).values())}, schema={"KEY": pl.Utf8, "LABEL": pl.Date})
    inside = lambda s: (pl.col("KEY").is_in(list(s)) | pl.col("AWB").is_in(list(s))) & (pl.col("AWB") != "")  # noqa: E731
    # every piece's own return number is booked in
    own = pl.col("p_return_awb").str.split(", ")
    returned = (own.list.len() > 0) & own.list.eval(pl.element().is_in(list(back or ()))).list.all()
    key = lambda c: pl.col(c).fill_null("").map_elements(order_key, return_dtype=pl.Utf8).is_in(list(orders or ()))  # noqa: E731
    booked = (key("ORDER") | key("PORTAL ORDER ID")) & (pl.coalesce("p_order_qty", "QTY") == 1) & (pl.len().over(["CHANNEL", "ORDER"]) == 1)
    return (x.join(lab, on="KEY", how="left", maintain_order="left")
             .with_columns(usable.alias("usable"), (inside(back or set()) | returned.fill_null(False) | booked).alias("grn"), inside(scans or set()).alias("video")))


def erp_channels(x: pl.DataFrame) -> dict[str, tuple[int, int]]:
    """Channel -> (moved parcels that can be looked up in the ERP, those with a label print)."""
    moved = pl.col("usable") & (pl.col("o_moving") | pl.col("o_delivered") | pl.col("o_return"))
    return {c: (n, k) for c, n, k in x.filter(moved).group_by("CHANNEL").agg(pl.len(), pl.col("LABEL").is_not_null().sum()).iter_rows()}


def followed_channels(x: pl.DataFrame, today: date) -> dict[str, tuple[int, int]]:
    """Channel with no portal report -> (its live parcels over 15 days old, those OMSGuru shows moved on)."""
    old = (pl.col("PORTAL") == "") & ~pl.col("o_cancelled") & (pl.col("DAY") < pl.lit(today).dt.offset_by("-15d"))
    moved = pl.col("o_moving") | pl.col("o_delivered") | pl.col("o_return")
    return {c: (n, k) for c, n, k in x.filter(old).group_by("CHANNEL").agg(pl.len(), moved.sum()).iter_rows()}


def judge(x: pl.DataFrame, now: datetime, *, erp_ok: set[str], followed: set[str], grn_read: bool,
          scans_from: date | None) -> pl.DataFrame:
    """STATE, SINCE and DAYS of every OMSGuru parcel, by our own and the portals' records; LEG: "back" (a return or RTO), "out" (sent) or
    "" (still here); ID: its number, for couriers.py. erp_ok: the channels packed in the ERP; followed: the channels without a
    portal report whose deliveries OMSGuru follows; scans_from: the first day of the VMS scans read (None: not read)."""
    today = pl.lit(now.date())
    ago = lambda c: (today - c).dt.total_days()  # noqa: E731
    col, day = pl.col, pl.col("DAY")
    no = lambda c: pl.col(c).fill_null(False)  # noqa: E731
    # booked in by the warehouse: it came back, whatever the portal still shows (AJIO leaves an RTO on "Shipped")
    back = col("o_received") | col("grn") | no("p_back")
    delivered = no("p_delivered") | col("o_delivered")
    # cancelled on the portal and never picked up: OMSGuru calls many of these "Return Init", yet nothing left the warehouse
    never_left = no("p_cancelled") & col("p_picked").is_null() & ~col("o_moving") & ~col("o_delivered") & ~back
    # cancelled after the courier took it: it is on its way back too (Myntra's F with a pickup, no RTO date)
    returned = no("p_returned") | col("o_return") | (no("p_cancelled") & col("p_picked").is_not_null())
    cancelled = col("o_cancelled") | no("p_cancelled")
    moving = col("p_picked").is_not_null() | no("p_moving") | col("o_moving")
    # who picked a parcel up, and when, is only known from the portal's report (or an OMSGuru channel that follows it)
    way_known = col("has_portal") | col("CHANNEL").is_in(list(followed))
    erp = col("CHANNEL").is_in(list(erp_ok)) & col("usable")
    packed = pl.coalesce(col("LABEL"), col("PACKED").dt.date(), day)

    late_return = pl.when(col("p_return_day").is_not_null()).then(ago(col("p_return_day")) > RETURN_DAYS) \
                    .otherwise(ago(pl.coalesce(col("p_picked"), day)) > RETURN_DAYS + NO_DATE_EXTRA)
    late_way = pl.when(col("p_picked").is_not_null()).then(ago(col("p_picked")) > TRANSIT_DAYS) \
                 .otherwise(ago(packed) > TRANSIT_DAYS + NO_DATE_EXTRA)
    late_pack = pl.when(col("SLA").is_not_null()).then(col("SLA") < pl.lit(now)).otherwise(ago(day) >= PACK_DAYS)
    video_due = ((col("PORTAL") == "MYNTRA") & col("usable") & col("LABEL").is_not_null() & ~col("video") & (col("LABEL") < today)
                 & (col("LABEL") >= pl.lit(scans_from, dtype=pl.Date)).fill_null(False))
    state = (pl.when(~col("o_known")).then(pl.lit(NOT_JUDGED))
               .when(back).then(pl.lit(FINISHED))
               .when(never_left).then(pl.lit(CANCELLED))
               .when(returned & ~late_return).then(pl.lit(ON_TIME))
               .when(returned).then(pl.when(way_known & pl.lit(grn_read)).then(pl.lit(NOT_BACK)).otherwise(pl.lit(NOT_JUDGED)))
               .when(delivered).then(pl.lit(FINISHED))
               .when(cancelled).then(pl.lit(CANCELLED))
               .when(moving).then(pl.when(~way_known).then(pl.lit(NOT_JUDGED)).when(late_way).then(pl.lit(NOT_DELIVERED))
                                    .otherwise(pl.lit(ON_TIME)))
               .when(col("o_open") & col("LABEL").is_null()).then(pl.when(late_pack & ~no("p_hold")).then(pl.lit(NOT_PACKED)).otherwise(pl.lit(ON_TIME)))
               .when(erp & col("LABEL").is_null() & (ago(day) >= PACK_DAYS)).then(pl.lit(NOT_PACKED))
               .when(~way_known).then(pl.lit(NOT_JUDGED))
               .when(video_due).then(pl.lit(NO_VIDEO))
               .when(ago(packed) > PICKUP_DAYS).then(pl.lit(NOT_PICKED))
               .otherwise(pl.lit(ON_TIME)))
    leg = pl.when(returned & ~never_left).then(pl.lit("back")).when(moving).then(pl.lit("out")).otherwise(pl.lit(""))
    x = x.with_columns(state.alias("STATE"), leg.alias("LEG"), pl.int_range(pl.len()).cast(pl.Utf8).alias("ID"))
    since = (pl.when(col("STATE") == NOT_BACK).then(pl.coalesce(col("p_return_day"), col("p_picked"), day))
               .when(col("STATE") == NOT_DELIVERED).then(pl.coalesce(col("p_picked"), packed))
               .when(col("STATE").is_in([NOT_PICKED, NO_VIDEO])).then(packed).otherwise(day))
    return x.with_columns(since.alias("SINCE")).with_columns(ago(col("SINCE")).alias("DAYS"))


SHOWS_BACK = ["XPRESSBEES", "DELHIVERY"]        # the couriers that scan a return until it is delivered back


def returns_told(judged: pl.DataFrame, unread: set[str], open_: set[str] | None = None) -> pl.DataFrame:
    """A return is called stuck only where the portal can say "delivered back" and does not: Flipkart's and AJIO's return report has it, and
    Myntra's register was read (unread: "MYNTRA", "MYNTRA EXIM") and holds it as open (open_: those AWBs; EXIM's has only the delivered ones). Else it is not judged: Ekart, Blue Dart and Shadowfax scan most
    returns no more on their way back, so their silence proves nothing. So a channel with no portal report has a stuck return only when the
    courier calls it lost, and a parcel that turned round while the portal still has it on its way out (LEG "out") only by a courier that
    shows the way back (SHOWS_BACK)."""
    exim = pl.col("CHANNEL").str.to_uppercase().str.starts_with("MYNTRA EXIM")
    shown = (pl.col("LEG") == "out") & pl.col("CARRIED BY").str.to_uppercase().is_in(SHOWS_BACK)
    held = pl.any_horizontal(pl.col(c).fill_null("").str.to_uppercase().str.split(", ").list.eval(pl.element().is_in(list(open_ or ()))).list.any()
                             for c in ("AWB", "TRACKED", "p_return_awb"))
    gone = pl.lit("MYNTRA" in unread) | (pl.lit(open_ is not None) & ~held)
    blind = (pl.when(pl.col("PORTAL") == "MYNTRA").then(pl.when(exim).then(pl.lit("MYNTRA EXIM" in unread)).otherwise(gone))
               .when(pl.col("PORTAL") == "").then(pl.col("KIND").fill_null("") != "lost")
               .otherwise(pl.col("p_back").is_null() & ~shown.fill_null(False)))
    return judged.with_columns(pl.when((pl.col("STATE") == NOT_BACK) & blind).then(pl.lit(NOT_JUDGED)).otherwise(pl.col("STATE")).alias("STATE"))


def with_register(x: pl.DataFrame, ids: dict[str, tuple[str, str]]) -> pl.DataFrame:
    """The portal's order id and status of the orders its order report no longer holds (Myntra's: 30 days), from its return register.
    ids: AWB, out or back -> (order id, status)."""
    if not ids:
        return x
    awbs = [pl.col("AWB"), pl.col("KEY"), *([pl.col("TRACKED").str.split(", ").list.first()] if "TRACKED" in x.columns else [])]
    found = lambda i: pl.coalesce(a.replace_strict({k: v[i] for k, v in ids.items() if v[i]}, default=None, return_dtype=pl.Utf8) for a in awbs)  # noqa: E731
    return x.with_columns(pl.coalesce(c, found(i)).alias(c) for i, c in enumerate(("PORTAL ORDER ID", "PORTAL STATUS")))


def open_not_listed(judged: pl.DataFrame, open_: set[str] | None, today: date) -> pl.DataFrame:
    """The returns the portal still calls open after RETURN_DAYS that are neither listed nor NOT JUDGED, with what settled them: for the log.
    open_: the AWBs Myntra's register holds as open."""
    held = pl.any_horizontal(pl.col(c).fill_null("").is_in(list(open_ or ())) for c in ("AWB", "KEY", "p_return_awb"))
    open_there = held | (pl.col("p_returned").fill_null(False) & (pl.col("p_back") == False).fill_null(False))  # noqa: E712
    old = (pl.lit(today) - pl.coalesce("p_return_day", "DAY")).dt.total_days() > RETURN_DAYS
    return judged.filter(open_there & old & ~pl.col("STATE").is_in([*STEPS, NOT_JUDGED])).select(
        "CHANNEL", "ORDER", "AWB", "p_return_awb", "p_return_day", "STATE", "KIND", "LAST SCAN", "grn", "OMSGURU STATUS", "PORTAL STATUS")


def missing_pieces(judged: pl.DataFrame) -> pl.DataFrame:
    """SKU and QTY of a return that is stuck or not judged: the pieces that are still missing (those of the number that is stuck), not the whole parcel, whose
    other pieces the customer kept or are back. VALUE is the parcel's, so a part of it has none."""
    out = []
    for r in judged.filter(pl.col("STATE").is_in([NOT_BACK, NOT_JUDGED]) & (pl.col("p_open").list.len() > 0)).iter_rows(named=True):
        stuck = (r["TRACKED"] or "").split(", ")
        mine = [p for p in r["p_open"] if p["awb"] and p["awb"] in stuck] or r["p_open"]
        if (n := sum(p["qty"] or 0 for p in mine)) < r["p_qty"]:
            out.append((r["ID"], ", ".join(dict.fromkeys(p["sku"] for p in mine if p["sku"])) or r["SKU"], n))
    part = pl.DataFrame(out, orient="row", schema={"ID": pl.Utf8, "_sku": pl.Utf8, "_qty": pl.Float64})
    return (judged.join(part, on="ID", how="left", maintain_order="left")
                  .with_columns(pl.when(pl.col("_qty").is_null()).then(pl.col("VALUE")).alias("VALUE"), pl.coalesce("_sku", "SKU").alias("SKU"),
                                pl.coalesce("_qty", "QTY").alias("QTY")).drop("_sku", "_qty"))


def with_receipts(judged: pl.DataFrame, received: dict[str, tuple[bool | None, str]], claims: dict[str, str]) -> pl.DataFrame:
    """The returns about to be listed after OMSGuru's order pages were asked: {ID: (received, its status)}. Received there: finished; no
    answer (None): not judged. claims: AWB -> the SPF ticket already raised, which is what to follow up then."""
    ids = lambda want: [i for i, (got, _) in received.items() if got is want]  # noqa: E731
    listed = pl.col("STATE") == NOT_BACK
    ticket = pl.coalesce(pl.col("TRACKED").replace_strict(claims, default=None, return_dtype=pl.Utf8),
                         pl.col("AWB").replace_strict(claims, default=None, return_dtype=pl.Utf8))
    status = pl.col("ID").replace_strict({i: s for i, (_, s) in received.items() if s}, default=None, return_dtype=pl.Utf8)
    return judged.with_columns(
        pl.when(listed & pl.col("ID").is_in(ids(True))).then(pl.lit(FINISHED)).when(listed & pl.col("ID").is_in(ids(None))).then(pl.lit(NOT_JUDGED))
          .otherwise(pl.col("STATE")).alias("STATE"),
        pl.coalesce("OMSGURU STATUS", status).alias("OMSGURU STATUS"),
        pl.when(listed & ticket.is_not_null()).then(pl.format("Claim raised, ticket {}: follow it up", ticket)).otherwise(pl.col("TODO")).alias("TODO"))


def lost_rows(lost: pl.DataFrame, today: date, left_out: set[tuple[str, str]]) -> pl.DataFrame:
    """The portal's parcels OMSGuru lacks and that were not sent yet, as list rows; accounts whose ids do not fit OMSGuru's are left out."""
    sent = pl.col("p_moving") | pl.col("p_delivered") | pl.col("p_returned") | pl.col("p_picked").is_not_null()
    d = lost.filter(~pl.col("p_cancelled") & ~pl.col("p_hold").fill_null(False) & ~sent & (pl.col("DAY") < today))
    for p, a in left_out:
        d = d.filter(~((pl.col("PORTAL") == p) & (pl.col("ACCOUNT") == a)))
    name = pl.concat_str([pl.col("PORTAL").str.to_titlecase(), pl.col("ACCOUNT")], separator=" ").str.strip_chars()
    return _rows(d.with_columns(name.alias("CHANNEL"), pl.lit(NOT_IN_OMS).alias("STATE"), pl.lit(None, dtype=pl.Float64).alias("VALUE"),
                                pl.lit(None, dtype=pl.Utf8).alias("OMSGURU STATUS"), pl.lit(None, dtype=pl.Utf8).alias("CARRIED BY"),
                                pl.lit(None, dtype=pl.Utf8).alias("COURIER SAYS"), pl.lit(None, dtype=pl.Date).alias("LAST SCAN"),
                                pl.lit(None, dtype=pl.Utf8).alias("TRACKED"), pl.lit(None, dtype=pl.Utf8).alias("TODO"),
                                pl.col("DAY").alias("SINCE"),
                                (pl.lit(today) - pl.col("DAY")).dt.total_days().alias("DAYS")))


def _rows(d: pl.DataFrame) -> pl.DataFrame:
    """AWB: the number the courier knows the parcel by (the return's own, or the courier's it was handed to), else OMSGuru's."""
    return d.select(pl.col("STATE").alias("STUCK AT"), "CHANNEL", pl.col("ORDER").alias("ORDER ID"), "PORTAL ORDER ID",
                    pl.coalesce("TRACKED", "AWB").alias("AWB"), "SKU",
                    pl.col("QTY").cast(pl.Float64), pl.col("VALUE").cast(pl.Float64), pl.col("DAY").alias("ORDER DATE"),
                    pl.col("SINCE").alias("STUCK SINCE"), pl.col("DAYS").cast(pl.Int64), "CARRIED BY", "COURIER SAYS", "LAST SCAN",
                    "OMSGURU STATUS", "PORTAL STATUS", "TODO")


def stuck_rows(judged: pl.DataFrame) -> pl.DataFrame:
    return _rows(judged.filter(pl.col("STATE").is_in(STEPS)))


def not_judged_rows(judged: pl.DataFrame) -> pl.DataFrame:
    """The parcels nobody can tell about, each with the reason: they can be checked by hand."""
    kind, back = pl.col("KIND"), pl.col("LEG") == "back"
    why = (pl.when(~pl.col("o_known")).then(pl.lit("OMSGuru's status is not known to us"))
             .when(kind.is_null() & (pl.col("AWB") == "")).then(pl.lit("It has no AWB"))
             .when(kind.is_null() | (kind == "not known")).then(pl.lit("No courier we can ask gave an answer for this number"))
             .when(kind == "never seen").then(pl.lit("The courier has no record of this number"))
             .when(back & (kind == "delivered")).then(pl.lit("Delivered to the customer; the return's own number is not known"))
             .when(back | (kind == "coming back")).then(pl.lit("It is coming back, and no fresh portal report says whether it has arrived"))
             .otherwise(pl.lit("Handed to another courier, whose number is not known or gave no answer")))
    d = judged.filter(pl.col("STATE") == NOT_JUDGED).with_columns(why.alias("WHY"))
    return _rows(d).drop("STUCK AT", "STUCK SINCE", "DAYS", "TODO").with_columns(d["WHY"]).sort("CHANNEL", "WHY", "ORDER DATE", maintain_order=True)


# what makes a row the same as yesterday's: either is enough, as the number a courier knows it by can change, and so can the pieces still missing
SAME = [["STUCK AT", "ORDER ID", "SKU"], ["STUCK AT", "ORDER ID", "AWB"]]
ID = ["STUCK AT", "ORDER ID", "SKU", "AWB"]


def finish(parts: list[pl.DataFrame], before: pl.DataFrame | None, today: date) -> pl.DataFrame:
    """The list: every stuck order, step by step, the longest stuck first, with what to do and the day it was first listed
    (kept from yesterday's list, `before`: ID columns and FIRST LISTED)."""
    rows = pl.concat(parts, how="vertical_relaxed")
    rows = rows.with_columns(pl.coalesce("TODO", pl.col("STUCK AT").replace_strict(TODO, return_dtype=pl.Utf8)).alias("WHAT TO DO"))
    rows = rows.with_columns(pl.lit(None, dtype=pl.Date).alias("FIRST LISTED"))
    for same in SAME if before is not None and before.height else []:
        key = pl.concat_str([pl.col(c).fill_null("") for c in same], separator="|").alias("_key")
        old = before.select(key, pl.col("FIRST LISTED").alias("_first")).group_by("_key").agg(pl.col("_first").min())
        rows = (rows.with_columns(key).join(old, on="_key", how="left", maintain_order="left")
                    .with_columns(pl.min_horizontal("FIRST LISTED", "_first").alias("FIRST LISTED")).drop("_key", "_first"))
    order = pl.col("STUCK AT").replace_strict({s: i for i, s in enumerate(STEPS)}, return_dtype=pl.Int64)
    return (rows.with_columns(pl.col("FIRST LISTED").fill_null(today), order.alias("_o"))
                .sort(["_o", "DAYS", "CHANNEL"], descending=[False, True, False], nulls_last=True, maintain_order=True)
                .select(ROW_COLUMNS))


def channel_table(judged: pl.DataFrame, rows: pl.DataFrame) -> pl.DataFrame:
    """One row per channel and a TOTAL. PARCELS (OMSGuru's) = the parcels stuck at steps 2 to 6 + one column for each of STATES;
    step 1 comes from the portal's report and stands beside it."""
    states = STATES
    a = judged.group_by("CHANNEL").agg(pl.len().alias("PARCELS"), *[(pl.col("STATE") == s).sum().alias(s.upper()) for s in states])
    b = rows.group_by("CHANNEL").agg(*[(pl.col("STUCK AT") == s).sum().alias(s.upper()) for s in STEPS])
    t = a.join(b, on="CHANNEL", how="full", coalesce=True).fill_null(0).sort("PARCELS", "CHANNEL", descending=[True, False])
    cols = ["PARCELS", *[s.upper() for s in STEPS], *[s.upper() for s in states]]
    t = t.select("CHANNEL", *[pl.col(c).cast(pl.Int64) for c in cols])
    return pl.concat([t, t.select(pl.lit("TOTAL").alias("CHANNEL"), *[pl.col(c).sum() for c in cols])])
