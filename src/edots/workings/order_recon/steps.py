"""Order reconciliation: where each parcel stands on its way, and which ones are stuck between two steps.

The way: portal -> OMSGuru -> ERP packing -> packing video -> courier pickup -> delivery or return -> payment.
Every parcel (channel, order id, AWB) gets exactly one STATE: a step it is stuck at, or Finished, Cancelled, On time (its next
step is not late yet) or Not judged (a source that would tell is missing: never guessed). The channel table adds up to its parcels.

  1 Portal to OMSGuru         on the portal's order report (not cancelled, ordered before today), not in OMSGuru
  2 OMSGuru to ERP packing    no ERP label print: New / Pending / Processing / Packed past its SLA (no SLA: PACK_DAYS after
                              the order), or Ready to ship PACK_DAYS after the order
  3 ERP packing to video      Myntra: label printed before today, no scan in VMS, not picked up yet
  4 Packing to pickup         packed over PICKUP_DAYS ago, not picked up
  5 Pickup to delivery        picked up over TRANSIT_DAYS ago, neither delivered nor returned
  6 Return to warehouse       return or RTO started over RETURN_DAYS ago, not in the ERP's GRN nor received in OMSGuru
  7 Delivery to payment       "Not paid" in the portal's PAYMENT RECON workbook, the same rows, so the numbers agree

The day limits come from real parcels of Oct to Dec 2026 (98 in 100 are quicker): pickup 2 days after packing, delivery 8 to 9
days after pickup, a return back in the warehouse 17 to 19 days after it started.
"""
from __future__ import annotations

from datetime import date, datetime

import polars as pl

STEPS = ["Portal to OMSGuru", "OMSGuru to ERP packing", "ERP packing to video", "Packing to pickup", "Pickup to delivery",
         "Return to warehouse", "Delivery to payment"]
NOT_IN_OMS, NOT_PACKED, NO_VIDEO, NOT_PICKED, NOT_DELIVERED, NOT_BACK, NOT_PAID = STEPS
FINISHED, CANCELLED, ON_TIME, NOT_JUDGED = "Finished", "Cancelled", "On time", "Not judged"
TODO = {
    NOT_IN_OMS: "Bring the order into OMSGuru, then pack it",
    NOT_PACKED: "Pack it today, or cancel it",
    NO_VIDEO: "Find the parcel and scan it in VMS before it leaves",
    NOT_PICKED: "Ask the courier for the pickup",
    NOT_DELIVERED: "Ask the courier where it is; raise a lost claim",
    NOT_BACK: "Look for it in the warehouse; raise a claim if it never came",
    NOT_PAID: "Check the payment on the portal",
}
PACK_DAYS, PICKUP_DAYS, TRANSIT_DAYS, RETURN_DAYS = 2, 2, 10, 21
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
                 "p_return_day": pl.Date}
ROW_COLUMNS = ["STUCK AT", "CHANNEL", "ORDER ID", "PORTAL ORDER ID", "AWB", "SKU", "QTY", "VALUE", "ORDER DATE",
               "STUCK SINCE", "DAYS", "OMSGURU STATUS", "PORTAL STATUS", "WHAT TO DO", "FIRST LISTED"]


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
    return lines.group_by(["PORTAL", "ACCOUNT", "ORDER", "AWB"], maintain_order=True).agg(
        pl.col("PORTAL ORDER ID").first(), pl.col("SKU").unique(maintain_order=True).str.join(", "), pl.col("QTY").sum(),
        pl.col("DAY").min(), pl.col("PORTAL STATUS").unique(maintain_order=True).str.join(", "), pl.col("p_cancelled").all(),
        pl.col("p_picked").min(), pl.col("p_moving").any(), pl.col("p_delivered").any(), pl.col("p_returned").any(),
        pl.col("p_return_day").min())


