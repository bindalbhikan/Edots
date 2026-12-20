"""business_report/pnl.py: the simple P&L by order month, financial year and style."""
from datetime import datetime

import polars as pl
from python_calamine import CalamineWorkbook

from ultron.workings.business_report import pnl
from ultron.workings.business_report.workbook import Report


def _rep(unknown=None, settle=True):
    rows = [  # month, final my sku, my sku, qty, value, status, settlement
        (datetime(2026, 3, 1), "AB-1", "AB-1-M", 1, 1000.0, "Delivered", 700.0),
        (datetime(2026, 3, 1), "AB-1", "AB-1-L", 1, 1000.0, "Customer Return", -50.0),
        (datetime(2026, 4, 1), "AB-1", "AB-1-M", 2, 2000.0, "Delivered", 1400.0),
        (datetime(2026, 4, 1), "CD-2", "CD-2-S", 1, 500.0, "Delivered", 350.0),
        (datetime(2026, 4, 1), "CD-2", "CD-2-S", 1, 500.0, "RTO", None),
        (datetime(2026, 5, 1), "AB-1", "AB-1-M", 1, 1000.0, "Delivered", 700.0),
        (datetime(2026, 5, 1), "", "ZZ-9-M", 1, 800.0, "Delivered", 600.0),          # style not in the master
    ]
    raw = pl.DataFrame(rows, schema=["ORDER MONTH", "FINAL MY SKU", "MY SKU", "QTY", "SALE VALUE", "FINAL STATUS",
                                     "NET SETTLEMENT"], orient="row")
    return Report(portal="AJIO", raw=raw, raw_cols=raw.columns, value="SALE VALUE",
                  settle="NET SETTLEMENT" if settle else None, unknown=unknown or {})


COSTS = {"AB-1": 300.0, "CD-2": 150.0}


def _by_month(rep, costs=COSTS):
    rows, why = pnl.month_rows(rep, pnl.lines(rep, costs))
    return {r["M"].strftime("%b-%y"): r for r in rows}, why


def test_month_figures():
    m, why = _by_month(_rep())
    mar = m["Mar-26"]
    assert mar["GROSS SALE"] == 2000 and mar["NET SALE"] == 1000 and mar["LESS RETURNS"] == -1000
    assert mar["NET RECEIVED"] == 650 and mar["LESS PORTAL CHARGES"] == -350
    assert mar["LESS PRODUCT COST"] == -300 and mar["GROSS PROFIT"] == 350
    assert abs(mar["GROSS PROFIT %"] - 0.35) < 1e-9
    apr = m["Apr-26"]                                        # 2 x 300 + 150 cost; the RTO line counts in returns
    assert apr["GROSS SALE"] == 3000 and apr["NET SALE"] == 2500 and apr["LESS PRODUCT COST"] == -750
    assert apr["GROSS PROFIT"] == 1750 - 750
    assert m["May-26"]["LESS PRODUCT COST"] is None and m["May-26"]["GROSS PROFIT"] is None   # a style without cost
    assert why["cost"] and why["payment"] == [] and why["part"] == []


def test_unknown_months_are_dash_never_zero():
    m, why = _by_month(_rep(unknown={"nv": {datetime(2026, 4, 1)}, "recv": {datetime(2026, 3, 1)}}))
    assert m["Apr-26"]["NET SALE"] is None and m["Apr-26"]["GROSS PROFIT"] is None
    assert m["Mar-26"]["NET RECEIVED"] is None and m["Mar-26"]["GROSS PROFIT"] is None
    assert m["Mar-26"]["GROSS SALE"] == 2000
    m, _ = _by_month(_rep(settle=False))
    assert all(r["NET RECEIVED"] is None for r in m.values())


def test_part_paid_month_is_dash():
    rep = _rep()
    rep.raw = rep.raw.with_columns(pl.when(pl.col("ORDER MONTH") == datetime(2026, 4, 1)).then(None)
                                   .otherwise(pl.col("NET SETTLEMENT")).alias("NET SETTLEMENT"))
    m, why = _by_month(rep)
    assert m["Apr-26"]["NET RECEIVED"] is None and why["part"]


