"""The courier's own word on a parcel: an order is called stuck only when the courier's scans say so.

What OMSGuru and the portals show runs behind: on 25 Dec 2026 all 19 Nykaa parcels OMSGuru had on "Ready to ship" were with the courier
or delivered. So steps.judge only says which parcels to ask about, and `settle` decides on what the courier answered:

  nobody has scanned it yet      not picked up: stuck PICKUP_DAYS after the label was made
  scanned after the pickup       on its way: stuck only when there was no scan for STILL_DAYS (longer than 99 of 100 delivered parcels
                                 of Nov and Dec 2026 ever waited between two scans: Flipkart 4.2 days, Blue Dart 3.5)
  coming back                    only RETURN_DAYS after it turned round, with no scan for QUIET_BACK days, and only where the portal does not
                                 call it delivered back (steps.returns_told): most returns that are back were never scanned again
  called back before the pickup  a return that never left us is no return; an order the portal still shows as sent is listed, to be closed
  delivered, or back with us     finished; a return the warehouse did not book in is on Returns > Not received (return-recon), not here
  not known to the courier       not judged, never stuck

A parcel can have more than one number: the return's own, and on Flipkart the one of the courier it was handed to (Ekart does only the
pickup of about 1 in 15: its last scan stays "Pickup From Seller" while Delhivery, Shadowfax or XpressBees delivers). All are asked.
"""
from __future__ import annotations

import logging
import re
from collections import Counter
from dataclasses import dataclass, replace
from datetime import date, datetime

import polars as pl

from ..awb_tracker import CourierRegistry, Job, TrackResult, models as m, track_all
from ..core.config import num
from ..return_recon.sources import BACK_AT_ORIGIN
from .steps import (CALLED_BACK, CANCELLED, FINISHED, LATE, NO_VIDEO, NOT_BACK, NOT_DELIVERED, NOT_JUDGED, NOT_PACKED, NOT_PICKED, ON_TIME, PICKUP_DAYS,
                    PORTAL_LOST, RETURN_DAYS, STEPS, TRANSIT_DAYS)

log = logging.getLogger("bindal.order_recon")

STILL_DAYS = 5
SLOW = {"XPRESSBEES": 8}            # it shows few scans: up to 7 days between two of a parcel it delivered
# A return: the days from its last scan to the day the portal calls it back (98 of 100 of about 1,100 returns of Nov and Dec 2026: Ekart
# 14, Shadowfax and Blue Dart 20). Ekart's last scan of most is "Picked Up" or "Marked RTO", Shadowfax and Blue Dart show a single one;
# XpressBees and Delhivery show the delivery itself.
QUIET_BACK = {"EKART": 15, "SHADOWFAX": 21, "BLUEDART": 21}
WHOLE = {"EKART", "BLUEDART", "XPRESSBEES"}     # they show every scan from the label on: no pickup scan = never picked up
HANDED_OVER = re.compile(r"^FMPP")              # Flipkart's pickup number: another courier may carry the parcel on
# what the courier's answer says of the parcel
WAITING, MOVING, DELIVERED, TURNED, BACK, LOST, ABSENT, UNKNOWN = ("waiting for pickup", "on its way", "delivered", "coming back", "back with us",
                                                                 "lost", "never seen", "not known")
LOST_THERE = re.compile(r"\blost\b", re.I)          # Myntra's "RTO Lost"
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
    called: bool = False            # called back before any pickup: it never left us
    sure: bool = True               # False: another number of the parcel gave no answer, so silence on this one proves nothing
    awb: str = ""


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
    turned_round = status == m.RTO or status.startswith("RETURN_") or bool(TURNED_ROUND.search(says)) or m.RTO in scans
    # its history starts before a pickup that never came, or holds nothing but the call back
    never_left = not scans & AFTER_PICKUP and (bool(scans & BEFORE_PICKUP) or (turned_round and r.partner in WHOLE and bool(scans)))
    called = never_left and turned_round and not own_return
    if status == m.LOST:
        kind = LOST
    elif status == m.RETURN_DELIVERED or (own_return and status == m.DELIVERED) or BACK_AT_ORIGIN.search(says):
        kind = BACK
    elif status == m.DELIVERED:
        kind = DELIVERED
    elif never_left or (own_return and status in (m.CANCELLED, m.PICKUP_FAILED)):
        kind = WAITING                      # called back before any pickup too; a return whose pickup at the customer was called off
    elif not own_return and turned_round:
        kind = TURNED
    else:
        kind = MOVING if last and (scans & AFTER_PICKUP or status in AFTER_PICKUP) else UNKNOWN
    turned = [d for e in r.events if TURNED_ROUND.search(f"{e.status} {e.remark}") and (d := _day(e.timestamp))]
    text = re.sub(r"\s+", " ", r.status_raw if len(r.status_raw) > 12 or not r.status_detail else f"{r.status_raw}: {r.status_detail}").strip()
    return Word(kind, days[0] if days else last, last, (min(turned) if turned else last) if kind == TURNED or called else None,
                status == m.OUT_FOR_PICKUP, r.partner, text[:80], called=called, awb=r.awb)