def match(oms: pl.DataFrame, portal: pl.DataFrame) -> tuple[pl.DataFrame, pl.DataFrame]:
    """(every OMSGuru parcel with its portal parcel's columns, `has_portal`; the portal parcels whose order OMSGuru lacks).
    By portal and AWB; then by order id where the order is one parcel on the portal and is still without a match."""
    take = ["PORTAL ORDER ID", "PORTAL STATUS", "p_cancelled", "p_picked", "p_moving", "p_delivered", "p_returned", "p_return_day"]
    by_awb = (portal.filter(pl.col("AWB") != "").unique(["PORTAL", "AWB"], keep="first", maintain_order=True)
                    .select("PORTAL", "AWB", *take, pl.lit(True).alias("has_portal")))
    alone = (portal.filter(pl.len().over(["PORTAL", "ORDER"]) == 1)
                   .select("PORTAL", "ORDER", *[pl.col(c).alias(f"_{c}") for c in take], pl.lit(True).alias("_has")))
    x = (oms.join(by_awb, on=["PORTAL", "AWB"], how="left", maintain_order="left")
            .join(alone, on=["PORTAL", "ORDER"], how="left", maintain_order="left"))
    first = pl.col("has_portal").fill_null(False)
    x = x.with_columns(*[pl.when(first).then(pl.col(c)).otherwise(pl.col(f"_{c}")).alias(c) for c in take],
                       (first | pl.col("_has").fill_null(False)).alias("has_portal")).drop("_has", *[f"_{c}" for c in take])
    known = oms.select("PORTAL", "ORDER").unique()
    awbs = oms.filter(pl.col("AWB") != "").select("PORTAL", "AWB").unique()
    lost = portal.join(known, on=["PORTAL", "ORDER"], how="anti").join(awbs, on=["PORTAL", "AWB"], how="anti")
    return x, lost


def matched_share(portal: pl.DataFrame, lost: pl.DataFrame, today: date) -> dict[tuple[str, str], tuple[int, int]]:
    """(portal, account) -> (its orders before today that are not cancelled, those OMSGuru lacks)."""
    due = ~pl.col("p_cancelled") & (pl.col("DAY") < today)
    count = lambda d: {(p, a): n for p, a, n in d.filter(due).group_by("PORTAL", "ACCOUNT").len().iter_rows()}  # noqa: E731
    gone = count(lost)
    return {k: (n, gone.get(k, 0)) for k, n in count(portal).items()}


def with_erp(x: pl.DataFrame, labels: dict[str, date] | None, back: set[str] | None, scans: set[str] | None,
             alias: dict[str, str]) -> pl.DataFrame:
    """The parcels with their ERP label day, GRN and video. alias: the AWB OMSGuru shows -> the number the ERP and VMS know it by
    (Myntra parcels carried by another courier). None: that source was not read."""
    x = x.with_columns(pl.col("AWB").replace_strict(alias, default=pl.col("AWB"), return_dtype=pl.Utf8).alias("KEY"))
    # a Myntra parcel with only the other courier's number cannot be looked up in the ERP or VMS
    usable = (pl.col("KEY") != "") & ((pl.col("PORTAL") != "MYNTRA") | pl.col("KEY").str.contains(r"^MY[A-Z]{2}\d{6,}$"))
    lab = pl.DataFrame({"KEY": list(labels or {}), "LABEL": list((labels or {}).values())}, schema={"KEY": pl.Utf8, "LABEL": pl.Date})
    inside = lambda s: (pl.col("KEY").is_in(list(s)) | pl.col("AWB").is_in(list(s))) & (pl.col("AWB") != "")  # noqa: E731
    return (x.join(lab, on="KEY", how="left", maintain_order="left")
             .with_columns(usable.alias("usable"), inside(back or set()).alias("grn"), inside(scans or set()).alias("video")))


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
    """STATE, SINCE and DAYS of every OMSGuru parcel. erp_ok: the channels packed in the ERP; followed: the channels without a
    portal report whose deliveries OMSGuru follows; scans_from: the first day of the VMS scans read (None: not read)."""
    today = pl.lit(now.date())
    ago = lambda c: (today - c).dt.total_days()  # noqa: E731
    col, day = pl.col, pl.col("DAY")
    no = lambda c: pl.col(c).fill_null(False)  # noqa: E731
    # booked in by the warehouse: it came back, whatever the portal still shows (AJIO leaves an RTO on "Shipped")
    back = col("o_received") | col("grn")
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
               .when(col("o_open") & col("LABEL").is_null()).then(pl.when(late_pack).then(pl.lit(NOT_PACKED)).otherwise(pl.lit(ON_TIME)))
               .when(erp & col("LABEL").is_null() & (ago(day) >= PACK_DAYS)).then(pl.lit(NOT_PACKED))
               .when(~way_known).then(pl.lit(NOT_JUDGED))
               .when(video_due).then(pl.lit(NO_VIDEO))
               .when(ago(packed) > PICKUP_DAYS).then(pl.lit(NOT_PICKED))
               .otherwise(pl.lit(ON_TIME)))
    x = x.with_columns(state.alias("STATE"))
    since = (pl.when(col("STATE") == NOT_BACK).then(pl.coalesce(col("p_return_day"), col("p_picked"), day))
               .when(col("STATE") == NOT_DELIVERED).then(pl.coalesce(col("p_picked"), packed))
               .when(col("STATE").is_in([NOT_PICKED, NO_VIDEO])).then(packed).otherwise(day))
    return x.with_columns(since.alias("SINCE")).with_columns(ago(col("SINCE")).alias("DAYS"))


