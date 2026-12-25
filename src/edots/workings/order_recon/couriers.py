"""The courier's own word on a parcel: an order is called stuck only when the courier's scans say so.

What OMSGuru and the portals show runs behind: on 25 Dec 2026 all 19 Nykaa parcels OMSGuru had on "Ready to ship" were with the courier
or delivered. So steps.judge only says which parcels to ask about, and `settle` decides on what the courier answered:

  nobody has scanned it yet      not picked up: stuck PICKUP_DAYS after the label was made
  scanned after the pickup       on its way: stuck only when there was no scan for STILL_DAYS (longer than 99 of 100 delivered parcels
                                 of Nov and Dec 2026 ever waited between two scans: Flipkart 4.2 days, Blue Dart 3.5)
  coming back                    the same, and only RETURN_DAYS after it turned round (Blue Dart and Shadowfax scan it no more on this AWB)
  delivered, or back with us     finished; a return the warehouse did not book in is on Returns > Not received (return-recon), not here
  not known to the courier       not judged, never stuck
"""
from __future__ import annotations

import logging
import re
from collections import Counter
from dataclasses import dataclass
from datetime import date, datetime

import polars as pl

from ..awb_tracker import CourierRegistry, Job, TrackResult, models as m, track_all
from ..core.config import num
from ..return_recon.sources import BACK_AT_ORIGIN
from .steps import (CANCELLED, FINISHED, LATE, NO_VIDEO, NOT_BACK, NOT_DELIVERED, NOT_JUDGED, NOT_PACKED, NOT_PICKED, ON_TIME, PICKUP_DAYS,
                    RETURN_DAYS, STEPS, TRANSIT_DAYS)

log = logging.getLogger("bindal.order_recon")

STILL_DAYS = 5
SLOW = {"XPRESSBEES": 8}            # it shows few scans: up to 7 days between two of a parcel it delivered
# what the courier's answer says of the parcel
WAITING, MOVING, DELIVERED, TURNED, BACK, LOST, ABSENT, UNKNOWN = ("waiting for pickup", "on its way", "delivered", "coming back", "back with us",
                                                                 "lost", "never seen", "not known")
TURNED_ROUND = re.compile(r"\brto\b|return(ed|ing)?\s+(back\s+)?to\s+(origin|shipper|seller)|returned to origin", re.I)
BEFORE_PICKUP = {m.PENDING, m.OUT_FOR_PICKUP, m.PICKUP_FAILED, m.CANCELLED, m.RETURN_PENDING}
AFTER_PICKUP = {m.PICKED_UP, m.IN_TRANSIT, m.OUT_FOR_DELIVERY, m.UNDELIVERED, m.DELIVERED}


@dataclass(frozen=True)
class Word:
    kind: str = UNKNOWN
    first: date | None = None       # its first and its last scan
    last: date | None = None
    turned: date | None = None      # when it turned round
    coming: bool = False            # someone is on the way to pick it up
    courier: str = ""
    text: str = ""


def _day(stamp: str) -> date | None:
    try:
        return datetime.fromisoformat(stamp).date()
    except (TypeError, ValueError):
        return None