def test_year_total_and_labels():
    m, _ = _by_month(_rep())
    year = [m["Apr-26"], m["May-26"]]
    t = pnl.total(year)
    assert t["NET SALE"] == 2500 + 1800 and t["GROSS PROFIT"] is None    # May's cost is not known: the year is "-"
    assert pnl.total([m["Apr-26"]])["GROSS PROFIT"] == 1000
    assert pnl.fy(datetime(2026, 3, 1).date()) == 2025 and pnl.fy(datetime(2026, 4, 1).date()) == 2026
    assert pnl.fy_label(2026, [r["M"] for r in year]) == "TOTAL FY 2026-27 (APR-26 TO MAY-26)"


def test_workbook(tmp_path):
    rep = _rep()
    path = pnl.write(rep, tmp_path / pnl.file_name("AJIO", datetime(2026, 3, 1), datetime(2026, 5, 1)), COSTS, "test")
    assert path.name == "AJIO P&L MAR-26 TO MAY-26.xlsx"
    with CalamineWorkbook.from_path(str(path)) as wb:
        assert wb.sheet_names == ["P&L", "SKU WISE", "NOTES"]
        rows = wb.get_sheet_by_name("P&L").to_python()
        sku = wb.get_sheet_by_name("SKU WISE").to_python()
        notes = wb.get_sheet_by_name("NOTES").to_python()
    labels = [r[0] for r in rows]
    assert "TOTAL FY 2025-26 (MAR-26 TO MAR-26)" in labels and "TOTAL FY 2026-27 (APR-26 TO MAY-26)" in labels
    may = rows[labels.index("May-26")]
    assert may[pnl.COLS.index("GROSS PROFIT") + 1] == "-"
    skus = [r[0] for r in sku[3:]]
    assert skus[:3] == ["AB-1", "ZZ-9", "CD-2"] and skus[-1] == "TOTAL"
    assert any(r[0] == "ZZ-9" for r in notes)                # the style without a cost is named


def _month_paid(rows, recv_all=True):
    raw = pl.DataFrame([(datetime(2026, 6, 1), "AB-1", "AB-1-M", 1, 1000.0, st, net) for st, net in rows],
                       schema=["ORDER MONTH", "FINAL MY SKU", "MY SKU", "QTY", "SALE VALUE", "FINAL STATUS",
                               "NET SETTLEMENT"], orient="row")
    rep = Report(portal="FLIPKART", raw=raw, raw_cols=raw.columns, value="SALE VALUE", settle="NET SETTLEMENT",
                 unknown={}, recv_all=recv_all)
    rows_, why = pnl.month_rows(rep, pnl.lines(rep, COSTS))
    return rows_[0]["NET RECEIVED"], why["part"]


def test_cancelled_rto_and_unsettled_returns_never_make_a_month_part_paid():
    """15 Dec 2026, the first real Flipkart P&L: cancelled lines and returns before payment have no settlement, and
    counting them as unpaid left 8 of 10 months "-"."""
    rows = [("Delivered", 700.0)] * 9 + [("Cancelled", None)] * 5 + [("RTO", None)] * 3 + [("Customer Return", None)] * 4
    recv, part = _month_paid(rows)
    assert recv == 6300.0 and part == []


def test_a_return_whose_money_is_still_with_us_leaves_the_month_part_paid():
    """AJIO pays a return's invoice before its credit note takes it back: the month's received money is too high
    until then, so the month is "-"."""
    rows = [("Delivered", 700.0)] * 8 + [("Customer Return", 700.0)] * 2
    recv, part = _month_paid(rows)
    assert recv is None and len(part) == 1
    recv, part = _month_paid([("Delivered", 700.0)] * 8 + [("Customer Return", -40.0)] * 2)
    assert recv == 5520.0 and part == []


def test_pnl_figures_are_to_the_paisa():
    assert pnl.figures(None, 0.1 + 0.2, 0.3, 702464.710000001, None)["NET RECEIVED"] == 702464.71
