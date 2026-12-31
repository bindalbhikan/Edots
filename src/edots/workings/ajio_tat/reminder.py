"""AJIO SLA reminder (owner, 31 Dec 2026): 30 minutes before AJIO's SLA time (2:30 PM for 3 PM), the orders due today that are
not processed yet, on Telegram.

  python run.py ajio-reminder

Only reads OMSGuru's order list; the TAT master, tickets and forms are not touched. Nothing to process = no message.
"""
from __future__ import annotations

import argparse
import logging
from collections import Counter
from datetime import datetime, timedelta

import polars as pl

from edots.portals.omsguru_orders import OPEN

from ..core import clients, telegram
from ..core.app import run_bot
from ..core.config import csv_list, num
from ..sale.oms_sales import order_lines
from .penalty import RATE
from .tat_engine import dispatch_deadlines

log = logging.getLogger("bindal.ajio_reminder")


def not_processed(lines: list[dict], channels: set[str], now: datetime) -> list[dict]:
    """AJIO's open lines (not ready to ship) whose SLA is today or passed, the oldest first, each with `due`: OMSGuru's SLA of the
    order, else the TAT rule's."""
    rows = [r for r in lines if str(r["channel"]) in channels and r["status"].strip().lower() in OPEN]
    if none := [r["order"] for r in rows if not r["ordered"]]:
        raise RuntimeError(f"OMSGuru gave no order time for {len(none)} open AJIO orders, their ship date is not known")
    if not rows:
        return []
    due = dispatch_deadlines(pl.DataFrame({"Order Time": [r["ordered"] for r in rows], "Courier": [None] * len(rows)},
                                          schema={"Order Time": pl.Datetime("us"), "Courier": pl.Utf8}))
    out = [{**r, "due": r["sla"] or d} for r, d in zip(rows, due)]
    return sorted((r for r in out if r["due"].date() <= now.date()), key=lambda r: (r["due"], r["ordered"]))


def message(rows: list[dict], now: datetime) -> list:
    esc = telegram.esc
    pieces = lambda rs: sum(int(r["qty"] or 1) for r in rs)  # noqa: E731
    today = [r for r in rows if r["due"].date() == now.date()]
    old = [r for r in rows if r["due"].date() < now.date()]
    out = ["⏰ <b>AJIO SLA reminder</b>"]
    if today:
        due = max(r["due"] for r in today)
        left = int((due - now).total_seconds() // 60)
        when = f"{left} minutes left" if left > 0 else "the SLA time has passed"
        out += [f"🔴 <b>{len(today)} orders not processed</b> · {pieces(today)} pieces", f"SLA {due:%I:%M %p} today, {when}".replace(" 0", " "),
                f"Penalty if they are not packed today: ₹{pieces(today) * RATE:,}"]
    if old:
        out += ["", f"⚠️ {len(old)} more from earlier ship dates still not processed · {pieces(old)} pieces"]
    out += ["", "Status: " + ", ".join(f"{esc(s)} {n}" for s, n in Counter(r["status"] for r in rows).most_common()), ""]
    listed = [f"• {esc(r['order'])} · {esc(", ".join(r["skus"]))} · ordered {r['ordered']:%d %b %I:%M %p}" for r in rows]
    table = [{"Order": r["order"], "SKU": ", ".join(r["skus"]), "Pieces": r["qty"], "Status": r["status"], "Ordered": r["ordered"], "SLA": r["due"]} for r in rows]
    return [*out, telegram.Listing("", listed, table, "Not processed")]


def run(args) -> int:
    now = datetime.now()
    days = [now.date() - timedelta(days=i) for i in range(int(num("SLA_ORDER_DAYS", 8)))]
    lines, _ = order_lines(clients.omsguru(), days)
    rows = not_processed(lines, set(csv_list("AJIO_CHANNEL_IDS", "57285,34958")), now)
    log.info("AJIO reminder: %d order lines read, %d AJIO lines due and not processed", len(lines), len(rows))
    if rows:
        telegram.send_report(message(rows, now), "AJIO_not_processed", dry=args.no_telegram)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py ajio-reminder", description="AJIO orders due today that are not processed yet")
    p.add_argument("--no-telegram", action="store_true", help="print the reminder instead of sending it")
    return run_bot("AJIO SLA reminder", p, run, argv)