def lost_rows(lost: pl.DataFrame, today: date, left_out: set[tuple[str, str]]) -> pl.DataFrame:
    """The portal's parcels OMSGuru lacks, as list rows; accounts whose ids do not fit OMSGuru's are left out."""
    d = lost.filter(~pl.col("p_cancelled") & (pl.col("DAY") < today))
    for p, a in left_out:
        d = d.filter(~((pl.col("PORTAL") == p) & (pl.col("ACCOUNT") == a)))
    name = pl.concat_str([pl.col("PORTAL").str.to_titlecase(), pl.col("ACCOUNT")], separator=" ").str.strip_chars()
    return _rows(d.with_columns(name.alias("CHANNEL"), pl.lit(NOT_IN_OMS).alias("STATE"), pl.lit(None, dtype=pl.Float64).alias("VALUE"),
                                pl.lit(None, dtype=pl.Utf8).alias("OMSGURU STATUS"), pl.col("DAY").alias("SINCE"),
                                (pl.lit(today) - pl.col("DAY")).dt.total_days().alias("DAYS")))


def _rows(d: pl.DataFrame) -> pl.DataFrame:
    return d.select(pl.col("STATE").alias("STUCK AT"), "CHANNEL", pl.col("ORDER").alias("ORDER ID"), "PORTAL ORDER ID", "AWB", "SKU",
                    pl.col("QTY").cast(pl.Float64), pl.col("VALUE").cast(pl.Float64), pl.col("DAY").alias("ORDER DATE"),
                    pl.col("SINCE").alias("STUCK SINCE"), pl.col("DAYS").cast(pl.Int64), "OMSGURU STATUS", "PORTAL STATUS")


def stuck_rows(judged: pl.DataFrame) -> pl.DataFrame:
    return _rows(judged.filter(pl.col("STATE").is_in(STEPS)))


