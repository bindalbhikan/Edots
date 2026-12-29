"""Morning reports batch (9 AM IST daily): the one time of day the bots ask the portals for reports, so every
working later in the day only reads them and never asks a portal for a fresh one: the data is the same, asking
again only spends time (owner, 12 and 14 Dec 2026; docs/bots/reports.md).

Three parts, side by side:

* Myntra: the daily reports run (`myntra_reports.pipeline`, which ran at 9:30 AM by itself until 14 Dec 2026):
  the 30-day orders, returns and return deliveries, the listings and inventory snapshots and the SPF master's other
  windows, made as jobs on the partner portal (only the return delivery workbook is written), plus at most one
  older order month the Myntra SPF master still lacks. Its own Telegram message.
* Flipkart: the Orders report of the days the portal sale (5:30 PM) writes, asked for once, waited for and saved
  in AGENT WORK/FLIPKART/DAILY REPORTS (`core/daily_reports.py`). Flipkart allows about 20 report requests a
  day: this is one, and the Returns reports of the last 135 days, 45 days a file, for the order and the return
  reconciliation (11:30 AM, 9 PM) three more; a second try of the batch asks for nothing again once a file is saved.
* AJIO: the returns (RTV) and credit note reports of the AJIO SPF master's windows and the order reports of the
  portal sale's days, saved in AGENT WORK/AJIO/DAILY REPORTS for AJIO SPF (10 AM) and the portal sale.

Left live on purpose: the AJIO TAT order report (6 PM; its pickup times change during the day, a 9 AM file would
raise wrong "pickup not done" tickets), the live API reads (Myntra Ads, ERP, OMSGuru, listings pages, tickets)
and the monthly reports (portal-reports on the 2nd and 15th, the return analysis on the 10th and 15th).

A part that fails is named on Telegram and the run ends with exit 1 (the 12:30 PM second try runs only then); the
other parts are still done. The workings that read a missing report leave it out and name it, never show 0.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import daily_reports, telegram
from ..core.app import run_bot
from ..core.config import num

log = logging.getLogger("bindal.reports")

PARTS = ("myntra", "flipkart", "ajio")


def flipkart_orders(today: date) -> str:
    """The Flipkart Orders report of the portal sale's days, saved for it; what was done, in a few words."""
    from ..portal_sale.pipeline import live_days
    first, last = live_days(today)
    saved = daily_reports.have("FLIPKART", "orders", first, last)
    if saved:
        log.info("Flipkart Orders %s..%s already saved today", first, last)
        return f"Flipkart Orders {first:%d %b} to {last:%d %b} already saved"
    from ..core import clients
    fk = clients.flipkart()
    name, data = fk.report("Orders", first, last, int(num("FLIPKART_REPORT_WAIT_MINUTES", 45)))
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / Path(name).name
        path.write_bytes(data)
        saved = daily_reports.save("FLIPKART", "orders", first, last, path)
    return f"Flipkart Orders {first:%d %b} to {last:%d %b} saved ({saved})"


RETURN_DAYS = 45        # a file; the return analysis asks for as many
RETURN_FILES = 3        # a return can still be open while the order reconciliation follows its order: 120 days


def flipkart_returns(today: date) -> str:
    """The Flipkart Returns reports of the last RETURN_DAYS days and of the windows before them, RETURN_FILES in all, saved for the return
    reconciliation (9 PM) and the order reconciliation (11:30 AM). Without the older ones a return that came back late stayed "open" as its month's file
    had it. An older one failing leaves the others saved, and is raised."""
    windows = [(today - timedelta(days=RETURN_DAYS * n), today - timedelta(days=RETURN_DAYS * (n - 1) + 1)) for n in range(1, RETURN_FILES + 1)]
    words = f"Flipkart Returns {windows[-1][0]:%d %b} to {windows[0][1]:%d %b}"
    todo = [w for w in windows if not daily_reports.have("FLIPKART", "returns", *w)]
    if not todo:
        return f"{words} already saved"
    from ..core import clients
    client, wait = clients.flipkart(), int(num("FLIPKART_REPORT_WAIT_MINUTES", 45))
    parts, lost = [], []
    with tempfile.TemporaryDirectory() as tmp:
        for first, last in todo:
            try:
                name, data = client.report("Returns", first, last, wait)
            except Exception as exc:
                if not parts:
                    raise
                log.exception("Flipkart Returns %s to %s", first, last)
                lost.append(f"the returns of {first:%d %b} to {last:%d %b} not saved: {str(exc)[:150]}")
                continue
            path = Path(tmp) / f"{first}_{Path(name).name}"
            path.write_bytes(data)
            parts.append((first, last, path))
        saved = daily_reports.save_set("FLIPKART", "returns", parts, windows)
    if lost:
        raise RuntimeError("; ".join(lost))
    return f"{words} saved ({', '.join(saved)})"


