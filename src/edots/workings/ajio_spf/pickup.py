"""Courier pickup check for returns whose final return status is not "Return Received".

Each such return's AWB, and its forward AWB, is tracked on the courier's own
site (the tracker package shared with the AJIO TAT bot) and these columns are
written into the master's Sheet1:

  COURIER PICKUP / PICKUP DATE / COURIER STATUS / COURIER UPDATED   return AWB
  FWD COURIER STATUS / FWD COURIER UPDATED                           forward AWB

A return the courier never picked up (or whose pickup was cancelled / failed)
gets no SPF ticket and no follow-up: there is nothing AJIO owes for it.
Couriers keep only recent history (Delhivery answers "very old package"), so
where the courier has nothing, AJIO's own 3PL Delivery Status decides.

Speed (13 Dec 2026: this check took 57 of the run's 74 minutes, growing every day): an AWB whose answer cannot
change any more is not tracked again, and its master cells stay as they are (`plan`):
  - a return AWB the courier settled (`settled`: cancelled, or picked up and delivered / RTO),
  - a forward AWB the courier marked delivered, returned to origin or cancelled (`fwd_final`),
  - a forward AWB the courier did not know, and a return AWB of a return older than NOT_FOUND_AFTER_DAYS (60) it
    did not know: tried again once a week (each AWB on its own weekday, `weekly`), not every day. A skipped
    return AWB still gets its COURIER PICKUP refreshed from AJIO's 3PL Delivery Status, as the courier's
    "not found" would give it.
"""
from __future__ import annotations

import logging
import re
import time
import zlib
from copy import copy
from datetime import date, datetime
from pathlib import Path

from openpyxl import load_workbook

from ..awb_tracker import Job, project_registry, track_all
from ..awb_tracker import models as m
from ..core.config import ROOT
from . import claims, master_engine

log = logging.getLogger(__name__)

COLUMNS = ("COURIER PICKUP", "PICKUP DATE", "COURIER STATUS", "COURIER UPDATED")
FWD_COLUMNS = ("FWD COURIER STATUS", "FWD COURIER UPDATED")
PICKED = "PICKED UP"
NOT_PICKED = "NOT PICKED UP"
CANCELLED = "PICKUP CANCELLED"
FAILED = "PICKUP FAILED"
NO_TRACKING = "NO TRACKING"
NO_PICKUP = {NOT_PICKED, CANCELLED, FAILED}
# Already settled: tracking them again every day only slows the run down.
FINAL = re.compile(r"deliver|dlvd|rto|returned|cancel", re.I)

MOVED = {m.PICKED_UP, m.RETURN_PICKED_UP, m.IN_TRANSIT, m.RETURN_IN_TRANSIT, m.OUT_FOR_DELIVERY,
         m.RETURN_OUT_FOR_DELIVERY, m.DELIVERED, m.RETURN_DELIVERED, m.RTO, m.UNDELIVERED, m.LOST}
WAITING = {m.PENDING, m.RETURN_PENDING, m.OUT_FOR_PICKUP}
# Courier wording the shared classifier does not know.
TEXT_RULES = (
    (re.compile(r"cancel", re.I), CANCELLED),
    (re.compile(r"pick ?up (attempt|fail)|not picked|unable to pick|wrong pincode|customer (not|refus)", re.I), FAILED),
    (re.compile(r"out (to|for) p/?u|out ?for ?pick|pick ?up sched|pending pick", re.I), NOT_PICKED),
    (re.compile(r"picked|in ?transit|dlvd|deliver|received|returned|rto|bag|hub|dispatched|connected|"
                r"prod_replaced|reached", re.I), PICKED),
)
# AJIO's own 3PL Delivery Status, used when the courier has no history.
AJIO_RULES = (
    (re.compile(r"cancel", re.I), CANCELLED),
    (re.compile(r"picked|intransit|in transit|delivered|delayed", re.I), PICKED),
)
# Scans that happen before the courier has the parcel in hand.
PRE_PICKUP = re.compile(r"out ?(for|to) ?p|pick ?up (attempt|fail|sched|cancel|reschedul)|"
                        r"data received|manifest|soft ?data|booked|not picked|cancel", re.I)