def unpaid_rows(portal: str, problems: pl.DataFrame, today: date) -> pl.DataFrame:
    """The "Not paid" lines of a portal's PAYMENT RECON problem list, as list rows."""
    from ..core.tables import pany_date, pnum
    need = {"ORDER DATE", "ORDER ID", "SKU", "SALE VALUE", "PROBLEM", "STATUS"}
    if missing := need - set(problems.columns):
        raise ValueError(f"PROBLEM LIST has no column {', '.join(sorted(missing))}")
    day = pany_date(pl.col("ORDER DATE")).dt.date()
    account = pl.col("ACCOUNT") if "ACCOUNT" in problems.columns else pl.lit("")
    # "Not paid", also with its kind behind it ("Not paid, payout missing")
    d = problems.filter(pl.col("PROBLEM").str.strip_chars().str.starts_with("Not paid"))
    return _rows(d.select(pl.lit(NOT_PAID).alias("STATE"),
                          pl.concat_str([pl.lit(portal.title()), account.fill_null("")], separator=" ").str.strip_chars().alias("CHANNEL"),
                          pl.lit(None, dtype=pl.Utf8).alias("ORDER"), pl.col("ORDER ID").alias("PORTAL ORDER ID"),
                          pl.lit(None, dtype=pl.Utf8).alias("AWB"), "SKU", pl.lit(None, dtype=pl.Float64).alias("QTY"),
                          pnum(pl.col("SALE VALUE")).alias("VALUE"), day.alias("DAY"), day.alias("SINCE"),
                          (pl.lit(today) - day).dt.total_days().alias("DAYS"), pl.lit(None, dtype=pl.Utf8).alias("OMSGURU STATUS"),
                          pl.col("STATUS").alias("PORTAL STATUS")))


ID = ["STUCK AT", "ORDER ID", "PORTAL ORDER ID", "AWB", "SKU"]


def finish(parts: list[pl.DataFrame], before: pl.DataFrame | None, today: date) -> pl.DataFrame:
    """The list: every stuck order, step by step, the longest stuck first, with what to do and the day it was first listed
    (kept from yesterday's list, `before`: ID columns and FIRST LISTED)."""
    rows = pl.concat(parts, how="vertical_relaxed")
    rows = rows.with_columns(pl.col("STUCK AT").replace_strict(TODO, return_dtype=pl.Utf8).alias("WHAT TO DO"))
    key = pl.concat_str([pl.col(c).fill_null("") for c in ID], separator="|").alias("_key")
    if before is not None and before.height:
        old = before.select(key, pl.col("FIRST LISTED")).group_by("_key").agg(pl.col("FIRST LISTED").min())
        rows = rows.with_columns(key).join(old, on="_key", how="left", maintain_order="left").drop("_key")
    else:
        rows = rows.with_columns(pl.lit(None, dtype=pl.Date).alias("FIRST LISTED"))
    order = pl.col("STUCK AT").replace_strict({s: i for i, s in enumerate(STEPS)}, return_dtype=pl.Int64)
    return (rows.with_columns(pl.col("FIRST LISTED").fill_null(today), order.alias("_o"))
                .sort(["_o", "DAYS", "CHANNEL"], descending=[False, True, False], nulls_last=True, maintain_order=True)
                .select(ROW_COLUMNS))


def channel_table(judged: pl.DataFrame, rows: pl.DataFrame) -> pl.DataFrame:
    """One row per channel and a TOTAL. PARCELS (OMSGuru's) = the parcels stuck at steps 2 to 6 + FINISHED + CANCELLED + ON TIME
    + NOT JUDGED; steps 1 and 7 come from other lists (the portal's report, the payment recon) and stand beside it."""
    states = [FINISHED, CANCELLED, ON_TIME, NOT_JUDGED]
    a = judged.group_by("CHANNEL").agg(pl.len().alias("PARCELS"), *[(pl.col("STATE") == s).sum().alias(s.upper()) for s in states])
    b = rows.group_by("CHANNEL").agg(*[(pl.col("STUCK AT") == s).sum().alias(s.upper()) for s in STEPS])
    t = a.join(b, on="CHANNEL", how="full", coalesce=True).fill_null(0).sort("PARCELS", "CHANNEL", descending=[True, False])
    cols = ["PARCELS", *[s.upper() for s in STEPS], *[s.upper() for s in states]]
    t = t.select("CHANNEL", *[pl.col(c).cast(pl.Int64) for c in cols])
    return pl.concat([t, t.select(pl.lit("TOTAL").alias("CHANNEL"), *[pl.col(c).sum() for c in cols])])
