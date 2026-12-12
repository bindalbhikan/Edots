"""Daily sale: a blank cell (its source failed or did not cover the day) is not known: "-", out of the Total and named,
never 0; a known 0 shows as 0."""
from datetime import date, datetime

import xlsxwriter

from ultron.workings.sale import pipeline as sp
from ultron.workings.sale.workbook import SaleWorkbook

D1, D2, D3 = date(2026, 12, 1), date(2026, 12, 2), date(2026, 12, 3)


def _book(tmp_path, cells: dict) -> SaleWorkbook:
    """A December sheet with blocks FLIPKART and FBF; cells: (day, block, metric) -> value (missing = blank)."""
    path = tmp_path / "SALE REPORT.xlsx"
    wb = xlsxwriter.Workbook(str(path))
    ws = wb.add_worksheet("DEC-26")
    day = wb.add_format({"num_format": "dd-mm-yy"})
    ws.write_datetime(0, 0, datetime(2026, 12, 1), day)
    col = {}
    for i, block in enumerate(("FLIPKART", "FBF")):
        ws.write(1, 1 + 4 * i, block)
        for j, m in enumerate(("GROSS", "RETURN", "Cancel", "NET")):
            ws.write(2, 1 + 4 * i + j, m)
            col[(block, m.upper())] = 1 + 4 * i + j
    for r in range(31):
        d = date(2026, 12, r + 1)
        ws.write_datetime(3 + r, 0, datetime(d.year, d.month, d.day), day)
        for (blk, m), c in col.items():
            v = cells.get((d, blk, m))
            if v is not None:
                ws.write_number(3 + r, c, v)
    ws.write(34, 0, "TOTAL")
    wb.close()
    return SaleWorkbook(path)


def test_read_gives_none_for_blank(tmp_path):
    book = _book(tmp_path, {(D1, "FBF", "GROSS"): 0, (D1, "FLIPKART", "GROSS"): 7})
    assert book.read(D1, "FBF", "GROSS") == 0
    assert book.read(D1, "FLIPKART", "GROSS") == 7
    assert book.read(D2, "FBF", "GROSS") is None


def test_day_table_shows_dash_and_leaves_it_out(tmp_path):
    cells = {(d, "FLIPKART", m): v for d in (D1, D2) for m, v in (("GROSS", 10), ("CANCEL", 0))}
    cells |= {(D1, "FBF", "GROSS"): 5, (D1, "FBF", "CANCEL"): 1}          # FBF failed on the 2nd: its cells are blank
    text = sp.telegram_report(_book(tmp_path, cells), D2, ["FBF skipped (login)"])
    day_table, month_table = text.split("</pre>")[:2]
    fbf = next(line for line in day_table.splitlines() if line.startswith("FBF"))
    assert fbf.split()[1:] == ["-", "-"]
    flip = next(line for line in day_table.splitlines() if line.startswith("Flipkart"))
    assert flip.split()[1:] == ["10", "0"]                                 # a known 0 cancel is 0, not "-"
    assert "Total*" in day_table and "10" in day_table.splitlines()[-1] or "Total* " in day_table
    assert "without FBF" in text
    # the month to date: FBF's 2nd is not known, so its figure is marked and the day named
    assert "5*" in month_table and "FBF 02 Dec" in text


def test_today_report_failed_source(tmp_path):
    text = sp.today_report({"FLIPKART": 4, "FBF": None}, {"FLIPKART": 0, "FBF": None}, ["FBF skipped (x)"])
    fbf = next(line for line in text.splitlines() if line.startswith("FBF"))
    assert fbf.split()[1:] == ["-", "-"]
    assert "Total*" in text and "without FBF" in text


def test_dashboard_publishes_null_for_unknown(tmp_path):
    book = _book(tmp_path, {(D1, "FLIPKART", "GROSS"): 3, (D1, "FBF", "GROSS"): 0})
    data = sp.dashboard_data(book, D2, [])
    d1, d2 = data["days"][-2:]
    assert d1["gross"] == {"Flipkart": 3, "FBF": 0}
    assert d2["gross"] == {"Flipkart": None, "FBF": None}


def test_portal_sale_month_text_names_left_out_days(tmp_path):
    from ultron.workings.portal_sale import pipeline as ps
    cells = {(d, "FLIPKART", m): v for d in (D1, D2, D3) for m, v in (("GROSS", 10), ("RETURN", 1), ("CANCEL", 1))}
    cells |= {(D1, "FBF", m): v for m, v in (("GROSS", 5), ("RETURN", 0), ("CANCEL", 0))}
    book = _book(tmp_path, cells)
    text = ps.report_text(book, D3, [])
    fbf = next(line for line in text.splitlines() if line.startswith("FBF"))
    assert fbf.split()[1] == "5*"
    assert "FBF 02 Dec, 03 Dec" in text
    flip = next(line for line in text.splitlines() if line.startswith("FLIPKART"))
    assert flip.split()[1:] == ["30", "3", "3", "24"]
