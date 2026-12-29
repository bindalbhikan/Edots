"""The yearly orders master (1:00 PM, daily): every order of a financial year on one line, a workbook for each portal (owner, 24 Dec 2026).

Each line says what happened to the order (cancelled before dispatch, RTO, delivered, customer return), whether the piece is back with
us, whether it is paid, its ticket and claim while the claim window is open, every amount, and the profit or loss against the product
cost. The SUMMARY sheet counts the same lines by order month. The rules are in rows.py, what is read in sources.py.

The current year is made every day, the year before it on Mondays too: its returns, payments and claims still move.
A portal that cannot be read is named and keeps its last file; the others are made. So does one read only in part, while its last file
has what is missing now (kept()). Nothing is sent to a portal.

Output: AGENT WORK/<PORTAL>/ORDERS MASTER/<PORTAL> ORDERS MASTER <YYYY-YY>.xlsx, the dashboard's Orders master page, and Telegram (with
--quiet only when something could not be read).
"""
from __future__ import annotations

import argparse
import logging
import re
import tempfile
from datetime import date, datetime
from pathlib import Path

import polars as pl

from ..ajio_spf.claims import Rules
from ..business_report import pipeline as report
from ..business_report import pnl
from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core.drive import agent_folder
from ..core.tables import read_excel_text
from ..return_recon.recon import grace_days
from . import rows, sources, workbook

log = logging.getLogger("bindal.orders_master")

FOLDER = "ORDERS MASTER"
PORTALS = tuple(sources.LINES)
FIRST_YEAR = rows.year_of(min(report.START.values()))       # the oldest year PORTAL REPORTS has
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
NAMES = {"MYNTRA": "Myntra", "FLIPKART": "Flipkart", "AJIO": "AJIO"}
KEEP_DAYS = 2               # so long a file with data this run could not read stays, before one without it takes its place
# the notes that say a part of the orders, their payments or our side of them is missing
HOLES = ("only the saved months", "no settlements of", "no payments of", "GRN lines were not read", "SPF master not read", f"{sources.RECON} not read")


def file_name(portal: str, year: int) -> str:
    return f"{portal} ORDERS MASTER {rows.year_name(year)}.xlsx"


def years_of(text: str, today: date) -> list[int]:
    """The financial years to make, oldest first. "": this one, and on a Monday the one before it; "all": every one; else 2025-26, ..."""
    now = rows.year_of(today)
    if not text.strip():
        return [y for y in (now - 1, now) if y == now or (today.weekday() == 0 and y >= FIRST_YEAR)]
    if text.strip().lower() == "all":
        return list(range(FIRST_YEAR, now + 1))
    out = []
    for part in text.replace(",", " ").split():
        year = int(part[:4]) if re.fullmatch(r"\d{4}-\d\d", part) else None
        if year is None or part != rows.year_name(year) or not FIRST_YEAR <= year <= now:
            raise ValueError(f"not a year of ours: {part!r} (use {rows.year_name(FIRST_YEAR)} to {rows.year_name(now)}, or all)")
        out.append(year)
    return sorted(set(out))