def word(r: TrackResult | None, *, certain: bool, own_return: bool = False) -> Word:
    """certain: this courier carries the AWB for sure, so "no record" means it never got the parcel. own_return: the AWB is the
    return's own, so its "delivered" is the delivery to us."""
    if r is None:
        return Word()
    if not r.ok:
        return Word(ABSENT if certain and r.status == m.NOT_FOUND else UNKNOWN, courier=r.partner)
    days = sorted(d for e in r.events if (d := _day(e.timestamp)))
    last = _day(r.last_update) or (days[-1] if days else None)
    says = f"{r.status_raw} {r.status_detail}"
    status = r.status.removeprefix("RETURN_") if own_return else r.status
    scans = {m.classify(e.status, e.remark) for e in r.events}
    never_left = not scans & AFTER_PICKUP and bool(scans & BEFORE_PICKUP)       # its history starts before a pickup that never came
    if status == m.LOST:
        kind = LOST
    elif status == m.RETURN_DELIVERED or (own_return and status == m.DELIVERED) or BACK_AT_ORIGIN.search(says):
        kind = BACK
    elif status == m.DELIVERED:
        kind = DELIVERED
    elif never_left:
        kind = WAITING                      # called back before any pickup too
    elif not own_return and (status == m.RTO or status.startswith("RETURN_") or TURNED_ROUND.search(says)):
        kind = TURNED
    else:
        kind = MOVING if last and (scans & AFTER_PICKUP or status in AFTER_PICKUP) else UNKNOWN
    turned = [d for e in r.events if TURNED_ROUND.search(f"{e.status} {e.remark}") and (d := _day(e.timestamp))]
    text = re.sub(r"\s+", " ", r.status_raw if len(r.status_raw) > 12 or not r.status_detail else f"{r.status_raw}: {r.status_detail}").strip()
    return Word(kind, days[0] if days else last, last, (min(turned) if turned else last) if kind == TURNED else None,
                status == m.OUT_FOR_PICKUP, r.partner, text[:80])


def to_ask(judged: pl.DataFrame, today: date) -> pl.DataFrame:
    """The parcels only the courier can tell about: the ones that look stuck or cannot be judged, and every one that has been on its way
    for STILL_DAYS. The ones that look stuck first, then the longest on their way: a cap leaves out the least urgent."""
    col = pl.col
    since = (pl.lit(today) - pl.coalesce("p_picked", "SINCE")).dt.total_days()
    ask = col("STATE").is_in(STEPS[1:]) | (col("STATE") == NOT_JUDGED) | ((col("STATE") == ON_TIME) & (col("LEG") == "out") & (since >= STILL_DAYS))
    return (judged.filter(ask & ((col("AWB") != "") | (col("LEG") == "back")))
                  .with_columns(col("STATE").is_in(STEPS).alias("_s"), since.alias("_d"))
                  .sort(["_s", "_d"], descending=True, nulls_last=True, maintain_order=True).drop("_s", "_d"))


def ask(rows: pl.DataFrame, returns: dict[tuple[str, str], tuple[str, str]], registry: CourierRegistry, notes: list[str]) -> dict[str, Word]:
    """{the parcel's `ID`: the courier's word}. returns: (order, AWB) -> the return's own (AWB, courier). A return with no AWB of its own
    is looked up on the AWB it went out on, where an RTO comes back and a customer's return does not show."""
    cap = int(num("ORDER_RECON_TRACK_CAP", 5000))
    if rows.height > cap:
        notes.append(f"{rows.height - cap} parcels on their way were not looked up at the courier (more than {cap} to ask)")
        rows = rows.head(cap)
    jobs, meant = {}, {}
    for r in rows.iter_rows(named=True):
        awb, courier = (r["p_return_awb"] or "", r["p_return_courier"] or "") if r["LEG"] == "back" else ("", "")
        if r["LEG"] == "back" and not awb:
            awb, courier = returns.get((r["ORDER"], r["AWB"]), ("", ""))
        own = bool(awb) and awb != r["AWB"]
        if not own:
            awb, courier = r["AWB"], r["COURIER"] or ""
        if awb:
            jobs.setdefault(awb, Job(awb, courier))
            meant[r["ID"]] = (awb, own)
    timings: dict = {}
    got = {r.awb.upper(): r for r in track_all(list(jobs.values()), registry, workers=int(num("TRACK_WORKERS", 8)), progress=False, timings=timings)}
    log.info("Couriers asked about %d parcels: %s", len(jobs), {k: f"{v['awbs']} in {v['seconds']:.0f} s, {v['failed']} without an answer"
                                                               for k, v in timings.items()})
    if down := Counter(r.partner for r in got.values() if not r.ok and r.status != m.NOT_FOUND and not r.error.startswith("unknown partner")):
        notes.append("Couriers that did not answer: " + ", ".join(f"{k.title()} ({n} parcels)" for k, n in down.most_common()))
    out = {}
    for key, (awb, own) in meant.items():
        r, job = got.get(awb.upper()), jobs[awb]
        named = registry.resolve_name(job.partner) if job.partner else None
        certain = r is not None and ((named is not None and named.name == r.partner) or registry.alternatives(awb) == [r.partner])
        out[key] = word(r, certain=certain, own_return=own)
    return out


