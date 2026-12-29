"""What the orders master reads: a portal's order lines from the year's first month to today, and what we know of them ourselves.

    order lines    the months saved in PORTAL REPORTS, given to the business report's own builders (business_report/pipeline.py),
                   and the days after them: the 9 AM batch's order and return reports with the portal's own settlements
                   (claims_due/sources.py; AJIO: the batch's reports and the SRM ledger). Live days that cannot be read are
                   named and the lines end at the saved months.
    received       the warehouse's GRN lines (ERP TO OMSGURU RETURN.xlsx) and the SPF masters
    tickets        the SPF masters, then TICKET MASTER.xlsx
"""
from __future__ import annotations

import logging
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..business_report import pipeline as report
from ..business_report.workbook import add_months
from ..claims_due import sources as live
from ..core.drive import agent_folder, spf_master
from ..payment_recon.report import AJIO_MASTER, SPF_MASTER, ajio_master_rows, ajio_result, line_id, myntra_master_rows
from ..return_recon import recon as returns
from ..return_recon import sources as return_sources
from ..return_recon.pipeline import FILE as RECON
from ..return_recon.pipeline import FOLDER as RECON_FOLDER
from .rows import LAYOUTS, LOOK, NOT_RECEIVED, WAITING

log = logging.getLogger("bindal.orders_master")

SJIT_MASTER = "MYNTRA SJIT SPF MASTER.xlsx"
ASK_DAYS = 20               # an order out this long and not finished is asked about at its courier: nearly every other one is delivered or back by then
MYNTRA_WINDOW = {"delivered": 7, "from": 60, "to": 120}     # days a lost return can be claimed in (myntra_spf.pipeline.claim_status)


@dataclass
class Lines:
    raw: pl.DataFrame                                   # RAW DATA of the business report, every return counted whenever it came
    behind: list[str] = field(default_factory=list)     # accounts judged by themselves: their data ends earlier than the others'
    stale: bool = False                                 # all of it ends at the saved months


@dataclass
class Ours:
    """What we know of the portal's lines ourselves. None: the source was not read, so nothing is judged by it."""
    masters: pl.DataFrame | None = None                 # SPF masters: KEY, BACK, TICKET, TICKET STATUS, OPENS, LAST, CAME
    register: returns.Register | None = None
    first_grn: date | None = None
    tickets: pl.DataFrame | None = None                 # TICKET MASTER: ORDER, TICKET, TICKET STATUS, RAISED
    looked: dict[tuple[str, str], dict[str, str]] = field(default_factory=dict)  # the return reconciliation's open rows: (order, SKU) -> AWB -> received


MASTER_SCHEMA = {"KEY": pl.Utf8, "BACK": pl.Utf8, "TICKET": pl.Utf8, "TICKET STATUS": pl.Utf8, "OPENS": pl.Date, "LAST": pl.Date,
                 "CAME": pl.Date}
TICKET_SCHEMA = {"ORDER": pl.Utf8, "TICKET": pl.Utf8, "TICKET STATUS": pl.Utf8, "RAISED": pl.Date}


def why(exc: BaseException) -> str:
    return (str(exc).splitlines() or [type(exc).__name__])[0][:140]


def by_place(files: list[dict]) -> list[dict]:
    """Oldest first: the builders take a later file's line as the newer one."""
    return sorted(files, key=lambda f: (f["month"], f["kind"], f["account"]))


def last_saved(files: list[dict], kind: str, account: str = "") -> str:
    months = [f["month"] for f in files if f["kind"] == kind and f["account"] == account and not f["partial"]]
    return f"{max(months):%b %Y}" if months else "none"


# ------------------------------------------------------------------ the order lines