def latest(words: list[Word]) -> Word:
    """One word of a parcel's numbers: the one scanned last. Not `sure` when it is no final one and another number gave no answer."""
    known = [w for w in words if w.kind not in (ABSENT, UNKNOWN)]
    if not known:
        return next((w for w in words if w.kind == UNKNOWN), words[0])
    best = max(known, key=lambda w: w.last or date.min)
    return best if len(known) == len(words) or best.kind in (DELIVERED, BACK, LOST) else replace(best, sure=False)


def to_ask(judged: pl.DataFrame, today: date) -> pl.DataFrame:
    """The parcels only the courier can tell about: the ones that look stuck or cannot be judged, and every one that has been on its way
    for STILL_DAYS. The ones that look stuck first, then the longest on their way: a cap leaves out the least urgent."""
    col = pl.col
    since = (pl.lit(today) - pl.coalesce("p_picked", "SINCE")).dt.total_days()
    ask = col("STATE").is_in(STEPS[1:]) | (col("STATE") == NOT_JUDGED) | ((col("STATE") == ON_TIME) & (col("LEG") == "out") & (since >= STILL_DAYS))
    return (judged.filter(ask & ((col("AWB") != "") | (col("LEG") == "back")))
                  .with_columns(col("STATE").is_in(STEPS).alias("_s"), since.alias("_d"))
                  .sort(["_s", "_d"], descending=True, nulls_last=True, maintain_order=True).drop("_s", "_d"))


def numbers(row: dict, returns: dict[tuple[str, str], tuple[str, str]]) -> tuple[list[tuple[str, str]], bool]:
    """([(AWB, courier)] a parcel is looked up on, whether they are its returns' own). A return with no AWB of its own is looked up on the
    AWB it went out on, where an RTO comes back and a customer's return does not show."""
    out = {row["AWB"], row["p_awb"] or ""}
    if row["LEG"] == "back":
        found = [(a, row["p_return_courier"] or "") for a in (row["p_return_awb"] or "").split(", ") if a] or [returns.get((row["ORDER"], row["AWB"]), ("", ""))]
        if own := [(a, c) for a, c in found if a and a not in out]:
            return own, True
    theirs = row["p_awb"] or row["AWB"]                       # the courier the portal names carries the portal's number
    return [(a, (row["COURIER"] or "") if a == theirs else "") for a in dict.fromkeys((row["AWB"], theirs)) if a], False


def ask(rows: pl.DataFrame, returns: dict[tuple[str, str], tuple[str, str]], registry: CourierRegistry, notes: list[str]) -> dict[str, list[Word]]:
    """{the parcel's `ID`: the couriers' words}: one, or one for each piece that comes back on a number of its own (`numbers`).
    returns: (order, AWB) -> the return's own (AWB, courier), from OMSGuru."""
    cap = int(num("ORDER_RECON_TRACK_CAP", 5000))
    if rows.height > cap:
        notes.append(f"{rows.height - cap} parcels on their way were not looked up at the courier (more than {cap} to ask)")
        rows = rows.head(cap)
    jobs, meant = {}, {}
    for r in rows.iter_rows(named=True):
        asked, own = numbers(r, returns)
        for awb, courier in asked:
            jobs.setdefault(awb, Job(awb, courier))
        if asked:
            # Ekart's pickup number, and no portal says who carries it on
            alone = not own and not r["p_awb"] and bool(HANDED_OVER.match(r["AWB"]))
            meant[r["ID"]] = ([a for a, _ in asked], own, alone)
    timings: dict = {}
    got = {r.awb.upper(): r for r in track_all(list(jobs.values()), registry, workers=int(num("TRACK_WORKERS", 8)), progress=False, timings=timings)}
    log.info("Couriers asked about %d parcels: %s", len(jobs), {k: f"{v['awbs']} in {v['seconds']:.0f} s, {v['failed']} without an answer"
                                                               for k, v in timings.items()})
    for (partner, why), n in Counter((r.partner, re.sub(r"\d{6,}", "...", r.error)[:90]) for r in got.values() if not r.ok).most_common(20):
        log.debug("No answer: %d x %s: %s", n, partner, why)
    if down := Counter(r.partner for r in got.values() if not r.ok and r.status != m.NOT_FOUND and not r.error.startswith("unknown partner")):
        notes.append("Couriers that did not answer: " + ", ".join(f"{k.title()} ({n} parcels)" for k, n in down.most_common()))

    def said(awb: str, own: bool) -> Word:
        r, job = got.get(awb.upper()), jobs[awb]
        named = registry.resolve_name(job.partner) if job.partner else None
        certain = r is not None and ((named is not None and named.name == r.partner) or registry.alternatives(awb) == [r.partner])
        return replace(word(r, certain=certain, own_return=own), awb=awb)
    out = {}
    for key, (awbs, own, alone) in meant.items():
        words = [said(a, own) for a in awbs]
        one = [] if own else [latest(words)]
        if alone and one[0].text.startswith("Pickup From Seller"):
            one = [replace(one[0], sure=False)]
        out[key] = words if own else one
    return out