def rules(portal: str) -> list[tuple[str, str]]:
    """What the words of the sheets mean, for the NOTES sheet."""
    window, bot = rows.recon.claim_days(portal), Rules()
    out = [("SCENARIO", "Cancelled before dispatch, RTO (came back undelivered, or was cancelled after pickup), delivered, customer return. In transit: not finished yet; OUR STATUS says whether it is still with us (to dispatch), in the portal's own warehouse (SJIT, FBM, FBF) or with the courier."),
           ("OUR STATUS", f"Received: the warehouse booked the piece in (GRN), or the portal master says so. Not received: delivered back "
                          f"by the portal over {grace_days()} days ago, or made over {rows.BACK_DAYS} days ago, and no booked piece can be it. Not known: a piece of its SKU was booked in with no "
                          "order id or AWB in those days, or too many pieces of those days were, or it is older than the GRN lines we have. Piece back with us: booked in, though the portal still calls the order delivered or on its way. "
                          f"Lost with courier: it went out over {rows.lost_days(portal)} days before the last payment read, and the portal has not called it delivered, cancelled or returned. The courier is asked first: one it delivered, brought back or still moves is not called lost."),
           ("PROFIT / LOSS", "Net received from the portal, less the product cost of a piece that is gone (delivered, not received, lost with the courier or not picked up). A piece that is "
                             "back costs nothing. Empty: the money is not final yet (pending), or the style has no cost in the MasterSheet. A return of which nobody knows whether it is back counts no cost."),
           ("NET RECEIVED", "What the portal paid for the order after its fees and taxes, and after what it took back. The single fees, dates and ids of an order are in the "
                            "business report's RAW DATA."),
           ("PRODUCT COST", "The MasterSheet's COST of today, also for older orders.")]
    if window is not None:
        out.append(("CLAIM WINDOW", f"{NAMES[portal]} takes a payment claim within {window} days of the settlement." + (
            f" A lost return: {sources.MYNTRA_WINDOW['delivered']} days after it was delivered back to us, else {sources.MYNTRA_WINDOW['from']} to "
            f"{sources.MYNTRA_WINDOW['to']} days after it was made." if portal == "MYNTRA" else " A lost return: counted from the settlement that took the money back.")))
    else:
        out.append(("CLAIM WINDOW", f"{NAMES[portal]} has no last date we know of for a payment claim, so one not raised yet is always {rows.CLAIM_NOW}. A lost return is "
                    f"claimed from {bot.dispute_after} days after AJIO delivered it back, else {bot.transit_after} to {bot.transit_max} days after it was made (the SPF bot's days)."))
    if portal == "FLIPKART":
        out.append(("TICKETS", "Flipkart's tickets are in no file of ours yet, so there is no column for them. The claim money it paid is shown."))
        out.append(("SALE VALUE", "Flipkart shows it with the settlement, so it is empty until the order is settled."))
    if portal == "AJIO":
        out.append(("CLAIM STATUS", "AJIO's ledger does not say which payment is a claim's, so a ticket AJIO closed is shown as closed, not as paid."))
    return out


def figures(summary: pl.DataFrame) -> dict[str, float]:
    return dict(summary.select("PARTICULAR", "TOTAL").iter_rows())


def make(portal: str, years: list[int], today: date, work: Path, notes: list[str], master: pl.DataFrame,
         costs: tuple[dict[str, float], str]) -> dict[int, tuple[Path, pl.DataFrame]]:
    """The portal's workbooks: year -> (file, its summary)."""
    dest = work / portal.lower()
    dest.mkdir(parents=True, exist_ok=True)
    lines = sources.LINES[portal](date(years[0], 4, 1), today, dest, notes, master)
    ours = sources.ours(portal, today, dest, notes)
    d = rows.build(portal, sources.by_couriers(portal, lines.raw, today, notes), today, masters=ours.masters, register=ours.register, first_grn=ours.first_grn, tickets=ours.tickets,
                   costs=costs[0], behind=lines.behind, stale=lines.stale, looked=ours.looked)
    out = {}
    for year in years:
        mine = d.filter(pl.col("ORDER MONTH").is_between(date(year, 4, 1), date(year + 1, 3, 1)))
        if not mine.height:
            log.info("%s: no order of %s", portal, rows.year_name(year))
            continue
        summary = rows.summary(portal, mine)
        about = [("MADE ON", f"{today:%d %b %Y}"), ("ORDERS", f"{mine['ORDER DATE'].min():%d %b %Y} to {mine['ORDER DATE'].max():%d %b %Y}"),
                 ("PAYMENTS", f"Read to {d['PAY DATE'].max():%d %b %Y}" if d["PAY DATE"].max() else "None read"),
                 *(("LEFT OUT", n) for n in notes), *rules(portal), ("COSTS READ", costs[1])]
        if unread := rows.unread(portal, mine):
            about.append(("PAYMENT NOT KNOWN", unread))
        if silent := rows.unseen(mine):
            about.append(("LOST, NOT CONFIRMED", f"The courier has no record (any more) of {len(silent)} orders called lost, so only the portal's silence says it. "
                                                 f"Look at them on the portal before a claim: {', '.join(silent[:30])}"))
        path = workbook.write(output_dir("orders_master") / file_name(portal, year), summary, rows.orders(portal, mine), about)
        f = figures(summary)
        log.info("%s %s: %d lines, %d orders, net profit %.0f, %.1f MB", portal, rows.year_name(year), mine.height, f["TOTAL ORDERS"],
                 f["NET PROFIT / LOSS"], path.stat().st_size / 1e6)
        for section, name, *_, total in summary.iter_rows():
            log.info("  %-14s %-46s %14s", section, name, f"{total:,.0f}")
        out[year] = (path, summary)
    if not out:
        raise RuntimeError("no order of " + ", ".join(map(rows.year_name, years)))
    return out