def myntra(first: date, today: date, dest: Path, notes: list[str], master: pl.DataFrame) -> Lines:
    from ..portals import myntra as mp
    files = report.portal_files("MYNTRA", first, add_months(live.month_start(today), -1), kinds={"ORDER", "RETURN", "PAYMENT"})
    use, behind = list(files), []
    for account in mp.ACCOUNTS:
        try:
            use += live.myntra_account(account, files, today, dest, notes)
        except Exception as exc:  # noqa: BLE001 - its saved months still count
            log.exception("Myntra %s: the days after the saved months not read", account)
            behind.append(account)
            notes.append(f"Myntra {account}: only the saved months, orders to {last_saved(files, 'ORDER', account)} ({why(exc)})")
    rep, _ = report.build_myntra(by_place(use), master, all_returns=True)
    return Lines(rep.raw, behind)


def orders_before(portal: str, start: date) -> list[dict]:
    """The Orders report of the month before start; the builder leaves its orders out. Flipkart's Sales Report dates an item it invoices again by that
    day, up to 17 days after its order: 38 orders of March 2026 stood in April too, in the files of both years."""
    before = add_months(start, -1)
    return report.portal_files(portal, before, before, kinds={"ORDER"}) if before >= report.START[portal] else []


def flipkart(first: date, today: date, dest: Path, notes: list[str], master: pl.DataFrame) -> Lines:
    start = max(first, report.START["FLIPKART"])
    files = report.portal_files("FLIPKART", start, add_months(live.month_start(today), -1))
    use, stale = list(files), False
    try:
        use += live.batch("FLIPKART", files, today, dest, notes)
    except Exception as exc:  # noqa: BLE001 - the saved months still count
        stale = True
        log.exception("Flipkart: the days after the saved months not read")
        notes.append(f"Flipkart: only the saved months, orders to {last_saved(files, 'ORDER')} ({why(exc)})")
    failed: dict[date, Exception] = {}
    if not stale:                                       # a month not read: the builder calls its payment, and the older open ones, not known
        use += live.flipkart_settled(files, today, dest, failed)
        notes += [f"Flipkart: no settlements of {a:%b %Y} ({why(exc)}): not known for the orders waiting for them" for a, exc in failed.items()]
    return Lines(report.build_flipkart(by_place(orders_before("FLIPKART", start) + use), master, {}, start, include_earn_more=False, all_returns=True).raw, stale=stale)


def ajio_live(files: list[dict], today: date, dest: Path, notes: list[str]) -> list[dict]:
    """AJIO's files for the days after the saved months: the 9 AM batch's order and return reports, the SRM ledger's payments."""
    from ..portal_monthly.pipeline import ajio_payments
    out = live.batch("AJIO", files, today, dest, notes)
    for a, b in live.open_periods(files, "", today, today):
        folder = dest / f"ledger_{a:%Y-%m}"
        folder.mkdir(parents=True, exist_ok=True)
        try:
            out.append(live.entry(ajio_payments(a, b, folder), a, "PAYMENT", "", today))
        except Exception as exc:  # noqa: BLE001 - the builder calls the payment of these months not known
            log.exception("AJIO ledger of %s not read", a)
            notes.append(f"AJIO: no payments of {a:%b %Y} ({why(exc)}): not known for the orders waiting for them")
    return out


def ajio(first: date, today: date, dest: Path, notes: list[str], master: pl.DataFrame) -> Lines:
    from ..portal_monthly.pipeline import ajio_ledger_again
    start = max(first, report.START["AJIO"])
    files = report.portal_files("AJIO", start, add_months(live.month_start(today), -1))
    notes += ajio_ledger_again(files, dest)             # what was paid since the months were saved
    use, stale = list(files), False
    try:
        use += ajio_live(files, today, dest, notes)
    except Exception as exc:  # noqa: BLE001 - the saved months still count
        stale = True
        log.exception("AJIO: the days after the saved months not read")
        notes.append(f"AJIO: only the saved months, orders to {last_saved(files, 'ORDER')} ({why(exc)})")
    return Lines(picked_up(report.build_ajio(by_place(use), master, {}, start, all_returns=True).raw, dest, notes), stale=stale)


