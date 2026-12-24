"""Business workbook: Gross is the sum of its parts on every row, in qty and value (owner, 14 Dec 2026).

The Myntra Nov-26 report of 10 Dec showed "all about you" sale 2,778, cancelled 165, RTO 299, customer return 777 and
net sale 1,263: 274 units were In Transit (not delivered yet on 2 Dec, when the order report was saved), and no table
showed them, so the figures did not add up. Every table now has IN TRANSIT and the value of every part."""
from datetime import date, datetime

import polars as pl
import pytest
from python_calamine import CalamineWorkbook

from edots.workings.business_report import myntra
from edots.workings.business_report.pipeline import in_transit_row, summary
from edots.workings.business_report.workbook import Report, build, complete_unknown, status_check

N, D = datetime(2026, 11, 1), datetime(2026, 10, 1)
PARTS = [("CANCELLED", "cq"), ("RTO", "rq"), ("CUSTOMER RETURN", "tq"), ("IN TRANSIT", "iq"), ("NET SALE", "nq")]


def _orders_and_returns():
    """Order lines as Myntra's Seller_Orders_Report gives them, the returns as its Seller_Returns_Report: the same mix
    as the Nov-26 case, in small numbers."""
    rows, ret = [], []

    def line(i, status, day="2026-11-10 10:00:00", value=500.0, brand="all about you"):
        rows.append({"order line id": str(i), "created on": day, "order status": status, "final amount": str(value),
                     "brand": brand, "article type": "Tops", "store order id": f"S{i}", "order release id": f"R{i}",
                     "style id": "1", "myntra sku code": "M1", "seller sku code": "S1", "size": "M", "po_type": "PPMP",
                     "total mrp": "999", "discount": "0", "seller price": "400", "cancellation reason": None,
                     "delivered on": None, "cancelled on": None, "rto creation date": None, "courier code": "X",
                     "city": "Surat", "state": "Gujarat", "ACCOUNT": "MAIN", "_order": 0})

    def back(i, kind, day="2026-11-20 10:00:00"):
        ret.append({"order_line_id": str(i), "type": kind, "return_created_date": day if kind == "Return" else None,
                    "order_rto_date": day if kind == "RTO" else None, "return_reason": "Fit Issue", "return_id": f"X{i}",
                    "status": "OK", "refunded_date": None, "exchange_id": None, "order_id": f"O{i}", "ACCOUNT": "MAIN",
                    "_order": 1})
    i = 0
    for status, n in (("C", 12), ("F", 2), ("SH", 3), ("PK", 1), ("WP", 1), ("RTO", 1)):
        for _ in range(n):
            i += 1
            line(i, status)
    # returns: 4 delivered lines came back, 1 shipped line was returned, 2 cancelled + 1 RTO-status lines are RTO
    for oli in (1, 2, 3, 4):
        back(oli, "Return")
    back(15, "Return")                     # Shipped in the order report, returned by the return sheet
    for oli in (13, 14, 20):
        back(oli, "RTO")                   # order report F (Myntra cancels an RTO once it is back) and RTO
    back(5, "Return", day="2026-12-20 10:00:00")       # after the window (Dec 14): not this month's return
    line(99, "C", day="2026-10-05 10:00:00", brand="DressBerry", value=800.0)
    o, r = pl.DataFrame(rows), pl.DataFrame(ret)
    return o, r


def _raw(**more):
    o, r = _orders_and_returns()
    master = pl.DataFrame({"Channel Name": ["MYNTRA"], "MYNTRA SKU CODE": ["M1"], "Channel Listing SKU Code": ["S1"],
                           **{c: ["x"] for c in myntra.MCOLS}})
    return myntra.raw_data_pl(o, r, master, pl.DataFrame(), **more)


def test_a_return_after_the_window_counts_only_where_an_order_is_followed_to_its_end():
    status = lambda raw: raw.filter(pl.col("ORDER LINE ID") == "5")["FINAL STATUS"].item()  # noqa: E731
    assert (status(_raw()), status(_raw(all_returns=True))) == ("Delivered", "Customer Return")


def test_myntra_statuses_of_the_case():
    raw = _raw().filter(pl.col("ORDER MONTH") == N)
    got = dict(raw.group_by("FINAL STATUS").len().iter_rows())
    # 20 lines: the 2 F lines and the RTO-status line came back as RTO (the return sheet comes first), so none is
    # Cancelled; returns 4 delivered + 1 shipped; in transit = 2 shipped + 1 packed + 1 WP with no return line;
    # delivered = 12 - 4 (line 5's return is after the window, so it stays Delivered)
    assert got == {"RTO": 3, "Customer Return": 5, "In Transit": 4, "Delivered": 8}
    assert sum(got.values()) == raw.height == 20


def _col(groups: list, subs: list, group: str, sub: str) -> int:
    cur = None
    for i, (g, s) in enumerate(zip(groups, subs)):
        cur = g if g not in (None, "") else cur
        if cur == group and s == sub:
            return i
    raise ValueError((group, sub))


