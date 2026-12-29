"""Payment Pending: a missing PAYMENT report makes its months' payment not known ("-", named), never low or Pending, and
the PAYMENT sheet leaves those months out of its Total."""
from datetime import date, datetime

import polars as pl
from python_calamine import CalamineWorkbook

from edots.workings.business_report import pipeline as bp
from edots.workings.business_report.workbook import Report, build


def _f(kind: str, account: str, m: int, year: int = 2026) -> dict:
    return {"kind": kind, "account": account, "month": date(year, m, 1), "name": f"{kind}-{account}-{m}", "partial": False}


def test_missing_payment_report_per_account_and_month():
    files = [_f("ORDER", a, m) for a in ("MAIN", "DBCC") for m in (8, 9, 10, 11)]
    files += [_f("PAYMENT", "MAIN", m) for m in (8, 9, 10, 11)] + [_f("PAYMENT", "DBCC", m) for m in (8, 10, 11)]
    months = {datetime(2026, m, 1) for m in (8, 9, 10, 11)}
    got, names = bp.payment_not_known(files, months, date(2026, 11, 1), ["MAIN", "DBCC"])
    assert got == {datetime(2026, 8, 1), datetime(2026, 9, 1)}        # DBCC's Sep-26 payments may hold their lines
    assert names == ["DBCC PAYMENT: Sep-26"]
    got, names = bp.payment_not_known(files + [_f("ORDER", "FMCC", 11)], months, date(2026, 11, 1), ["MAIN", "DBCC", "FMCC"])
    assert datetime(2026, 11, 1) in got and "FMCC PAYMENT: none" in names


def test_mark_payment_not_known_names_and_marks():
    raw = pl.DataFrame({"ORDER MONTH": [datetime(2026, 9, 1), datetime(2026, 10, 1)],
                        "PAYMENT STATUS": ["Payment Pending", "Payment Pending"]})
    files = [_f("ORDER", "", m) for m in (9, 10)] + [_f("PAYMENT", "", m) for m in (8, 10)] + [_f("MONTHLY", "", 9)]
    unknown, lg = {"recv": set()}, []
    raw2, names = bp.mark_payment_not_known(unknown, raw, files, [""], date(2026, 10, 1), lg)
    assert unknown["recv"] == {datetime(2026, 9, 1)} and names == ["PAYMENT: Sep-26"]
    assert raw2["PAYMENT STATUS"].to_list() == ["No Payment Report", "Payment Pending"]
    assert any(r[0] == "Report missing" and r[2] == "PAYMENT: Sep-26" for r in lg)
    assert any(r[0] == "Not known: Payment" and "Sep-26" in r[2] for r in lg)
    # Flipkart: a monthly file is the payment of a month with no Settled Transactions file
    unknown, lg = {"recv": set()}, []
    raw2, names = bp.mark_payment_not_known(unknown, raw, files, [""], date(2026, 10, 1), lg, kinds=("PAYMENT", "MONTHLY"))
    assert unknown["recv"] == set() and names == []


def test_an_account_whose_payments_are_missing_hides_no_unpaid_order_of_another():
    sep, octo = datetime(2026, 9, 1), datetime(2026, 10, 1)
    raw = pl.DataFrame({"ACCOUNT": ["MAIN", "EXIM", "MAIN", "EXIM", "EXIM"], "ORDER MONTH": [sep, sep, octo, octo, octo], "PAYMENT STATUS": ["Payment Pending"] * 4 + ["Settled"]})
    files = [_f(k, "MAIN", m) for k in ("ORDER", "PAYMENT") for m in (9, 10)] + [_f("ORDER", "EXIM", m) for m in (9, 10)]
    unknown, lg = {}, []
    out, names = bp.mark_payment_not_known(unknown, raw, files, ["MAIN", "EXIM"], date(2026, 10, 1), lg)
    assert out["PAYMENT STATUS"].to_list() == ["Payment Pending", "No Payment Report", "Payment Pending", "No Payment Report", "Settled"]
    assert unknown["recv"] == {sep, octo} and names == ["EXIM PAYMENT: none"]              # the report's own months stay "-": their totals would be low


def test_payment_sheet_shows_dash_and_leaves_the_month_out(tmp_path):
    j, f = datetime(2026, 1, 1), datetime(2026, 2, 1)
    n = 600
    raw = pl.DataFrame({"ORDER MONTH": [j] * n + [f] * n, "ORDER DATE": [j] * n + [f] * n, "BRAND": ["B"] * 2 * n,
                        "CATEGORY": ["C"] * 2 * n, "QTY": [1.0] * 2 * n, "FINAL STATUS": ["Delivered"] * 2 * n,
                        "REASON": [""] * 2 * n, "V": [100.0] * 2 * n, "NS": [None] * n + [80.0] * n})
    rep = Report(portal="X", raw=raw, raw_cols=list(raw.columns), value="V", settle="NS", min_orders=1,
                 pay_table=[("Net Settlement", "NS")], unknown={"recv": {j}}, recv_all=True, input_log=[])
    out = tmp_path / "p.xlsx"
    build(rep, out)
    rows = CalamineWorkbook.from_path(str(out)).get_sheet_by_name("PAYMENT").to_python()
    head = rows[1]
    jan = next(r for r in rows if r[0] == date(2026, 1, 1))
    total = next(r for r in rows if str(r[0]).startswith("Total"))
    assert jan[head.index("Net Qty")] == 600                       # the sale is known
    for h in ("Settled Qty", "Pending Qty", "Pending Value", "Net Settlement", "Settlement %"):
        assert jan[head.index(h)] == "-", h
    assert total[0] == "Total (known months)"
    assert total[head.index("Net Qty")] == 600 and total[head.index("Pending Qty")] == 0
    assert total[head.index("Settlement %")] == 0.8