def dashboard_data(portal: str, year: int, today: date, summary: pl.DataFrame, notes: list[str], files: list[dict]) -> dict:
    return {"portal": portal, "date": today, "year": rows.year_name(year), "months": summary.columns[2:-1],
            "rows": [{"section": r[0], "name": r[1], "money": rows.is_money(r[0], r[1]), "values": r[2:-1], "total": r[-1]} for r in summary.iter_rows()],
            "notes": notes, "files": files}


def saved_files(folder, portal: str) -> list[dict]:
    """The portal's yearly files in Drive, the newest year first."""
    name = re.compile(rf"{portal} ORDERS MASTER (\d{{4}}-\d\d)\.xlsx")
    found = [(m[1], f["id"]) for n, f in folder.children().items() if (m := name.fullmatch(n))]
    return [{"year": year, "file": f"https://drive.google.com/file/d/{i}/view"} for year, i in sorted(found, reverse=True)]


def holes(notes: list[str]) -> dict[str, str]:
    """What is missing (without the reason and the day, so two runs can be compared) -> its note."""
    return {re.split(r"[,(]", n)[0].strip(): n for n in notes if any(h in n for h in HOLES)}


def kept(folder, name: str, notes: list[str], today: date, work: Path) -> list[str]:
    """The notes on what this run could not read and the file on Drive has: that file stays, for KEEP_DAYS. On 29 Dec 2026 a run in which
    Myntra gave no report for MAIN wrote its file, without MAIN's 5,710 orders of December, over the full one of half an hour before."""
    if not (missing := holes(notes)) or name not in folder.children():
        return []
    about = read_excel_text(folder.download(name, work / "on_drive" / name), "NOTES").select("ABOUT", "NOTE").rows()
    if (today - datetime.strptime(dict(about)["MADE ON"], "%d %b %Y").date()).days > KEEP_DAYS:
        return []
    there = holes([note for word, note in about if word == "LEFT OUT"])
    return [note for what, note in missing.items() if what not in there]


