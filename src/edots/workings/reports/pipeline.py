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
  day: this is one; a second try of the batch asks for nothing again once the file is saved.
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

from ..core import daily_reports, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import num

log = logging.getLogger("bindal.reports")

PARTS = ("myntra", "flipkart", "ajio")
# the settings the windows read (myntra_spf._windows, ajio_spf.rtv_start / cn_start), for the Rust shadow
SETTINGS = ("MYNTRA_SPF_ORDER_DAYS", "RTV_REFRESH_DAYS", "CN_DAYS", "CN_MAX_DAYS")
_REC = rust_shadow.Recorder()       # this run's shadow recorder (the Myntra part runs beside it in a thread)


def _looked(portal: str, kind: str, first: date, last: date, saved: bool) -> None:
    """For the Rust shadow: the DAILY REPORTS file names the "already saved?" answer was worked out from, and the
    answer. Read again only when the shadow is on (one more Drive listing); never stops the run."""
    if not _REC.on:
        return
    try:
        folder = daily_reports._folder(portal)
        names = sorted(folder.children()) if folder else None
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: %s %s files not listed (%s)", portal, kind, exc)
        return
    _REC.add("looked", {"portal": portal, "kind": kind, "first": first, "last": last, "names": names,
                        "saved": saved})


def flipkart_orders(today: date) -> str:
    """The Flipkart Orders report of the portal sale's days, saved for it; what was done, in a few words."""
    from ..portal_sale.pipeline import live_days
    first, last = live_days(today)
    saved = daily_reports.have("FLIPKART", "orders", first, last)
    _looked("FLIPKART", "orders", first, last, saved)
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
        rtv_from, cn_from = report_windows(today, work / "master", _REC)
        rtv_from = min(rtv_from, chunks[0][0])
        _REC.put("ajio_from", {"returns": rtv_from, "credit notes": cn_from})
        client = None
        done = []

        def fetch(kind: str, first: date, last: date, windows) -> None:
            nonlocal client
            saved = daily_reports.covers("AJIO", kind, first, last)
            _looked("AJIO", kind, first, last, saved)
            if saved:
                done.append(f"AJIO {kind} {first:%d %b} to {last:%d %b} already saved")
                return
            client = client or clients.ajio()
            parts = []
            for i, (a, b, blob) in enumerate(windows(client)):
                path = work / f"{kind}-{i}.xlsx"
                path.write_bytes(blob)
                parts.append((a, b, path))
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


def run(args) -> int:
    global _REC
    _REC = rust_shadow.Recorder("reports")
    try:
        return _run(args)
    finally:
        if isinstance(_REC.data.get("looked"), list):   # the parts run side by side: one order for the bundle
            _REC.data["looked"].sort(key=lambda x: (x["portal"], x["kind"]))
        _REC.save()


def load_parts() -> None:
    """The parts' code, loaded here before they run side by side: on 15 Dec 2026 the Flipkart and AJIO parts first
    imported openpyxl at the same moment in two threads, its circular imports broke and neither was saved."""
    import openpyxl.styles  # noqa: F401

    from ..ajio_spf import pipeline as _ajio  # noqa: F401
    from ..myntra_reports import pipeline as _myntra  # noqa: F401
    from ..portal_sale import pipeline as _sale  # noqa: F401


def _run(args) -> int:
    today = datetime.strptime(args.date, "%Y-%m-%d").date() + timedelta(days=1) if args.date else date.today()
    parts = [p for p in PARTS if not args.only or p == args.only]
    _REC.put("today", today)
    _REC.put("parts", parts)
    _REC.settings(*SETTINGS)
    jobs = {"myntra": (myntra_reports, args), "flipkart": (flipkart_orders, today), "ajio": (ajio_reports, today)}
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
    _REC.put("failed", failed)
    if failed:
        alerts = [f for f in failed if not f.startswith("Myntra: some")]
        if alerts:
            msg = ("❌ <b>Morning reports batch: not every report was saved</b>\n<i>the workings that need one "
                   "run without it and name it</i>\n\n" + "\n".join(f"• {telegram.esc(f)}" for f in alerts))
            _REC.put("text", msg)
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
