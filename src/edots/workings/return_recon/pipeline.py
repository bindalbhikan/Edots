"""Return reconciliation (9 PM daily, owner 24 Dec 2026): the returns a portal calls delivered to us that the warehouse never
booked in, for every portal, in AGENT WORK/RETURN RECON/RETURN RECONCILIATION.xlsx, on Telegram and on the dashboard.

It runs after the 8 PM ERP to OMSGuru run, whose sheet is the register of what came in. A return in no register is asked for once
in OMSGuru before it is called missing. It only reads: no claim is raised and nothing is written on a portal or in OMSGuru.

A portal whose source failed is named and has no figures that day; its open returns of the last run stay in the workbook.
"""
from __future__ import annotations

import argparse
import logging
from collections.abc import Callable, Iterable
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import clients, dashboard, telegram
from ..core.app import run_bot
from ..core.config import num, output_dir
from ..core.drive import XLSX, agent_folder, spf_master
from . import recon, sources
from .recon import CHECK, LOST, MISSING, OMS_ONLY, SHORT, WAITING, Return

log = logging.getLogger("bindal.return_recon")

FOLDER = "RETURN RECON"
FILE = "RETURN RECONCILIATION.xlsx"
MASTER = "SPF master"                                        # a source that asked OMSGuru itself and holds every return
KEPT = "NOT RECEIVED"                                        # its sheet names, also read back by the next run
SHEETS = {KEPT: (MISSING, SHORT, LOST), "BOOK IN ERP": (OMS_ONLY,), "TO CHECK": (CHECK,), "WAITING": (WAITING,)}
FOUND = "NO ORDER ID IN ERP"                                  # received; the orders master reads it (sources.looked), the next run does not
ON_PAGE = 300                                                # rows sent to the dashboard; the workbook has all


def flipkart_files(today: date, work: Path, days: int = 90) -> list[Path]:
    """The Returns reports, oldest first: the months saved in PORTAL REPORTS, then the 9 AM batch's files of the last `days` days; the newest must be there."""
    from ..core import daily_reports, portal_reports
    saved = daily_reports.read("FLIPKART", "returns", today - timedelta(days=days), today - timedelta(days=1), work)
    if saved.through is None or saved.through < today - timedelta(days=2):
        raise RuntimeError("the 9 AM batch saved no Returns report" + (f" after {saved.through:%d %b}" if saved.through else ""))
    files = []
    for back in (3, 2, 1, 0):
        month = months_back(today, back)
        files += portal_reports.load("FLIPKART", month, "return", work)
    return [*files, *[f.path for f in reversed(saved.files)]]


