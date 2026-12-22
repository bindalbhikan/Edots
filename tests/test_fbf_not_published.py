"""Seller Hub answers a day it has not published with no rows (21 Dec 2026): that is not known, never 0."""
from datetime import date

from openpyxl import Workbook

from edots.workings.portals.flipkart import FlipkartClient
from edots.workings.sale.workbook import SaleWorkbook

SOLD, NONE_FBF, LATE = date(2026, 12, 19), date(2026, 12, 20), date(2026, 12, 21)


def client():
    fk = FlipkartClient.__new__(FlipkartClient)

    def metrics(body, view):
        day = body["filters"][0]["range_from"]
        fbf = len(body["filters"]) == 2
        if day == f"{LATE}" or (day == f"{NONE_FBF}" and fbf):
            return {"data": []}
        return {"data": [{"gross_units": 5, "cancellation_units": 1}, {"gross_units": 2, "cancellation_units": 0}]}
    fk._metrics = metrics
    return fk


def test_a_day_not_published_has_no_key_and_a_real_zero_stays():
    gross, cancel = client().fbf_units([SOLD, NONE_FBF, LATE])
    assert dict(gross) == {SOLD: 7, NONE_FBF: 0}
    assert dict(cancel) == {SOLD: 1, NONE_FBF: 0}
    assert LATE not in gross


def test_the_zero_written_before_is_cleared_and_stays_blank(tmp_path):
    wb = Workbook()
    ws = wb.active
    ws["A1"] = date(2026, 12, 1)
    for c, v in enumerate(("GROSS", "RETURN", "Cancel", "NET"), 2):
        ws.cell(3, c, v)
    ws["B2"] = "FBF"
    for r, d in enumerate((SOLD, NONE_FBF, LATE), 4):
        ws.cell(r, 1, d)
        for c in (2, 3, 4):
            ws.cell(r, c, 0)
    ws["B4"] = 7
    wb.save(tmp_path / "s.xlsx")
    book = SaleWorkbook(tmp_path / "s.xlsx")
    for d in (SOLD, LATE):
        book.clear_zero(d, "FBF", ("GROSS", "CANCEL"))
    assert book.read(SOLD, "FBF", "GROSS") == 7                     # a number stays
    book.zero_fill([LATE], lambda d, block, metric: metric != "RETURN")
    assert book.read(LATE, "FBF", "GROSS") is None and book.read(LATE, "FBF", "RETURN") == 0
    assert book.month_sum(LATE, "FBF", "GROSS") == (7, [LATE])
