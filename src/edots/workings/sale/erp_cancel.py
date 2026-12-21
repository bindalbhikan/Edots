"""CANCEL of SALE REPORT.xlsx from the ERP (owner, 9 Dec 2026): the cancelled pieces the warehouse books back in the
ERP's "GR GRN Report" (report 58, rows with Stock Type "Cancel"), counted per day and block.

The day is the date written in the row's Trans. Remarks ("CANCLE 06-12-2026 NEW BARCODE", "CANCEL 13-11-2026"),
never the Voucher Date: a cancel is often booked one to several days after it happened (owner). A remark with no
date, or with two different dates ("CANCEL 13-08-2026 AND 14-08-26"), is left out and named. The block comes from
Order Portal Name (MYNTRA, FLIPKART, AJIO, MEESHO, NYKAA, AMAZON, SNAPDEAL); a Myntra account with its own columns
("MYNTRA EXIM") takes its firm's rows (Order Firm Name). A portal name no block knows (FSH, DB, AAY: no order id)
is named and not counted.

Only the OMSGuru blocks are written: FBF and SJIT keep their cancels from the Flipkart / Myntra portal reports. The
ERP is the source of these CANCEL cells, so its number is written (a different number already there is named); the
days are the sale run's days plus the month before (when its sheet exists), so a cancel booked late still lands on
its own day. Days before 1 Dec 2026 are not touched: their CANCEL was typed by hand.
"""
from __future__ import annotations

import logging
import re
from collections import defaultdict
from datetime import date

log = logging.getLogger("bindal.sale")

STOCK_TYPE = "Cancel"
DATE = re.compile(r"(?<!\d)(\d{1,2})[-./](\d{1,2})[-./](\d{4}|\d{2})(?!\d)")
PORTAL_BLOCKS = {"MYNTRA": "MYNTRA", "FLIPKART": "FLIPKART", "AJIO": "AJIO B2C", "MEESHO": "MEESHO",
                 "NYKAA": "NYKAA", "AMAZON": "AZ/FX/FBA", "SNAPDEAL": "SNAPDEAL", "COCOBLU": "COCOBLU"}
NOT_ERP = {"FBF", "SJIT", "SLIKK"}       # cancels from the portals' own reports
FROM = date(2026, 12, 1)                 # the CANCEL cells before were typed by hand: kept as they are


def remark_day(text) -> date | None:
    """The one date in a Trans. Remarks text (dd-mm-yyyy, dd.mm.yy ...); None when there is none or two differ."""
    days = set()
    for d, m, y in DATE.findall(str(text or "")):
        try:
            days.add(date(int(y) + (2000 if len(y) == 2 else 0), int(m), int(d)))
        except ValueError:
            continue
    return days.pop() if len(days) == 1 else None


def block_of(portal, firm, myntra=()) -> str | None:
    portal, firm = str(portal or "").strip().upper(), str(firm or "").strip().upper()
    block = PORTAL_BLOCKS.get(portal)
    if block == "MYNTRA" and firm:
        own = f"MYNTRA {firm}"
        if own in myntra:
            return own
    return block


def cancels_by_day(rows: list[dict], days: list[date], myntra=()) -> tuple[dict[tuple[date, str], int], list[str]]:
    """{(day, block): cancelled pieces} for the days from the ERP rows, and notes."""
    wanted = set(days)
    total: dict[tuple[date, str], int] = defaultdict(int)
    no_date: list[str] = []
    unknown: dict[str, int] = defaultdict(int)
    for r in rows:
        if str(r.get("Stock Type") or "").strip().upper() != STOCK_TYPE.upper():
            continue
        day = remark_day(r.get("Trans. Remarks"))
        if day is None:
            voucher = r.get("Voucher Date")
            if hasattr(voucher, "date") and voucher.date() in wanted:
                no_date.append(f"{r.get('Voucher No.')} '{r.get('Trans. Remarks')}'")
            continue
        if day not in wanted:
            continue
        block = block_of(r.get("Order Portal Name"), r.get("Order Firm Name"), myntra)
        qty = int(float(r.get("Qty (Pcs.)") or 0))
        if block is None:
            unknown[str(r.get("Order Portal Name") or "(blank)")] += qty
            continue
        total[(day, block)] += qty
    notes = []
    if no_date:
        notes.append(f"ERP cancels with no single date in Trans. Remarks (not counted): {len(no_date)}, e.g. "
                     + ", ".join(sorted(set(no_date))[:3]))
    if unknown:
        notes.append("ERP cancels of a portal the sale sheet has no block for (not counted): "
                     + ", ".join(f"{p} x{n}" for p, n in sorted(unknown.items())))
    return dict(total), notes


def erp_rows() -> list[dict]:
    from ..core.config import env
    from ..portals.erp import GRN_HEADERS, GRN_REPORT, Erp
    client = Erp(env("ERP_USERNAME"), env("ERP_PASSWORD"), env("ERP_USER_TOKEN"))
    client.login()
    return client.report(GRN_REPORT, GRN_HEADERS, where=[("STOCK_TYPE", "=", STOCK_TYPE)])


def fill_cancels(book, days: list[date], rows: list[dict] | None = None) -> list[str]:
    """Write the ERP's cancelled pieces into the CANCEL cells of the OMSGuru blocks for the days (a day with none
    gets 0); returns the notes. A cell that held another number is named."""
    days = [d for d in days if d >= FROM]
    if not days:
        return []
    rows = erp_rows() if rows is None else rows
    myntra = sorted({b for d in days for b in book.myntra_blocks(d)})
    values, notes = cancels_by_day(rows, days, myntra)
    pieces = sum(values.values())
    written, changed = 0, []
    for day in days:
        for block in book.blocks(day):
            if block in NOT_ERP or block == "TOTAL" or not book.has_metric(day, block, "CANCEL"):
                continue
            value = values.pop((day, block), 0)
            old = book.read(day, block, "CANCEL")
            if old and old != value:
                changed.append(f"{day:%d %b} {block} {old} -> {value}")
            book.write(day, block, "CANCEL", value)
            written += 1
    no_block = {b for (_, b) in values}
    if no_block:
        notes.append("ERP cancels of a block the sale sheet does not have: " + ", ".join(sorted(no_block)))
    if changed:
        notes.append("CANCEL changed to the ERP's count (sheet -> ERP): " + ", ".join(changed[:8])
                     + (" ..." if len(changed) > 8 else ""))
    log.info("CANCEL from the ERP: %d cells, %d pieces", written, pieces)
    return notes