def verdict(row: dict, w: Word, today: date, grn_read: bool) -> tuple[str, date | None]:
    """(where the parcel is, since when) by the courier's word."""
    state, since = _verdict(row, w, today, grn_read)
    silent = state in (NOT_DELIVERED, NOT_BACK, NOT_PICKED) and w.kind not in (LOST, ABSENT)
    return (NOT_JUDGED if silent and not w.sure else state), since


def portal_lost(row: dict, w: Word) -> bool:
    """The portal itself calls the return lost, and no courier says otherwise."""
    return row["LEG"] == "back" and w.kind in (UNKNOWN, ABSENT) and bool(LOST_THERE.search(row["PORTAL STATUS"] or ""))


def _verdict(row: dict, w: Word, today: date, grn_read: bool) -> tuple[str, date | None]:
    state, since = row["STATE"], row["SINCE"]
    past = lambda d, n: d is not None and (today - d).days > n  # noqa: E731
    still = SLOW.get(w.courier, STILL_DAYS)
    own_words = (NOT_JUDGED if state in STEPS else state), since          # the courier cannot tell: never called stuck
    if portal_lost(row, w) and grn_read:
        return NOT_BACK, row["p_return_day"] or since
    if w.kind == UNKNOWN or (w.kind == ABSENT and state not in (NOT_PACKED, NO_VIDEO, NOT_PICKED)):
        return own_words
    if w.called and row["p_picked"] and (w.turned is None or row["p_picked"] < w.turned):
        return NOT_JUDGED, since                    # the portal shows a pickup before the call back, the courier none; one from that day on is the call itself
    if w.kind in (WAITING, ABSENT):
        if row["LEG"] == "back":
            # the customer still has it, or the pickup was called off: nothing of ours is on its way
            return (CANCELLED if w.called or row["p_cancelled"] or row["o_cancelled"] else FINISHED), since
        made = w.first or since
        if w.called:
            return (NOT_PICKED if past(made, PICKUP_DAYS) else ON_TIME), made       # it goes nowhere any more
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
        if past(turned, RETURN_DAYS) and past(w.last, QUIET_BACK.get(w.courier, still)):
            return (NOT_BACK, turned) if grn_read else (NOT_JUDGED, turned)
        return (LATE if past(turned, RETURN_DAYS) else ON_TIME), turned
    if past(w.last, still):
        return NOT_DELIVERED, w.last
    return (LATE if past(row["p_picked"] or w.first, TRANSIT_DAYS) else ON_TIME), row["p_picked"] or w.first


URGENT = [*STEPS, NOT_JUDGED, LATE, ON_TIME]        # of pieces that come back apart, the first of these is where the parcel stands


def settle(judged: pl.DataFrame, words: dict[str, list[Word]], today: date, grn_read: bool) -> pl.DataFrame:
    """The parcels with the couriers' word: STATE, SINCE and DAYS by it, COURIER SAYS / LAST SCAN beside them, KIND (the word's), TRACKED
    (the number it was given for) and TODO where the step's usual advice does not fit."""
    out = []
    for r in judged.filter(pl.col("ID").is_in(list(words))).iter_rows(named=True):
        said = [(*verdict(r, w, today, grn_read), w) for w in words[r["ID"]]]
        state, since, w = min(said, key=lambda t: URGENT.index(t[0]) if t[0] in URGENT else len(URGENT))
        out.append((r["ID"], state, since, w.courier.title(), w.text or (w.kind.capitalize() if w.kind == ABSENT else None), w.last, w.kind,
                    ", ".join(v.awb for s, _, v in said if s == state and v.awb) or None,
                    CALLED_BACK if state == NOT_PICKED and w.called else PORTAL_LOST if state == NOT_BACK and portal_lost(r, w) else None))
    asked = pl.DataFrame(out, orient="row", schema={"ID": pl.Utf8, "_state": pl.Utf8, "_since": pl.Date, "CARRIED BY": pl.Utf8,
                                                    "COURIER SAYS": pl.Utf8, "LAST SCAN": pl.Date, "KIND": pl.Utf8, "TRACKED": pl.Utf8, "TODO": pl.Utf8})
    x = judged.join(asked, on="ID", how="left", maintain_order="left")
    # a parcel that looked stuck and could not be looked up at a courier is not judged; with no AWB no courier ever had it
    alone = pl.when(pl.col("STATE").is_in([NOT_DELIVERED, NOT_BACK]) | (pl.col("STATE").is_in([NO_VIDEO, NOT_PICKED]) & (pl.col("AWB") != ""))) \
              .then(pl.lit(NOT_JUDGED)).otherwise(pl.col("STATE"))
    x = x.with_columns(pl.coalesce("_state", alone).alias("STATE"), pl.coalesce("_since", "SINCE").alias("SINCE")).drop("_state", "_since")
    return x.with_columns((pl.lit(today) - pl.col("SINCE")).dt.total_days().alias("DAYS"))
