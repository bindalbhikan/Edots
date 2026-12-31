"""SLA reminder (owner, 31 Dec 2026): every portal's pending orders on Telegram, 30 minutes before that portal's SLA.

  python run.py sla-reminder

Each order carries its own SLA (OMSGuru's SLA Date, Myntra's pack-by time from the Seller API). The runs are 30 minutes before the
times the portals use (SLOTS); an SLA that would have less than 30 minutes at the next run is already in this one. Only reads; nothing
pending = no message. The SLA warning at 12 PM and 3 PM (pipeline.py) is the whole day's list.
"""
from __future__ import annotations

import argparse
import logging
from collections import Counter
from datetime import datetime, time, timedelta

from edots.portals.omsguru_orders import OPEN

from ..ajio_tat.penalty import RATE
from ..core import clients, telegram
from ..core.app import run_bot
from ..core.config import num
from ..morning.pipeline import channel_line
from ..sale.oms_sales import order_lines
from .pipeline import myntra_from_api

log = logging.getLogger("bindal.sla_reminder")

# IST, the same times as worker.js SCHEDULE: before 12:00 (Myntra), 14:00 (Myntra FMCC, Nykaa, Amazon Flex, Cocoblu), 15:00 (AJIO,
# Myntra EXIM), 16:00 (Flipkart), 23:59 (Meesho)
SLOTS = (time(11, 30), time(13, 30), time(14, 30), time(15, 30), time(23, 30))
NOTICE = timedelta(minutes=30)
JUST_PASSED = timedelta(minutes=20)         # a run that started late still says it


def until(now: datetime) -> datetime:
    """SLAs before this are in this run: they would have less than NOTICE at the next one."""
    soon = now + timedelta(minutes=10)      # a run started by hand just before a slot
    later = [datetime.combine(now.date() + timedelta(days=d), t) for d in (0, 1) for t in SLOTS]
    return next(t for t in later if t > soon) + NOTICE


def pending(lines: list[dict], now: datetime) -> tuple[list[dict], list[dict], int]:
    """(due in this run, SLA passed before it, open lines without an SLA); not ready to ship ones only, by SLA."""
    rows = [r for r in lines if r["status"].strip().lower() in OPEN]
    known = sorted((r for r in rows if r["sla"]), key=lambda r: (r["sla"], str(r["channel"]), r["ordered"] or r["sla"]))
    return ([r for r in known if now - JUST_PASSED <= r["sla"] < until(now)], [r for r in known if r["sla"] < now - JUST_PASSED], len(rows) - len(known))


def left(sla: datetime, now: datetime) -> str:
    mins = round((sla - now).total_seconds() / 60)
    return "SLA passed" if mins <= 0 else f"{mins} min left" if mins < 60 else f"{mins // 60} h {mins % 60:02d} min left"


def message(due: list[dict], over: list[dict], names: dict[str, str], now: datetime, notes: list[str]) -> list:
    esc = telegram.esc
    portal = lambda r: channel_line(names.get(r["channel"], r["channel"]))  # noqa: E731
    # OMSGuru's [(SKU, qty)], the Seller API's one SKU
    skus = lambda r: r["skus"] if isinstance(r["skus"], str) else ", ".join(s if q == 1 else f"{s} x{q}" for s, q in r["skus"])  # noqa: E731
    at = lambda t: f"{t:%I:%M %p}".lstrip("0")  # noqa: E731
    groups: dict[tuple, list[dict]] = {}
    for r in due:
        groups.setdefault((r["sla"], portal(r)), []).append(r)
    late = Counter(portal(r) for r in over)
    out, listed, table = [f"⏰ <b>Pending orders · {at(now)}</b>", f"<i>{len(due)} orders not ready to ship, SLA close</i>", ""], [], []
    for (sla, name), rows in groups.items():
        pieces = sum(int(r["qty"] or 1) for r in rows)
        out.append(f"🔴 <b>{esc(name)}</b>: {len(rows)} orders · {pieces} pieces\n     SLA {at(sla)}, {left(sla, now)}"
                   + (f" · penalty ₹{pieces * RATE:,}" if "AJIO" in name.upper() else ""))
        listed += ["", f"<b>{esc(name)}</b> · SLA {at(sla)}", *(f"• {esc(r['order'])} · {esc(skus(r))} · {esc(r['status'])}" for r in rows)]
        table += [{"Portal": name, "Order": r["order"], "SKU": skus(r), "Pieces": r["qty"], "Status": r["status"], "Ordered": r["ordered"], "SLA": r["sla"]} for r in rows]
    if older := [f"{esc(n)} {late[n]}" for n in dict.fromkeys(n for _, n in groups) if late[n]]:
        out += ["", f"⚠️ SLA already passed, still pending: {', '.join(older)}"]
    return [*out, telegram.Listing("", listed, table, "Pending orders"), "", *(f"<i>{esc(n)}</i>" for n in notes)]


def run(args) -> int:
    now = datetime.now()
    days = [now.date() - timedelta(days=i) for i in range(int(num("SLA_ORDER_DAYS", 8)))]
    client, notes = clients.omsguru(), []
    lines, names = order_lines(client, days)
    lines = myntra_from_api(client, lines, days[-1], now, notes)
    due, over, unknown = pending(lines, now)
    if unknown:
        notes.append(f"{unknown} pending orders have no SLA in OMSGuru, not in this list")
    log.info("SLA reminder: %d order lines read, %d pending with the SLA before %s, %d passed, %d without an SLA",
             len(lines), len(due), until(now), len(over), unknown)
    if due:
        telegram.send_report(message(due, over, names, now, notes), "Pending_orders", dry=args.no_telegram)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py sla-reminder", description="Every portal's pending orders, 30 minutes before its SLA")
    p.add_argument("--no-telegram", action="store_true", help="print the reminder instead of sending it")
    return run_bot("SLA reminder", p, run, argv)