CONFIG = ROOT / "tracking_config.json"
# Forward leg over for good: the courier never changes these.
FWD_DONE = {m.DELIVERED, m.CANCELLED}
FWD_DONE_TEXT = re.compile(r"^returned\b|back to origin|rto ?deliver", re.I)
NOT_FOUND_TEXT = m.NOT_FOUND
NOT_FOUND_AFTER_DAYS = 60


def _by_text(rules, *texts) -> str:
    for text in texts:
        for pattern, verdict_ in rules:
            if text and pattern.search(text):
                return verdict_
    return ""


def verdict(result, ajio_status: str = "") -> str:
    if result is not None and result.ok and result.status not in (m.NOT_FOUND, m.UNKNOWN):
        if result.status == m.PICKUP_FAILED:
            return FAILED
        if result.status == m.CANCELLED:
            return CANCELLED
        if result.status in WAITING:
            return NOT_PICKED
        if result.status in MOVED:
            return PICKED
    if result is not None and result.ok:
        found = _by_text(TEXT_RULES, result.status_raw, result.status_detail)
        if found:
            return found
    return _by_text(AJIO_RULES, ajio_status) or NO_TRACKING


def pickup_date(result) -> date | None:
    """The first scan after which the courier had the parcel."""
    for ev in sorted(result.events if result else [], key=m.TrackEvent.sort_key):
        if ev.timestamp and not PRE_PICKUP.search(f"{ev.status} {ev.remark}"):
            return as_date(ev.timestamp)
    return None


def as_date(value: str):
    try:
        return datetime.fromisoformat(str(value)[:10]).date() if value else None
    except ValueError:
        return None


def settled(row: dict) -> bool:
    return (claims.txt(row.get("COURIER PICKUP")) == CANCELLED
            or (claims.txt(row.get("COURIER PICKUP")) == PICKED and bool(FINAL.search(claims.txt(row.get("COURIER STATUS"))))))


def fwd_final(row: dict) -> bool:
    """The forward AWB's last courier status is one it never moves on from (delivered, returned, cancelled)."""
    text = claims.txt(row.get("FWD COURIER STATUS"))
    return bool(text) and (m.classify(text) in FWD_DONE or bool(FWD_DONE_TEXT.search(text)))


def weekly(awb: str, today: date) -> bool:
    """True on the one weekday this AWB is tried again (spread evenly, so no day carries them all)."""
    return zlib.crc32(awb.encode()) % 7 == today.weekday()


def old_not_found(row: dict, today: date) -> bool:
    """A return the courier did not know, created more than NOT_FOUND_AFTER_DAYS ago: its pickup was long
    due, so a daily "not found" again tells nothing new."""
    created = claims.as_date(row.get("Return Created Date"))
    return (claims.txt(row.get("COURIER STATUS")) == NOT_FOUND_TEXT and created is not None
            and (today - created).days > NOT_FOUND_AFTER_DAYS)


def plan(rows: list[dict], today: date) -> tuple[list[Job], set[str], dict[str, int]]:
    """The AWBs to track this run; the return AWBs left out as old "not found" (their COURIER PICKUP is
    refreshed from AJIO's status); and how many were left out, by reason."""
    jobs, seen, stale = [], set(), set()
    skipped = {"return settled": 0, "return not found (weekly)": 0, "forward final": 0, "forward not found (weekly)": 0}
    open_rows = [r for r in rows if not claims.is_received(r)]
    # return AWBs first: an AWB that is one row's return and another row's forward is tracked when either needs it
    for r in open_rows:
        awb = claims.txt(r.get("Return AWB No"))
        if not awb or awb in seen:
            continue
        if settled(r):
            skipped["return settled"] += 1
        elif old_not_found(r, today) and not weekly(awb, today):
            skipped["return not found (weekly)"] += 1
            stale.add(awb)
        else:
            seen.add(awb)
            jobs.append(Job(awb, claims.txt(r.get("Return Carrier Name"))))
    for r in open_rows:
        fwd = claims.txt(r.get("FWD AWB"))
        if not fwd or fwd in seen:
            continue
        seen.add(fwd)
        if fwd_final(r):
            skipped["forward final"] += 1
        elif claims.txt(r.get("FWD COURIER STATUS")) == NOT_FOUND_TEXT and not weekly(fwd, today):
            skipped["forward not found (weekly)"] += 1
        else:
            jobs.append(Job(fwd, claims.txt(r.get("FWD Carrier Name"))))
    stale -= {j.awb for j in jobs}                    # tracked all the same (another row needs it): its answer counts
    return jobs, stale, skipped