def months_back(day: date, n: int) -> date:
    months = day.year * 12 + day.month - 1 - n
    return date(months // 12, months % 12 + 1, 1)


def ask_omsguru(client, returns: list[Return]) -> None:
    """The returns with no GRN piece, looked up in OMSGuru: received there = to book in the ERP; a lookup that failed =
    to check. The SPF masters asked OMSGuru for theirs already."""
    from ..portals.omsguru_returns import ReturnLookup
    asked = [r for r in returns if not r.source.endswith(MASTER) and r.status in (MISSING, SHORT, WAITING)]
    if not asked:
        return
    if client is None:
        for r in asked:
            if r.status != WAITING:
                r.status, r.note = CHECK, "OMSGuru could not be asked"
        return
    by_id = {id(r): r for r in asked}
    found, failed = ReturnLookup(client).lookup_many(
        [{"id": k, "return_awb": r.return_awb, "forward_awb": r.forward_awb, "order_id": r.order, "sku": r.sku, "ours": r.ours}
         for k, r in by_id.items()])
    for ask, got in found:
        r = by_id[ask["id"]]
        if got["received_row"]:
            r.status, r.note = OMS_ONLY, f"OMSGuru: {got['status']} {got['received_row']['Received On']:%d-%m-%Y}"
        elif got["status"]:
            r.note = f"OMSGuru: {got['status']}"
        elif r.status != WAITING:       # the order is there, the item is not: nobody can say it never came
            r.status, r.note = CHECK, "OMSGuru has this order without this SKU"
    for ask in failed:
        r = by_id[ask["id"]]
        if r.status != WAITING:
            r.status, r.note = CHECK, "OMSGuru lookup failed"


def flipkart_paid(returns: list[Return], today: date, work: Path, notes: list[str]) -> None:
    """Flipkart's returns whose claim it has paid already, by its ORDERS MASTER of this financial year and the one before (1 PM): settled."""
    from ..orders_master import pipeline as orders, rows
    mine = [r for r in returns if r.portal == sources.FLIPKART]
    if not mine:
        return
    folder, year = agent_folder("FLIPKART", orders.FOLDER), rows.year_of(today)
    names = [orders.file_name("FLIPKART", y) for y in (year - 1, year)]
    files = [p for name in names if folder and (p := folder.download(name, work / name))]
    if not files:
        raise RuntimeError("Flipkart's ORDERS MASTER not found")
    paid = recon.claims_paid(mine, sources.flipkart_claims(files))
    if paid:
        notes.append(f"Flipkart: {len(paid)} returns that never came are not listed, Flipkart paid their claim (₹{sum(paid):,.2f})")


def fill_skus(returns: list[Return], today: date, work: Path) -> None:
    """The SKU of Myntra's returns, which the SPF master does not have: from the return reports saved in PORTAL REPORTS. One of a month
    not saved yet stays without."""
    from ..core import portal_reports
    from ..core.tables import clean_id, pcol, read_text_csv
    bare = [r for r in returns if r.portal.startswith("Myntra") and not r.sku]
    if not bare:
        return
    first = min((r.delivered for r in bare if r.delivered), default=today)
    skus: dict[str, str] = {}
    for back in range(min(12, (today.year - first.year) * 12 + today.month - first.month + 2) + 1):
        for file in portal_reports.load("MYNTRA", months_back(today, back), "return", work):
            df = read_text_csv(file)
            for line, sku in df.select(pcol(df, "order_line_id").alias("a"), pcol(df, "seller_sku_code").alias("b")).iter_rows():
                skus.setdefault(clean_id(line), str(sku or "").strip())
    for r in bare:
        r.sku = skus.get(r.item, "")
    log.info("Myntra: the SKU of %d of %d returns found in the saved return reports", sum(bool(r.sku) for r in bare), len(bare))


def last_open(path: Path | None) -> list[Return]:
    """The open returns of the last workbook."""
    from ..core.tables import read_excel_text, sheet_names
    if path is None:
        return []
    have = sheet_names(path)
    return [recon.from_row(d) for name in SHEETS if name in have
            for d in read_excel_text(path, name).iter_rows(named=True) if d.get("PORTAL")]


def carried(old: list[Return], returns: list[Return], seen: set, whole: set[str]) -> list[Return]:
    """The old open returns no source shows any more (older than its window, or its source failed): they stay open until a piece
    is booked. whole: the portals whose source holds every return, so one gone from it is gone."""
    now = seen | {r.key for r in returns}
    return [r for r in old if r.key not in now and r.portal not in whole]


def table(rows: list[dict]) -> str:
    head = f"{'Portal':<13}{'Back':>6}{'Missing':>9}{'Claimed':>9}"
    body = [f"{r['portal'][:12]:<13}{r['delivered']:>6}{r['missing']:>9}{r['claimed']:>9}" for r in rows]
    return "\n".join([head, *body, f"{'Total':<13}{sum(r['delivered'] for r in rows):>6}{sum(r['missing'] for r in rows):>9}"
                                   f"{sum(r['claimed'] for r in rows):>9}"])


def money(rows: list[dict]) -> str:
    total, known, missing = sum(r["value"] or 0 for r in rows), sum(r["valued"] for r in rows), sum(r["missing"] for r in rows)
    if not known:
        return "sale value not known"
    return f"sale value ₹{total:,.0f}" + (f" (known for {known} of {missing})" if known < missing else "")


def message(rows: list[dict], open_: list[Return], notes: list[str], today: date) -> list:
    gone = [r for r in open_ if r.status in recon.CLAIMABLE]
    out: list = [f"↩️ <b>Return reconciliation · {today:%d %b}</b>",
                 "<i>delivered to us per the portal or courier, never booked in by the warehouse</i>",
                 "<pre>" + telegram.esc(table(rows)) + "</pre>"]
    if gone:
        out.append(f"{sum(r.missing for r in gone)} pieces missing, {money(rows)}. "
                   f"Search the warehouse first; nothing was claimed by this run.")
    for status, words in ((OMS_ONLY, "received here (OMSGuru, courier's POD or by hand), no GRN in the ERP: book them"), (CHECK, "to check: a piece booked in without an id may be it, or not known"),
                          (WAITING, "delivered in the last days, GRN awaited")):
        n = sum(r.missing for r in open_ if r.status == status)
        if n:
            out.append(f"• {n} {words}")
    if gone:
        out.append(telegram.Listing("", [], [recon.row(r, today) for r in gone], KEPT))
    out += [f"⚠️ <i>{telegram.esc(n)}</i>" for n in notes]
    out.append(f"<i>AGENT WORK/{FOLDER}/{FILE}</i>")
    return out


def workbook(path: Path, rows: list[dict], open_: list[Return], notes: list[str], today: date, found: Iterable[Return] = ()) -> Path:
    from ..core.xlsx import ACCENT2_HEADER, write_sheets
    ages = [name for _, name in recon.AGES]
    heads = ["PORTAL", "DELIVERED BACK", "RECEIVED", "NOT RECEIVED", "CLAIMED", "VALUE", "VALUE KNOWN FOR", *[f"{a} DAYS" for a in ages],
             "BOOK IN ERP", "TO CHECK", "WAITING"]
    lines = [[r["portal"], r["delivered"], r["received"], r["missing"], r["claimed"], r["value"], r["valued"],
              *[r["ages"][a] for a in ages], r["oms_only"], r["check"], r["waiting"]] for r in rows]
    lines += [[], *[[n] for n in (f"As of {today:%d-%m-%Y}", *notes)]]
    sheets: list = [("SUMMARY", heads, lines)]
    for name, statuses in SHEETS.items():
        mine = sorted((r for r in open_ if r.status in statuses), key=lambda r: (r.portal, r.delivered or date.max))
        sheets.append((name, list(recon.COLUMNS), [recon.row(r, today) for r in mine]))
    sheets.append((FOUND, list(recon.COLUMNS), [recon.row(r, today) for r in sorted(found, key=lambda r: (r.portal, r.delivered or date.max))]))
    return write_sheets(path, sheets, header_format=ACCENT2_HEADER, freeze=True, auto_width=True, max_width=40, autofilter=True)


def publish(rows: list[dict], open_: list[Return], notes: list[str], failed: list[str], today: date) -> bool:
    gone = sorted((r for r in open_ if r.status in recon.CLAIMABLE), key=lambda r: r.delivered or date.max, reverse=True)
    return dashboard.publish("return_recon", {
        "day": today, "portals": rows, "failed": failed, "notes": notes, "listed": len(gone),
        "missing": [{"portal": r.portal, "order": r.order, "awb": r.return_awb or r.forward_awb, "sku": r.sku, "qty": r.missing,
                     "delivered": r.delivered, "value": r.value, "ticket": r.ticket, "why": r.status} for r in gone[:ON_PAGE]]})


def run(args) -> int:
    now, today = datetime.now(), date.today()
    out = output_dir("return_recon")
    work = out / "in"
    notes: list[str] = []
    failed: list[str] = []
    returns: list[Return] = []
    seen: set = set()

    from ..erp_oms_return import pipeline as erp
    root = agent_folder()
    if root is None:
        raise RuntimeError("Drive AGENT WORK not found")
    sheet = root.download(erp.FILE, work / erp.FILE)
    if sheet is None:
        raise RuntimeError(f"{erp.FILE} not found in Drive AGENT WORK")
    # without what the warehouse booked in every return would look missing: no register, no report
    sources.fresh(erp.FILE, root.children()[erp.FILE].get("modifiedTime"), now)
    register, first = sources.grn_register(sheet)

    ours: dict[str, str] = {}
    try:
        ours = sources.our_skus(work)
    except Exception as exc:  # noqa: BLE001 - the pieces with an AWB or the portal's own SKU still match
        log.exception("MasterSheet not read")
        notes.append(f"MasterSheet not read ({str(exc)[:80]}): pieces booked in under our own SKU are not found, so more can be shown as missing")

    client = None
    try:
        client = clients.omsguru()
    except Exception as exc:  # noqa: BLE001 - the masters and the Flipkart report still stand
        log.exception("OMSGuru login failed")
        notes.append(f"OMSGuru not reached ({str(exc)[:80]}): Flipkart returns with no GRN are on the sheet TO CHECK")

    def flipkart() -> list[Return]:
        from ..core import portal_reports
        values = [p for back in (4, 3, 2, 1) for p in portal_reports.load("FLIPKART", months_back(today, back), "omsguru", work)]
        got, keys = sources.flipkart(flipkart_files(today, work), sources.flipkart_values(values), ours)
        seen.update(keys)
        old = [r for r in got if r.delivered and r.delivered < first]
        if old:
            notes.append(f"Flipkart: {len(old)} returns delivered before the ERP's first GRN ({first:%d %b}) are left out")
        return [r for r in got if r not in old]

    def master(name: str, read: Callable[[Path], list[Return]]) -> Callable[[], list[Return]]:
        def one() -> list[Return]:
            file = spf_master(name)
            path = file.download(work / name)
            sources.fresh(name, file.meta.get("modifiedTime"), now)
            return read(path)
        return one

    def others() -> list[Return]:
        if client is None:
            raise RuntimeError("OMSGuru not reached")
        return sources.other_channels(client, today, int(num("RETURN_RECON_ORDER_DAYS", 90)), notes)

    for name, read in ((sources.FLIPKART, flipkart), (sources.AJIO, master("AJIO MASTER.xlsx", lambda path: sources.ajio(path, notes))),
                       ("Myntra", master("MYNTRA SPF MASTER.xlsx", sources.myntra)),
                       (sources.EXIM, lambda: sources.myntra_exim(today)), ("Other channels", others)):
        try:
            got = read()
        except Exception as exc:  # noqa: BLE001 - one portal never stops the rest; it is named, never shown as 0
            log.exception("%s not read", name)
            failed.append(name)
            notes.append(f"{name} left out today: {str(exc)[:120]}")
            continue
        log.info("%s: %d returns delivered back", name, len(got))
        returns += got

    if not returns:
        raise RuntimeError("no portal's returns could be read: " + "; ".join(notes))
    folder = agent_folder(FOLDER, create=not args.no_upload)
    old = last_open(folder.download(FILE, work / FILE) if folder else None)
    masters = {r.portal for r in returns if r.source.endswith(MASTER)}
    kept = carried(old, returns, seen, masters)

    everything = returns + kept
    for r in everything:
        r.ours = r.ours or ours.get(r.sku.upper(), "")
    recon.match(everything, register, today, recon.grace_days(), first)
    ask_omsguru(client, everything)
    try:
        flipkart_paid(everything, today, work, notes)
    except Exception as exc:  # noqa: BLE001 - the list still stands, with the returns whose claim is paid on it
        log.exception("Flipkart's paid claims not read")
        notes.append(f"Flipkart's paid claims not read ({str(exc)[:80]}): a return whose claim it paid is still listed")
    try:
        fill_skus([r for r in everything if r.status in (MISSING, SHORT, OMS_ONLY)], today, work)
    except Exception as exc:  # noqa: BLE001 - the list still stands, without Myntra's SKUs
        log.exception("Myntra's SKUs not read")
        notes.append(f"Myntra's returns have no SKU today ({str(exc)[:80]}): pieces booked in without an id were not compared with them")
    for r in everything:
        r.ours = r.ours or ours.get(r.sku.upper(), "")          # Myntra's SKUs were filled just now
    doubt = recon.without_id(everything, register)
    bare = sum(n[1] for day, n in register.booked.items() if day > today - timedelta(days=30))
    if doubt or bare:
        notes.append(f"{bare} pieces were booked in with no order id or AWB in the last 30 days. {doubt} returns could be a piece booked in "
                     "like that, or booked for the order under another SKU: they are on the sheet TO CHECK and not called missing")
    open_ = [r for r in everything if r.status != recon.RECEIVED]
    # a portal left out has no figures today: its kept rows are in the lists only
    read_today = {r.portal for r in returns}
    rows = recon.summary([r for r in everything if r.portal in read_today], today)
    if any(r.portal not in read_today for r in open_):
        notes.append("Rows of a portal left out today are the last run's, checked again against the ERP")

    path = workbook(out / FILE, rows, open_, notes, today, [r for r in everything if r.no_id and r.status == recon.RECEIVED])
    if not args.no_upload and folder:
        folder.put(path, XLSX)
    shown = [r for r in open_ if r.portal in read_today]
    telegram.send_report(message(rows, shown, notes, today), "Returns_not_received", dry=args.no_telegram, excel=True)
    if not args.no_telegram and not args.no_upload:
        publish(rows, shown, notes, failed, today)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py return-recon", description="Returns delivered per the portal, never received by us")
    p.add_argument("--no-upload", action="store_true", help="a trial: the workbook stays local, nothing on Drive or the dashboard")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    return run_bot("Return reconciliation", p, run, argv, key="return_recon")
