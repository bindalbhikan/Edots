"""RETURN of SALE REPORT.xlsx from the team's "Daily OTP 2026" sheet (MYNTRA_OTP_SHEET_ID).

The team logs every courier hand-over there: DATE (dd-mm-yyyy), PORTAL (`Myntra_Main_TLPL_FL`, `Ajio_Shadowfax`,
`Ajio Bluedart`, `Flipkart`, `Amazon`, ...), COUNT, OTP, STATUS (PICKUP / RETURN), Name. Only RETURN rows count:
a day's RETURN of a block is the sum of COUNT of that day's RETURN rows whose portal (the word before the first
`_` or space) belongs to the block. This is how the RETURN column was typed by hand until 30 Nov 2026.

A block-day with a RETURN row whose COUNT is blank or not a number is left out and named (filled by a later run
once COUNT is typed); a block-day with no RETURN row gets a 0 from the sale run's zero fill (owner, 8 Dec 2026: no
return logged that day = 0) and is overwritten by a later run once a RETURN row is logged. A portal word no block knows
is named.
"""
from __future__ import annotations

import logging
from collections import defaultdict
from datetime import date, datetime

from .workbook import BLOCK_ALIASES

log = logging.getLogger("bindal.sale")

PORTAL_BLOCKS = {"MYNTRA": "MYNTRA", "FLIPKART": "FLIPKART", "AJIO": "AJIO B2C", "MEESHO": "MEESHO",
                 "NYKAA": "NYKAA", "AMAZON": "AZ/FX/FBA", "SLIKK": "SLIKK"}


def portal_block(portal: str, myntra=()) -> str | None:
    """myntra: the blocks of Myntra accounts with their own columns (MYNTRA EXIM takes Myntra_Exim_EK)."""
    words = str(portal or "").strip().replace(" ", "_").upper().split("_")
    word = words[0]
    for block in myntra:
        if words[:len(block.split())] == block.split():
            return block
    return PORTAL_BLOCKS.get(word) or BLOCK_ALIASES.get(word)


def returns_by_day(rows: list[list[str]], days: list[date], myntra=()) -> tuple[dict[tuple[date, str], int], list[str]]:
    """{(day, block): returned units} for the report days from the sheet's rows (header included), and notes."""
    wanted = set(days)
    total: dict[tuple[date, str], int] = defaultdict(int)
    blank: set[tuple[date, str]] = set()
    unknown: dict[str, int] = defaultdict(int)
    for row in rows:
        row = [str(v).strip() for v in row] + [""] * 5
        if row[4].upper() != "RETURN":
            continue
        try:
            day = datetime.strptime(row[0], "%d-%m-%Y").date()
        except ValueError:
            continue
        if day not in wanted:
            continue
        block = portal_block(row[1], myntra)
        if block is None:
            unknown[row[1] or "(blank)"] += 1
            continue
        if row[2].isdigit():
            total[(day, block)] += int(row[2])
        else:
            blank.add((day, block))
    notes = []
    if blank:
        notes.append("RETURN left blank, COUNT not filled in the Daily OTP sheet: "
                     + ", ".join(f"{d:%d %b} {b}" for d, b in sorted(blank)))
    if unknown:
        notes.append("Daily OTP sheet RETURN rows of an unknown portal (not counted): "
                     + ", ".join(f"{p} x{n}" for p, n in unknown.items()))
    return {k: v for k, v in total.items() if k not in blank}, notes


def blank_counts(rows: list[list[str]], days: list[date], myntra=()) -> set[tuple[date, str]]:
    """(day, block) of the report days with a RETURN row whose COUNT is blank or not a number."""
    wanted, out = set(days), set()
    for row in rows:
        row = [str(v).strip() for v in row] + [""] * 5
        if row[4].upper() != "RETURN" or row[2].isdigit():
            continue
        try:
            day = datetime.strptime(row[0], "%d-%m-%Y").date()
        except ValueError:
            continue
        block = portal_block(row[1], myntra)
        if day in wanted and block:
            out.add((day, block))
    return out


def otp_rows() -> list[list[str]]:
    from ..myntra_otp.pipeline import otp_sheet
    return otp_sheet().get_all_values()


def fill_returns(book, days: list[date], rows: list[list[str]] | None = None,
                 pending: set[tuple[date, str]] | None = None) -> list[str]:
    """Write the sheet's RETURN into blank or 0 RETURN cells (any other number already there is kept: the owner's
    word wins) and return the notes: gaps, and cells whose number differs from the sheet. pending, when given, gets
    the (day, block) pairs whose RETURN row has no COUNT yet: those cells must stay blank, not 0."""
    rows = otp_rows() if rows is None else rows
    myntra = sorted({b for d in days for b in book.myntra_blocks(d)})
    values, notes = returns_by_day(rows, days, myntra)
    if pending is not None:
        pending |= blank_counts(rows, days, myntra)
    filled, differs, no_block = 0, [], set()
    for (day, block), value in sorted(values.items()):
        if not book.has_block(day, block):
            no_block.add(block)
            continue
        if book.write(day, block, "RETURN", value, only_if_empty=True):
            filled += 1
        elif book.read(day, block, "RETURN") != value:
            differs.append(f"{day:%d %b} {block} {book.read(day, block, 'RETURN')} vs {value}")
    if no_block:
        notes.append("Daily OTP sheet RETURN of a block the sale sheet does not have: " + ", ".join(sorted(no_block)))
    if differs:
        notes.append("RETURN in the sale sheet differs from the Daily OTP sheet (kept as it is, sheet vs OTP): "
                     + ", ".join(differs[:8]) + (" ..." if len(differs) > 8 else ""))
    log.info("RETURN filled from the Daily OTP sheet: %d cells", filled)
    return notes