def picked_up(raw: pl.DataFrame, dest: Path, notes: list[str]) -> pl.DataFrame:
    """AJIO's lines with the pickup day of the courier's own scans (AJIO TAT master) where AJIO's order report has none."""
    from ..order_recon.sources import ajio_pickups
    try:
        days = ajio_pickups(dest)
    except Exception as exc:  # noqa: BLE001 - AJIO's own pickup times still count
        log.exception("AJIO TAT master not read")
        notes.append(f"AJIO TAT master not read ({why(exc)}): a picked up parcel AJIO gives no pickup time for may be called {WAITING}")
        return raw
    scanned = pl.col("FWD AWB").replace_strict(days, default=None, return_dtype=pl.Date).cast(pl.Datetime("us"))
    return raw.with_columns(pl.coalesce("PICKUP DATE", scanned).alias("PICKUP DATE"))


def by_couriers(portal: str, raw: pl.DataFrame, today: date, notes: list[str], registry=None) -> pl.DataFrame:
    """raw with the couriers' own word on the orders out over ASK_DAYS days that a portal still calls on their way (order_recon/couriers.py):
    delivered is Delivered, coming or brought back is an RTO. LAST SCAN: the newest scan of one still moving; NOT SENT: the courier was never given
    it, by the portal's days too; COURIER SAYS: the kind of its word, empty for one not asked about."""
    from ..awb_tracker import project_registry
    from ..order_recon import couriers as c
    left = {"AJIO": "PICKUP DATE"}.get(portal, LAYOUTS[portal].sent[1])      # AJIO's shipment date is only the day of the label
    day = lambda name: pl.col(name).cast(pl.Datetime("us"), strict=False).dt.date()  # noqa: E731
    raw = raw.with_row_index("_I")
    awb = pl.col("FWD AWB").cast(pl.Utf8).str.strip_chars().str.to_uppercase().fill_null("")
    rows = raw.filter((pl.col("FINAL STATUS") == "In Transit") & (awb != "")
                      & (pl.coalesce(day(left), day("ORDER DATE")) <= today - timedelta(days=ASK_DAYS))).select(
        pl.col("_I").cast(pl.Utf8).alias("ID"), awb.alias("AWB"), pl.col("COURIER").cast(pl.Utf8), day(left).is_not_null().alias("_sent"),
        pl.lit("out").alias("LEG"), pl.lit("").alias("p_awb"))
    found = []
    if rows.height:
        try:
            words = c.ask(rows, {}, registry or project_registry(), notes)
        except Exception as exc:  # noqa: BLE001 - the portal's own files still tell
            log.exception("%s: the couriers were not asked", portal)
            notes.append(f"{portal}: the couriers could not be asked about {rows.height} orders long on their way ({why(exc)})")
            words = {}
        for key, sent in rows.select("ID", "_sent").iter_rows():
            if not (w := words.get(key, [None])[0]):
                continue
            back = w.kind in (c.TURNED, c.BACK) or (w.called and sent)
            found.append((int(key), "Delivered" if w.kind == c.DELIVERED else "RTO" if back else None, w.turned or w.last,
                          w.last if w.kind == c.MOVING else None, w.kind == c.WAITING and not sent, w.kind))
        log.info("%s: %d orders long on their way, the couriers' word: %s", portal, rows.height, dict(Counter(f[-1] for f in found)))
    said = pl.DataFrame(found, orient="row", schema={"_I": pl.UInt32, "_status": pl.Utf8, "_day": pl.Date, "LAST SCAN": pl.Date, "NOT SENT": pl.Boolean,
                                                     "COURIER SAYS": pl.Utf8})
    came = {"MYNTRA": "RTO DATE", "FLIPKART": "RETURN DATE", "AJIO": "RETURN CREATED DATE"}[portal]
    days = [(name, status) for name, status in (("DELIVERED DATE", "Delivered"), (came, "RTO")) if name in raw.columns]     # AJIO gives no delivery day
    on = lambda name, status: pl.coalesce(pl.col(name).cast(pl.Datetime("us")),  # noqa: E731
                                          pl.when(pl.col("_status") == status).then(pl.col("_day").cast(pl.Datetime("us")))).alias(name)
    return raw.join(said, on="_I", how="left", maintain_order="left").with_columns(
        pl.coalesce("_status", "FINAL STATUS").alias("FINAL STATUS"), *(on(*x) for x in days)).drop("_I", "_status", "_day")