def _report(unknown=None) -> Report:
    raw = _raw()
    return _with(myntra.report_pl(raw, pl.DataFrame(), []), unknown)


def _with(rep: Report, unknown) -> Report:
    rep.unknown = unknown or {}
    rep.min_orders = 1
    return rep


def _sheets(tmp_path, rep):
    out = tmp_path / "x.xlsx"
    build(rep, out)
    wb = CalamineWorkbook.from_path(str(out))
    return {n: wb.get_sheet_by_name(n).to_python() for n in wb.sheet_names}


def _check_rows(groups, subs, rows, value: bool):
    gq = _col(groups, subs, "SALE", "Gross Qty")
    gv = _col(groups, subs, "SALE", "Gross Value")
    checked = 0
    for row in rows:
        if not isinstance(row[gq], (int, float)) or row[0] in (None, ""):
            continue
        parts = [row[_col(groups, subs, g, "Qty")] for g, _ in PARTS]
        if any(not isinstance(x, (int, float)) for x in parts):
            continue
        assert sum(parts) == pytest.approx(row[gq]), row
        if value:
            vals = [row[_col(groups, subs, g, "Value")] for g, _ in PARTS]
            assert sum(vals) == pytest.approx(row[gv]), row
        checked += 1
    return checked


def test_every_row_adds_up_month_and_brand(tmp_path):
    s = _sheets(tmp_path, _report())
    month = s["MONTH WISE"]
    assert _check_rows(month[0], month[1], month[2:], True) == 3          # Oct, Nov, Total
    nov = next(r for r in month[2:] if isinstance(r[0], (datetime, date)) and r[0].month == 11)
    assert nov[_col(month[0], month[1], "IN TRANSIT", "Qty")] == 4
    assert nov[_col(month[0], month[1], "IN TRANSIT", "Value")] == 2000
    assert nov[_col(month[0], month[1], "RTO", "Value")] == 1500
    brands = s["BRAND WISE"]
    groups, subs = brands[1], brands[2]
    assert _check_rows(groups, subs, brands[3:], True) >= 3             # every brand, Total, and the month blocks
    # the brand blocks further down have their own headers: check them too
    starts = [i for i, r in enumerate(brands) if r[0] == "Month"]
    for i in starts:
        _check_rows(brands[i], brands[i + 1], brands[i + 2:i + 5], True)


def test_unknown_returns_make_in_transit_and_rto_value_dashes(tmp_path):
    rep = _report({k: {N} for k in ("rq", "tq", "tv", "nq", "nv")})
    s = _sheets(tmp_path, rep)
    month = s["MONTH WISE"]
    nov = next(r for r in month[2:] if isinstance(r[0], (datetime, date)) and r[0].month == 11)
    for g, sub in (("IN TRANSIT", "Qty"), ("IN TRANSIT", "Value"), ("RTO", "Value"), ("NET SALE", "Qty")):
        assert nov[_col(month[0], month[1], g, sub)] == "-", (g, sub)
    assert nov[_col(month[0], month[1], "CANCELLED", "Qty")] == 0      # cancelled stays known
    assert nov[_col(month[0], month[1], "CANCELLED", "Value")] == 0


def test_complete_unknown():
    u = complete_unknown({"rq": {N}, "gv": {D}})
    assert u["rv"] == {N, D} and u["iq"] == {N} and u["iv"] == {N, D} and u["cv"] == {D}
    assert complete_unknown({}) == {}


def test_a_status_no_column_counts_stops_the_workbook(tmp_path):
    raw = pl.DataFrame({"FINAL STATUS": ["Delivered", "Lost"]})
    assert status_check(raw) == ["FINAL STATUS not counted in any column: Lost"]
    rep = _report()
    rep.raw = rep.raw.with_columns(pl.when(pl.int_range(pl.len()) == 0).then(pl.lit("Lost"))
                                   .otherwise(pl.col("FINAL STATUS")).alias("FINAL STATUS"))
    with pytest.raises(ValueError, match="Lost"):
        build(rep, tmp_path / "x.xlsx")


def test_input_log_and_telegram_name_in_transit():
    raw = _raw()
    files = [{"kind": "ORDER", "month": date(2026, 11, 1), "saved": date(2026, 12, 2)},
             {"kind": "ORDER", "month": date(2026, 10, 1), "saved": date(2026, 11, 16)}]
    row = in_transit_row(files, raw)
    assert row[0] == "In Transit" and row[3] == 4 and "Nov-26" in row[2] and "02 Dec 2026" in row[2]
    assert "Oct-26" not in row[2]
    assert in_transit_row(files, raw.filter(pl.col("FINAL STATUS") != "In Transit")) is None
    rep = _report()
    from pathlib import Path
    assert "in transit 4" in summary(rep, Path("x.xlsx"))