def message(made: dict[str, dict[int, pl.DataFrame]], links: dict[tuple[str, int], str], failed: dict[str, str], notes: dict[str, list[str]],
            today: date) -> str:
    lines = [f"📒 <b>Orders master · {today:%d %b}</b>"]
    n = lambda v: f"{v or 0:,.0f}"  # noqa: E731
    for portal, years in made.items():
        for year, summary in years.items():
            f = figures(summary)
            lost = (f.get("RTO NOT RECEIVED") or 0) + (f.get("RETURN NOT RECEIVED") or 0) + (f.get(rows.LOST) or 0)
            net = f["NET PROFIT / LOSS"]
            head = f"{NAMES[portal]} {rows.year_name(year)}"
            link = links.get((portal, year))
            lines += ["", f'<b><a href="{link}">{head}</a></b>' if link else f"<b>{head}</b>",
                      f"{n(f['TOTAL ORDERS'])} orders: {n(f[rows.DELIVERED])} delivered, {n(f[rows.RETURN])} customer return, {n(f[rows.RTO])} RTO, "
                      f"{n(f[rows.CANCELLED])} cancelled, {n(f[rows.TRANSIT])} in transit",
                      f"Not received back: {n(lost)} ({n(f.get(rows.MISSING_HERE))} delivered back, not in the ERP) · unpaid: {n(f['DELIVERED: ' + rows.UNPAID])}",
                      f"To claim now: {n(f['TO CLAIM NOW: PAYMENT (PIECES)'])} for payment, {n(f['TO CLAIM NOW: NOT RECEIVED (PIECES)'])} not received",
                      f"Net {'profit' if net >= 0 else 'loss'} on finished orders: ₹{abs(net):,.0f}"]
    lines += ["", *(f"⚠️ {NAMES[p]} not read, its last file stays: {telegram.esc(why)}" for p, why in failed.items()),
              *(f"⚠️ {telegram.esc(x)}" for of in notes.values() for x in of)]
    return "\n".join(lines).strip()


def run(args) -> int:
    today = date.today()
    years = years_of(args.year, today)
    portals = [p for p in PORTALS if not args.portal or p in args.portal.upper().replace(",", " ").split()]
    if not portals:
        raise ValueError(f"no such portal: {args.portal!r} (use {', '.join(PORTALS)})")
    work = Path(tempfile.mkdtemp(prefix="orders_master_"))
    master, costs = report.master_sheet(), pnl.costs(work)
    if not costs[0]:
        raise RuntimeError(costs[1])        # every order would be without a cost: the last files stay
    made: dict[str, dict[int, pl.DataFrame]] = {}
    links: dict[tuple[str, int], str] = {}
    failed: dict[str, str] = {}
    notes: dict[str, list[str]] = {}
    for portal in portals:
        mine = notes.setdefault(portal, [])
        try:
            files = make(portal, years, today, work, mine, master, costs)
            if not args.no_upload:
                folder = agent_folder(portal, FOLDER, create=True)
                if gone := [n for path, _ in files.values() for n in kept(folder, path.name, mine, today, work)]:
                    mine.clear()                    # they are of a file nobody gets
                    raise RuntimeError("; ".join(dict.fromkeys(gone)))
                for year, (path, _) in files.items():
                    links[portal, year] = f"https://drive.google.com/file/d/{folder.put(path, XLSX)}/view"     # type: ignore[union-attr]
                newest = max(files)
                if newest == rows.year_of(today):
                    dashboard.publish(f"orders_master_{portal.lower()}",
                                      dashboard_data(portal, newest, today, files[newest][1], mine, saved_files(folder, portal)))
            made[portal] = {year: summary for year, (_, summary) in files.items()}
        except Exception as exc:  # noqa: BLE001 - the other portals still count; this one is named
            log.exception("%s: the orders master was not made", portal)
            failed[portal] = sources.why(exc)
    text = message(made, links, failed, notes, today)
    if args.no_telegram:
        print(text)
    elif failed or any(notes.values()) or not args.quiet:
        telegram.send(text)
    if failed:
        raise RuntimeError(f"not made: {', '.join(failed)}")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py orders-master", description="Every order of a financial year on one line, a workbook for each portal")
    p.add_argument("--year", default="", help="2026-27 (several: 2025-26,2026-27) or all; empty: this year, on Mondays the last one too")
    p.add_argument("--portal", default="", help="MYNTRA, FLIPKART, AJIO; empty: all of them")
    p.add_argument("--quiet", action="store_true", help="on Telegram only what could not be read")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    p.add_argument("--no-upload", action="store_true", help="a trial: Drive and the dashboard keep the last files")
    return run_bot("Orders master", p, run, argv, key="orders_master")