LINES: dict[str, Callable[[date, date, Path, list[str], pl.DataFrame], Lines]] = {"MYNTRA": myntra, "FLIPKART": flipkart, "AJIO": ajio}


# ------------------------------------------------------------------ what we know ourselves

def _ticket(r: dict) -> tuple[str, str]:
    """(ticket id, its status) of a master's row; a TICKET ID that is no id ("Unable To Raise Ticket") is the status instead."""
    text = line_id(r.get("TICKET ID"))
    if text and not any(c.isdigit() for c in text):
        return "", text.upper() if len(text) > 4 else ""        # "#N/A", "NA", "-": nothing
    return text, str(r.get("STATUS") or "").strip().upper()


def myntra_masters(paths: list[Path]) -> pl.DataFrame:
    """The returns of the Myntra SPF masters, one row per order line (a later file's row wins). BACK: the master's FINAL RETURN
    STATUS (final_status). OPENS / LAST: the days its loss can be claimed in; none for SJIT and FBM, claimed by other rules. CAME: the day
    the portal delivered it back."""
    from ..myntra_spf.pipeline import final_status, not_worked
    out = {}
    for path in paths:
        for key, r in myntra_master_rows(path):
            back = return_sources.to_date(r.get("deliver_to_seller_date"))
            made = return_sources.to_date(r.get("return_created_date"))
            opens = back or (made + timedelta(days=MYNTRA_WINDOW["from"]) if made else None)
            last = back + timedelta(days=MYNTRA_WINDOW["delivered"]) if back else made + timedelta(days=MYNTRA_WINDOW["to"]) if made else None
            out[key] = (key, final_status(r), *_ticket(r), *((None, None) if not_worked(r) else (opens, last)), back)
    return pl.DataFrame(list(out.values()), schema=MASTER_SCHEMA, orient="row")


def ajio_masters(paths: list[Path], today: date) -> pl.DataFrame:
    """The returns of the AJIO SPF master by "Cust Order No|Seller SKU". OPENS / LAST: the days the SPF bot claims it in; a delivered one has no
    last day. CAME: as the return reconciliation reads it, for a delivered return only (one in transit can have a challan date too). A
    return the customer never handed over is "Not Picked Up", whatever the team wrote for its ticket."""
    from ..ajio_spf.claims import Rules, never_handed_over
    out, bot = {}, Rules()
    for path in paths:
        for key, r in ajio_master_rows(path):
            came = (return_sources.to_date(r.get("Return Delivered Date")) or return_sources.to_date(r.get("Delivery Challan Date"))
                    if r.get("SHEET") == "RETURN DELIVERED" else None)
            word, made = "Not Picked Up" if never_handed_over(r, today) else ajio_result(r), return_sources.to_date(r.get("Return Created Date"))
            opens = came + timedelta(days=bot.dispute_after) if came else made + timedelta(days=bot.transit_after) if made else None
            last = made + timedelta(days=bot.transit_max) if made and not came else None
            out[key] = (key, word, *_ticket(r), opens, last, came)
    return pl.DataFrame(list(out.values()), schema=MASTER_SCHEMA, orient="row")