def _record(jobs: list[Job], stale: set[str], skipped: dict[str, int], results: dict) -> None:
    """The AWBs tracked and the couriers' answers, for the run's Rust rehearsal (it replays the answers: the
    couriers' pages move on). Never stops the check."""
    from ..core import rust_shadow
    rec = rust_shadow.rec()
    if not rec.on:
        return
    try:
        rec.put("pickup_plan", {"jobs": [[j.awb, j.partner] for j in jobs], "stale": sorted(stale), "skipped": skipped})
        rec.put("pickup_results", {
            awb: {"ok": r.ok, "status": r.status, "status_raw": r.status_raw, "status_detail": r.status_detail,
                  "last_update": r.last_update, "error": r.error,
                  "events": [[e.timestamp, e.status, e.remark] for e in r.events]}
            for awb, r in results.items()})
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: pickup answers not recorded (%s)", exc)
        rec.on = False


def check(path: Path, workers: int = 8, today: date | None = None) -> dict:
    """Track the return and forward AWBs of every return not received (less those `plan` leaves out) and
    write the courier columns into Sheet1. Returns counts."""
    today = today or date.today()
    rows = claims.read_sheet(path)
    jobs, stale, skipped = plan(rows, today)
    log.info("Courier pickup: tracking %d AWBs; left out %s", len(jobs), skipped)
    timings: dict[str, dict[str, float]] = {}
    started = time.monotonic()
    results = {r.awb: r for r in track_all(jobs, project_registry(), workers=workers, progress=False,
                                           timings=timings)}
    _record(jobs, stale, skipped, results)
    log.info("Courier pickup: tracked in %.0fs; by courier %s", time.monotonic() - started,
             {k: {"awbs": int(v["awbs"]), "failed": int(v["failed"]), "seconds": round(v["seconds"])}
              for k, v in sorted(timings.items())})

    wb = load_workbook(path)
    counts = {"tracked": len(results), PICKED: 0, NOT_PICKED: 0, CANCELLED: 0, FAILED: 0, NO_TRACKING: 0}
    for ws in master_engine.master_sheets(wb):          # Sheet1 and RETURN IN TRANSIT
        head = {str(c.value).strip(): c.column for c in ws[1] if c.value}
        for name in COLUMNS + FWD_COLUMNS:
            if name not in head:
                head[name] = ws.max_column + 1
                ws.cell(1, head[name], name).font = copy(ws.cell(1, 1).font)

        def put(row, name, value, head=head):
            cell = row[head[name] - 1]
            cell.value = value
            if isinstance(value, date):
                cell.number_format = "dd-mm-yyyy"

        for row in ws.iter_rows(min_row=2):
            if claims.is_received({k: row[c - 1].value for k, c in head.items() if k in
                                   ("OMSGURU STATUS", "MANUAL RETURN STATUS")}):
                continue
            awb = claims.txt(row[head["Return AWB No"] - 1].value)
            ajio = claims.txt(row[head["3PL Delivery Status"] - 1].value) if "3PL Delivery Status" in head else ""
            res = results.get(awb)
            if awb in stale:
                # not tracked today (old "not found"): what a "not found" again would write, AJIO's status decides
                put(row, "COURIER PICKUP", verdict(None, ajio))
                put(row, "PICKUP DATE", None)
            elif awb and (res is not None or not claims.txt(row[head["COURIER PICKUP"] - 1].value)):
                v = verdict(res, ajio)
                put(row, "COURIER PICKUP", v)
                put(row, "PICKUP DATE", pickup_date(res) if v == PICKED else None)
                put(row, "COURIER STATUS", (res.status_raw or res.status or res.error) if res else ajio)
                put(row, "COURIER UPDATED", as_date(res.last_update) if res else None)
            fwd = results.get(claims.txt(row[head["FWD AWB"] - 1].value)) if "FWD AWB" in head else None
            if fwd is not None:
                put(row, "FWD COURIER STATUS", fwd.status_raw or fwd.status or fwd.error)
                put(row, "FWD COURIER UPDATED", as_date(fwd.last_update))
            v = claims.txt(row[head["COURIER PICKUP"] - 1].value)
            if v in counts:
                counts[v] += 1
    master_engine.resave(wb, path)      # keeps the formulas' saved values
    log.info("Courier pickup: %s", counts)
    return counts