def flipkart_reports(today: date) -> str:
    """Both Flipkart reports; one that fails does not stop the other, and is raised once both were tried."""
    done, failed = [], []
    for one in (flipkart_orders, flipkart_returns):
        try:
            done.append(one(today))
        except Exception as exc:  # noqa: BLE001 - named in the batch's message
            log.exception("%s failed", one.__name__)
            failed.append(f"{one.__name__.removeprefix('flipkart_')}: {str(exc)[:200]}")
    if failed:
        raise RuntimeError("; ".join(failed))
    return "; ".join(done)


def up_to(parts: list, last: date, days: int = 7) -> list:
    """AJIO answers "No records found" for a window that has only just begun, and no file comes for it: the newest file then
    holds every record up to `last`, and its name says so. Until 24 Dec 2026 those days looked like a report that was not
    saved, and the AJIO SPF run stopped raising tickets. A longer gap, or one between two files, stays open and is named."""
    if parts and timedelta(0) < last - parts[-1][1] <= timedelta(days=days):
        parts = [*parts[:-1], (parts[-1][0], last, parts[-1][2])]
    return parts


def ajio_reports(today: date) -> str:
    """AJIO's returns and credit note reports (the AJIO SPF master's windows, to today) and order reports (the
    portal sale's days), saved; what was done, in a few words. A kind already saved for its days is not asked
    for again (the 12:30 PM second try)."""
    from ..ajio_spf.pipeline import report_windows
    from ..portal_sale.pipeline import live_chunks
    from ..core import clients
    chunks = live_chunks(today)
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        rtv_from, cn_from = report_windows(today, work / "master")
        rtv_from = min(rtv_from, chunks[0][0])
        client = None
        done = []

        def fetch(kind: str, first: date, last: date, windows) -> None:
            nonlocal client
            saved = daily_reports.covers("AJIO", kind, first, last)
            if saved:
                done.append(f"AJIO {kind} {first:%d %b} to {last:%d %b} already saved")
                return
            client = client or clients.ajio()
            parts = []
            for i, (a, b, blob) in enumerate(windows(client)):
                path = work / f"{kind}-{i}.xlsx"
                path.write_bytes(blob)
                parts.append((a, b, path))
            parts = up_to(parts, last)
            daily_reports.save_set("AJIO", kind, parts)
            done.append(f"AJIO {kind} {first:%d %b} to {last:%d %b} saved ({len(parts)} files)")

        fetch("returns", rtv_from, today, lambda c: c.rtv_reports(rtv_from, today))
        fetch("credit notes", cn_from, today, lambda c: c.credit_note_reports(cn_from, today))
        first, last = chunks[0][0], chunks[-1][1]
        fetch("orders", first, last, lambda c: [(a, b, c.order_report_or_empty(a, b)) for a, b in chunks])
    return "; ".join(done)


def myntra_reports(args: argparse.Namespace) -> int:
    from ..myntra_reports import pipeline as mr
    return mr.run(argparse.Namespace(date=args.date, backfill_from=None, backfill_to=None,
                                     no_telegram=args.no_telegram))


def load_parts() -> None:
    """The parts' code, loaded here before they run side by side: on 15 Dec 2026 the Flipkart and AJIO parts first
    imported openpyxl at the same moment in two threads, its circular imports broke and neither was saved."""
    import openpyxl.styles  # noqa: F401

    from ..ajio_spf import pipeline as _ajio  # noqa: F401
    from ..myntra_reports import pipeline as _myntra  # noqa: F401
    from ..portal_sale import pipeline as _sale  # noqa: F401


def run(args) -> int:
    today = datetime.strptime(args.date, "%Y-%m-%d").date() + timedelta(days=1) if args.date else date.today()
    parts = [p for p in PARTS if not args.only or p == args.only]
    jobs = {"myntra": (myntra_reports, args), "flipkart": (flipkart_reports, today), "ajio": (ajio_reports, today)}
    failed: list[str] = []
    load_parts()
    with ThreadPoolExecutor(max_workers=len(parts)) as pool:
        running = {p: pool.submit(jobs[p][0], jobs[p][1]) for p in parts}
    for part, future in running.items():
        try:
            got = future.result()
        except Exception as exc:  # noqa: BLE001 - the other part is still done; this one is named
            log.exception("%s reports failed", part)
            failed.append(f"{part.title()}: {str(exc)[:300]}")
            continue
        if part == "myntra":
            if got:
                failed.append("Myntra: some daily reports were not made (see the Myntra daily reports message)")
        else:
            log.info("%s", got)
    if failed:
        alerts = [f for f in failed if not f.startswith("Myntra: some")]
        if alerts:
            msg = ("❌ <b>Morning reports batch: not every report was saved</b>\n<i>the workings that need one "
                   "run without it and name it</i>\n\n" + "\n".join(f"• {telegram.esc(f)}" for f in alerts))
            print(msg) if args.no_telegram else telegram.send(msg)
        return 1
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py reports",
                                description="Morning reports batch: every report the workings read (Myntra, Flipkart, AJIO)")
    p.add_argument("--date", help="report day YYYY-MM-DD (default yesterday)")
    p.add_argument("--only", choices=PARTS, help="one part only")
    p.add_argument("--no-telegram", action="store_true", help="print the messages instead of sending them")
    return run_bot("Morning reports batch", p, run, argv)
