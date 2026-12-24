"""The orders master's workbook: SUMMARY (a column per order month, the year's total), ORDERS (a row per order line) and NOTES. Each sheet
is a heading row with its data under it (owner, 12 Dec 2026). A year of Myntra is about 180,000 lines, so the rows are streamed."""
from __future__ import annotations

from datetime import date, datetime
from pathlib import Path

import polars as pl

from ..core.xlsx import ACCENT2_HEADER
from . import rows

WIDE = {"ORDER ID": 24, "SELLER ORDER ID": 22, "SELLER SKU": 26, "OUR SKU": 20, "REASON": 28, "SCENARIO": 26, "OUR STATUS": 28,
        "PAYMENT STATUS": 26, "UTR": 22, "CLAIM FOR": 28, "CLAIM STATUS": 24, "RESULT": 20, "TICKET STATUS": 20}
RED, GREEN, AMBER = "#F8CBAD", "#C6E0B4", "#FFE699"
# heading -> (words in the cell, colour), the first that fits
COLOURS = {
    "OUR STATUS": ((rows.NOT_RECEIVED, RED), (rows.BACK_TOO, AMBER), (rows.RECEIVED, GREEN)),
    "PAYMENT STATUS": ((rows.UNPAID, RED), (rows.SHORT, RED), (rows.TAKEN, RED), (rows.EXTRA_CHARGE, RED), (rows.STILL_PAID, AMBER), (rows.PAID, GREEN)),
    "RESULT": ((rows.LOSS, RED), (rows.PROFIT, GREEN), (rows.PENDING, AMBER)),
    "CLAIM WINDOW": ((rows.SOON, AMBER), (rows.OPEN, GREEN), (rows.OVER, RED)),
    "CLAIM STATUS": ((rows.TOO_LATE, RED), (rows.REFUSED, RED), (rows.NOT_RAISED, AMBER), (rows.REJECTED, RED), (rows.ACCEPTED, AMBER), (rows.CLAIM_PAID, GREEN)),
}
NOT_A_NAME = {rows.LOSS: "equal", rows.PROFIT: "equal", rows.PAID: "equal"}      # these words are also inside others ("UNPAID", "NO PROFIT NO LOSS")
TOTALS = {"TOTAL ORDERS", "NET PROFIT / LOSS"}


def write(path: Path, summary: pl.DataFrame, orders: pl.DataFrame, notes: list[tuple[str, str]]) -> Path:
    import xlsxwriter
    path.parent.mkdir(parents=True, exist_ok=True)
    wb = xlsxwriter.Workbook(str(path), {"constant_memory": True, "strings_to_numbers": False, "strings_to_formulas": False,
                                         "strings_to_urls": False, "nan_inf_to_errors": True})
    head = wb.add_format(ACCENT2_HEADER)
    day, whole = wb.add_format({"num_format": "dd-mmm-yy"}), "#,##0;[Red]-#,##0;0"
    paisa = wb.add_format({"num_format": "#,##0.00;[Red]-#,##0.00;0"})
    colour = {c: wb.add_format({"bg_color": c}) for c in (RED, GREEN, AMBER)}

    ws = wb.add_worksheet("SUMMARY")
    ws.freeze_panes(1, 2)
    ws.set_column(0, 0, 14)
    ws.set_column(1, 1, 44)
    ws.set_column(2, summary.width - 1, 12)
    for c, name in enumerate(summary.columns):
        ws.write_string(0, c, name, head)
    before = None
    for r, row in enumerate(summary.iter_rows(), 1):
        look = {"bold": row[1] in TOTALS, "top": 1 if before is not None and row[0] != before else 0}
        text, figure, total = wb.add_format(look), wb.add_format({**look, "num_format": whole}), wb.add_format({**look, "num_format": whole, "bold": True})
        ws.write_string(r, 0, row[0], text)
        ws.write_string(r, 1, row[1], text)
        for c, value in enumerate(row[2:], 2):
            ws.write_number(r, c, value, total if c == len(row) - 1 else figure)
        before = row[0]

    ws = wb.add_worksheet("ORDERS")
    ws.freeze_panes(1, orders.columns.index("ORDER ID") + 1)
    for c, name in enumerate(orders.columns):
        ws.set_column(c, c, WIDE.get(name, 13))
        ws.write_string(0, c, name, head)
        for words, tint in COLOURS.get(name, ()):
            rule = ({"type": "cell", "criteria": "==", "value": f'"{words}"'} if words in NOT_A_NAME
                    else {"type": "text", "criteria": "containing", "value": words})
            if orders.height:
                ws.conditional_format(1, c, orders.height, c, {**rule, "format": colour[tint], "stop_if_true": True})
    for r, row in enumerate(orders.iter_rows(), 1):
        for c, value in enumerate(row):
            if value is None:
                continue
            if isinstance(value, str):
                ws.write_string(r, c, value)
            elif isinstance(value, date):
                ws.write_datetime(r, c, datetime(value.year, value.month, value.day), day)
            else:
                ws.write_number(r, c, value, paisa if value % 1 else None)
    ws.autofilter(0, 0, orders.height, orders.width - 1)

    ws = wb.add_worksheet("NOTES")
    wrap = wb.add_format({"text_wrap": True, "valign": "top"})
    ws.set_column(0, 0, 32)
    ws.set_column(1, 1, 120)
    for r, (about, note) in enumerate([("ABOUT", "NOTE"), *notes]):
        ws.write_string(r, 0, about, wrap if r else head)
        ws.write_string(r, 1, note, wrap if r else head)
    wb.close()
    return path
