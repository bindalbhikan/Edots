"""Morning reports batch (9:40 AM IST daily): the one time of day the bots ask the portals for the reports that take
a portal minutes to make, so the workings later in the day only read them and never wait for a portal (owner,
12 Dec 2026; docs/bots/reports.md).

Two parts, side by side:

* Myntra: the daily reports run (`myntra_reports.pipeline`, which ran at 9:30 AM by itself until 14 Dec 2026):
  the 30-day orders, returns and return deliveries, the listings and inventory snapshots and the SPF master's other
  windows, made as jobs on the partner portal (only the return delivery workbook is written). Its own Telegram
  message.
* Flipkart: the Orders report of the days the portal sale (5:30 PM) writes, asked for once, waited for and saved
  in AGENT WORK/FLIPKART/DAILY REPORTS (`core/daily_reports.py`). The portal sale only reads that file. Flipkart
  allows about 20 report requests a day: this is one; a second try of the batch asks for nothing again once the
  file is saved.

AJIO's reports are not here: they download at once (no queue), so their workings fetch them as they run. The
monthly reports stay with portal-reports (2nd, 15th) and the return analysis (10th, 15th).

A part that fails is named on Telegram and the run ends with exit 1 (the 12:30 PM second try runs only then); the
other part is still done. The workings that read a missing report run without it and name it.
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

PARTS = ("myntra", "flipkart")


def flipkart_orders(today: date) -> str:
    """The Flipkart Orders report of the portal sale's days, saved for it; what was done, in a few words."""
    from ..portal_sale.pipeline import live_days
    first, last = live_days(today)
    if daily_reports.have("FLIPKART", "orders", first, last):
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


def myntra_reports(args: argparse.Namespace) -> int:
    from ..myntra_reports import pipeline as mr
    return mr.run(argparse.Namespace(date=args.date, backfill_from=None, backfill_to=None,
                                     no_telegram=args.no_telegram))


def run(args) -> int:
    today = datetime.strptime(args.date, "%Y-%m-%d").date() + timedelta(days=1) if args.date else date.today()
    parts = [p for p in PARTS if not args.only or p == args.only]
    jobs = {"myntra": (myntra_reports, args), "flipkart": (flipkart_orders, today)}
    failed: list[str] = []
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
                                description="Morning reports batch: Myntra daily report jobs + Flipkart Orders saved")
    p.add_argument("--date", help="report day YYYY-MM-DD (default yesterday)")
    p.add_argument("--only", choices=PARTS, help="one part only")
    p.add_argument("--no-telegram", action="store_true", help="print the messages instead of sending them")
    return run_bot("Morning reports batch", p, run, argv)