def verdict(row: dict, w: Word, today: date, grn_read: bool) -> tuple[str, date | None]:
    """(where the parcel is, since when) by the courier's word."""
    state, since = row["STATE"], row["SINCE"]
    past = lambda d, n: d is not None and (today - d).days > n  # noqa: E731
    still = SLOW.get(w.courier, STILL_DAYS)
    own_words = (NOT_JUDGED if state in STEPS else state), since          # the courier cannot tell: never called stuck
    if w.kind == UNKNOWN or (w.kind == ABSENT and state not in (NOT_PACKED, NO_VIDEO, NOT_PICKED)):
        return own_words
    if w.kind in (WAITING, ABSENT):
        if row["LEG"] == "back":
            # the customer still has it, or the pickup was called off: nothing of ours is on its way
            return (CANCELLED if row["p_cancelled"] or row["o_cancelled"] else FINISHED), since
        made = w.first or since
        if state == NOT_PACKED and row["o_open"]:
            return state, since                                         # late by its own SLA
        if w.coming and w.last == today or not past(made, PICKUP_DAYS):
            return ON_TIME, made
        return (state if state in (NOT_PACKED, NO_VIDEO) else NOT_PICKED), made
    if w.kind == LOST:
        return (NOT_BACK if row["LEG"] == "back" else NOT_DELIVERED), w.last
    if w.kind == DELIVERED:
        # the customer's delivery says nothing about a return that travels on a number of its own
        return own_words if row["LEG"] == "back" else (FINISHED, w.last)
    if w.kind == BACK:
        return FINISHED, w.last
    if w.kind == TURNED or row["LEG"] == "back":
        turned = w.turned or row["p_return_day"] or w.first
        if past(turned, RETURN_DAYS) and past(w.last, still):
            return (NOT_BACK, turned) if grn_read else (NOT_JUDGED, turned)
        return (LATE if past(turned, RETURN_DAYS) else ON_TIME), turned
    if past(w.last, still):
        return NOT_DELIVERED, w.last
    return (LATE if past(row["p_picked"] or w.first, TRANSIT_DAYS) else ON_TIME), row["p_picked"] or w.first


def settle(judged: pl.DataFrame, words: dict[str, Word], today: date, grn_read: bool) -> pl.DataFrame:
    """The parcels with the couriers' word: STATE, SINCE and DAYS by it, and COURIER SAYS / LAST SCAN beside them."""
    out = []
    for r in judged.filter(pl.col("ID").is_in(list(words))).iter_rows(named=True):
        w = words[r["ID"]]
        state, since = verdict(r, w, today, grn_read)
        out.append((r["ID"], state, since, w.courier.title(), w.text or (w.kind.capitalize() if w.kind == ABSENT else None), w.last))
    asked = pl.DataFrame(out, orient="row", schema={"ID": pl.Utf8, "_state": pl.Utf8, "_since": pl.Date, "CARRIED BY": pl.Utf8,
                                                    "COURIER SAYS": pl.Utf8, "LAST SCAN": pl.Date})
    x = judged.join(asked, on="ID", how="left", maintain_order="left")
    # a parcel that looked stuck and could not be looked up at a courier is not judged; with no AWB no courier ever had it
    alone = pl.when(pl.col("STATE").is_in([NOT_DELIVERED, NOT_BACK]) | (pl.col("STATE").is_in([NO_VIDEO, NOT_PICKED]) & (pl.col("AWB") != ""))) \
              .then(pl.lit(NOT_JUDGED)).otherwise(pl.col("STATE"))
    x = x.with_columns(pl.coalesce("_state", alone).alias("STATE"), pl.coalesce("_since", "SINCE").alias("SINCE")).drop("_state", "_since")
    return x.with_columns((pl.lit(today) - pl.col("SINCE")).dt.total_days().alias("DAYS"))