def ticket_master(path: Path, portal: str) -> pl.DataFrame:
    """The portal's tickets of TICKET MASTER.xlsx, one per order: an SPF ticket before any other, then the newest."""
    from ..core.tables import pany_date, read_excel_text
    text = lambda c: pl.col(c).cast(pl.Utf8).str.strip_chars()  # noqa: E731
    return (read_excel_text(path, "ALL").filter((text("PORTAL") == portal) & (text("ORDER ID").fill_null("") != ""))
            .select(text("ORDER ID").alias("ORDER"), text("TICKET ID").alias("TICKET"), text("STATUS").str.to_uppercase().alias("TICKET STATUS"),
                    pany_date(pl.col("RAISED ON")).dt.date().alias("RAISED"), (text("TYPE") == "SPF").fill_null(False).alias("_spf"))
            .sort(["_spf", "RAISED"], descending=[True, True], nulls_last=True, maintain_order=True)
            .unique("ORDER", keep="first", maintain_order=True).select(list(TICKET_SCHEMA)).cast(TICKET_SCHEMA))  # type: ignore[arg-type]


def register(dest: Path) -> tuple[returns.Register, date]:
    """The warehouse's GRN lines, only when they are of the last two days."""
    from ..erp_oms_return.pipeline import FILE
    root = agent_folder()
    path = root.download(FILE, dest / FILE) if root else None
    if path is None:
        raise RuntimeError(f"{FILE} is not in AGENT WORK")
    return_sources.fresh(FILE, root.children()[FILE].get("modifiedTime"), datetime.now())
    return return_sources.grn_register(path)


def looked(portal: str, path: Path) -> dict[tuple[str, str], dict[str, str]]:
    """(order, SKU) and return AWB of the portal's open returns, with the return reconciliation's word on each (rows.LOOK). Its sheet NOT
    RECEIVED also has returns received in part and lost on the way: those have no word here."""
    from ..core.tables import read_excel_text, sheet_names
    have, out = sheet_names(path), {}
    for sheet, word in LOOK.items():
        for d in read_excel_text(path, sheet).iter_rows(named=True) if sheet in have else ():
            if str(d.get("PORTAL") or "").upper().startswith(portal) and d.get("ORDER ID") and (
                    word != NOT_RECEIVED or d.get("STATUS") == NOT_RECEIVED):
                key = returns.order_key(d["ORDER ID"]), str(d.get("SKU") or "").upper()
                out.setdefault(key, {})[returns.clean_awb(d.get("RETURN AWB"))] = word
    return out


def ours(portal: str, today: date, dest: Path, notes: list[str]) -> Ours:
    """Each source by itself: one that cannot be read is named, and nothing is called not received or without a ticket by it."""
    from ..ticket_followup.pipeline import MASTER as TICKETS
    out = Ours()
    try:
        out.register, out.first_grn = register(dest)
    except Exception as exc:  # noqa: BLE001
        log.exception("The GRN lines were not read")
        notes.append(f"The warehouse's GRN lines were not read ({why(exc)}): pieces received are known from the portal masters only")
    try:
        folder = agent_folder(RECON_FOLDER)
        path = folder.download(RECON, dest / RECON) if folder else None
        out.looked = looked(portal, path) if path else {}
    except Exception as exc:  # noqa: BLE001
        log.exception("%s not read", RECON)
        notes.append(f"{RECON} not read ({why(exc)}): returns OMSGuru received that have no GRN are called not received")
    masters = {"MYNTRA": ((SPF_MASTER, SJIT_MASTER), myntra_masters), "AJIO": ((AJIO_MASTER,), lambda paths: ajio_masters(paths, today))}.get(portal)
    if masters:
        try:
            paths = [spf_master(name).download(dest / name) for name in reversed(masters[0])]      # the main master wins
            out.masters = masters[1](paths)
        except Exception as exc:  # noqa: BLE001
            log.exception("%s SPF master not read", portal)
            notes.append(f"{portal.title()} SPF master not read ({why(exc)}): its tickets and received returns are missing")
        try:
            root = agent_folder()
            path = root.download(TICKETS, dest / TICKETS) if root else None
            if path is None:
                raise RuntimeError(f"{TICKETS} is not in AGENT WORK")
            out.tickets = ticket_master(path, portal)
        except Exception as exc:  # noqa: BLE001
            log.exception("TICKET MASTER not read")
            notes.append(f"{TICKETS} not read ({why(exc)}): only the SPF master's tickets are shown")
    return out
