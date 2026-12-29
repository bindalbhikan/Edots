"""Business report (owner, 16 Nov 2026): returns / RTO from the return sheet only, dated from the order month's 1st
to the next month's 14th."""
from datetime import date, datetime

import polars as pl

from edots.workings.business_report import ajio, flipkart


def test_flipkart_window():
    returns = pl.DataFrame({"order_item_id": ["OI:1", "OI:2", "OI:3", "OI:4"],
                            "return_approval_date": ["2026-10-20", "2026-11-14 23:00:00", "2026-11-15", "2026-11-02"],
                            "return_status": ["completed", "completed", "completed", "cancelled"]})
    month = pl.DataFrame({"oi": ["1", "2", "3", "4"], "_om": [datetime(2026, 10, 1)] * 4})
    got = flipkart.windowed_returns(returns, month)
    assert got["oi"].to_list() == ["1", "2"]         # the 15th is out; a cancelled return is out
    # the daily claims list and the orders master follow an order to its end
    assert flipkart.windowed_returns(returns, month, all_returns=True)["oi"].to_list() == ["1", "2", "3"]


def test_a_flipkart_return_is_as_the_newest_file_has_it():
    """26 Dec 2026: returns still open in their month's file, cancelled by the customer since, were called not received."""
    returns = pl.DataFrame({"order_item_id": ["OI:1", "OI:2", "OI:1", "OI:2", "OI:3"], "return_id": ["R1", "R2", "R1", "R2", "R3"],
                            "return_approval_date": ["2026-10-20"] * 5, "return_status": ["init", "init", "cancelled", "completed", "init"]})
    month = pl.DataFrame({"oi": ["1", "2", "3"], "_om": [datetime(2026, 10, 1)] * 3})
    got = flipkart.windowed_returns(returns, month)
    assert got.select("oi", "return_status").rows() == [("2", "completed"), ("3", "init")]


def test_a_flipkart_sale_paid_again_after_its_refund():
    sheet = lambda *rows: pl.DataFrame([{"Order item ID": f"OI:{i}", "NEFT ID": n, "Payment Date": day, "Sale Amount (Rs.)": sale, "Refund (Rs.)": back,  # noqa: E731
                                         "Bank Settlement Value (Rs.)": net} for i, n, day, sale, back, net in rows])
    got = flipkart.settlement(sheet(("1", "N1", "2026-10-20", "560", "0", "450"), ("1", "N2", "2026-10-27", "560", "-560", "0"),
                                    ("2", "N1", "2026-10-20", "560", "-560", "-50")))
    assert got.select("oi", "SOLD", "SALE VALUE", "REFUND").rows() == [("1", 1120.0, 560.0, -560.0), ("2", 560.0, 560.0, -560.0)]


def test_ajio_window():
    rtv = pl.DataFrame({"Cust Order No": ["A", "B", "C"], "SELLER SKU": ["s", "s", "s"],
                        "Return Created Date": ["Wed Sep 30 23:21:44 IST 2026", "Sat Nov 14 10:00:00 IST 2026",
                                                "Sun Nov 15 10:00:00 IST 2026"]})
    month = pl.DataFrame({"key": ["A|s", "B|s", "C|s"], "_om": [datetime(2026, 10, 1)] * 3})
    got = ajio.windowed_rtv(rtv, month)
    assert got["Cust Order No"].to_list() == ["B"]   # before the order month and after the 14th are out
    assert ajio.windowed_rtv(rtv, month, all_returns=True)["Cust Order No"].to_list() == ["B", "C"]


def test_months_without_their_return_reports_are_not_known():
    """A month's returns need its own and the next month's return report, per account with orders: else "-"."""
    from edots.workings.business_report.pipeline import returns_not_known
    f = lambda kind, m, acc="": {"kind": kind, "month": m, "account": acc}  # noqa: E731
    files = [f("RETURN", date(2025, 7, 1)), f("RETURN", date(2025, 8, 1)), f("RETURN", date(2025, 9, 1))]
    months = {datetime(2025, m, 1) for m in (6, 7, 8, 9)}
    assert returns_not_known(files, months) == {datetime(2025, 6, 1), datetime(2025, 9, 1)}
    my = [f("ORDER", date(2026, 10, 1), "MAIN"), f("ORDER", date(2026, 10, 1), "DBCC"),
          f("RETURN", date(2026, 10, 1), "MAIN"), f("RETURN", date(2026, 11, 1), "MAIN"), f("RETURN", date(2026, 10, 1), "DBCC")]
    assert returns_not_known(my, {datetime(2026, 10, 1)}) == {datetime(2026, 10, 1)}   # DBCC's Nov partial missing
    my.append(f("RETURN", date(2026, 11, 1), "DBCC"))
    assert returns_not_known(my, {datetime(2026, 10, 1)}) == set()


def test_flipkart_raw_polars_small():
    """raw_data: status from the window, sale value from the Sales Report first, settlement summed."""
    text = lambda d: pl.DataFrame(d, schema={k: pl.Utf8 for k in d})  # noqa: E731
    orders = text({"order_item_id": ["OI:1", "OI:2", "OI:3"], "order_id": ["A", "B", "C"],
                   "order_date": ["2026-10-02 10:00:00", "2026-10-03 11:00:00", "2026-10-04 12:00:00"],
                   "sku": ["X-TOP-1", "SKU:Y-DRESS-2", "Z"], "fsn": ["f"] * 3, "product_title": ['"T"'] * 3,
                   "quantity": ["1", "2", "1"], "fulfilment_type": ["x"] * 3,
                   "order_item_status": ["RETURNED", "DELIVERED", "CANCELLED"],
                   "return_reason": [None] * 3, "return_sub_reason": [None] * 3, "return_id": [None] * 3,
                   "order_cancellation_date": [None, None, "2026-10-05 00:00:00"], "dispatched_date": [None] * 3,
                   "order_delivery_date": [None] * 3, "dispatch_sla_breached": [None] * 3,
                   "pickup_logistics_partner": ["E", None, None], "delivery_logistics_partner": [None, "D", None]})
    returns = text({"order_item_id": ["OI:2", "OI:2"], "return_approval_date": ["2026-10-20 00:00:00.5", "2026-11-20"],
                    "return_status": ["completed", "completed"], "return_type": ["courier_return", "customer_return"],
                    "return_id": ["R1", "R2"], "return_result": ["ok", "ok"], "return_reason": ["r", "r2"],
                    "return_sub_reason": ["s", "s2"], "quantity": ["2", "1"],
                    "reverse_logistics_tracking_id": ["RTr:FMPR1", "RTr:FMPR2"], "return_completion_date": ["22/10/2026", "2026-11-25"]})
    master = text({"Channel Name": ["Flipkart"], "Channel Listing SKU Code": ["Y-DRESS-2"], "MY SKU": ["m"],
                   "FINAL SKU": ["f"], "FINAL MY SKU": ["fm"], "DESIGN-NO": ["D9"], "Brand": ["BR"]})
    settled = text({"Order item ID": ["1", "1"], "NEFT ID": ["N1", "N2"], "Payment Date": ["2026-10-10", "2026-10-12"],
                    "Sale Amount (Rs.)": ["500", "0"], "Bank Settlement Value (Rs.)": ["300", "-10"]})
    raw = flipkart.raw_data(orders, returns, master, settled, {"D9": "Dresses"})
    by = {r["ORDER ITEM ID"]: r for r in raw.iter_rows(named=True)}
    assert {k: r["FINAL STATUS"] for k, r in by.items()} == {"1": "Delivered", "2": "RTO", "3": "Cancelled"}   # RETURNED without a line
    assert by["2"]["RETURN ID"] == "R1" and by["2"]["BRAND"] == "BR" and by["2"]["CATEGORY"] == "Dresses"
    assert by["2"]["RETURN AWB"] == "RTr:FMPR1" and by["1"]["RETURN AWB"] is None and "RETURN AWB" not in flipkart.RAW_COLS
    assert by["2"]["RETURN BACK ON"] == date(2026, 10, 22)
    moving = flipkart.raw_data(orders, returns.with_columns(return_status=pl.lit("init")), master, settled)
    assert moving["RETURN BACK ON"].is_null().all()                 # the day of a return on its way is only the promised one
    assert by["1"]["CATEGORY"] == "Tops" and by["3"]["CATEGORY"] == "Not Mapped" and by["1"]["BRAND"] == "Not Mapped"
    assert by["1"]["NET SETTLEMENT"] == 290 and by["1"]["SALE VALUE"] == 500 and by["1"]["NEFT ID"] == "N2"
    assert by["1"]["PAYMENT STATUS"] == "Settled" and by["2"]["PAYMENT STATUS"] == "Not Applicable"
    assert by["1"]["COURIER"] == "E" and by["2"]["COURIER"] == "D" and by["1"]["PRODUCT TITLE"] == "T"
    assert flipkart.returned_units(raw, returns).to_list() == [0.0, 2.0, 0.0]
    # a sale taken back by a Sale Amount below 0; and one paid again since, which adds up to its sale
    assert by["1"]["SALE REVERSED"] is None and "SALE REVERSED" not in flipkart.RAW_COLS
    for amounts, back in ((["500", "-500"], -500.0), (["500", "-500", "500"], None)):
        paid = text({"Order item ID": ["1"] * len(amounts), "NEFT ID": ["N1", "N2", "N3"][:len(amounts)], "Payment Date": ["2026-10-10"] * len(amounts),
                     "Sale Amount (Rs.)": amounts, "Bank Settlement Value (Rs.)": ["1"] * len(amounts)})
        assert flipkart.raw_data(orders, returns, master, paid)["SALE REVERSED"].drop_nulls().to_list() == ([back] if back else [])


def test_return_window_not_over_until_the_tail_reaches_the_14th():
    """A next month's PARTIAL return report saved before that month's 15th reaches only the day before it was saved
    (the 10th's run: to the 9th), so the month's returns are not known yet: "-" in the business report."""
    from edots.workings.business_report.pipeline import returns_not_known
    f = lambda kind, m, saved=None, partial=False: {"kind": kind, "month": m, "account": "", "partial": partial,  # noqa: E731
                                                    "saved": saved}
    files = [f("ORDER", date(2026, 11, 1)), f("RETURN", date(2026, 11, 1), date(2026, 12, 2)),
             f("RETURN", date(2026, 12, 1), date(2026, 12, 10), partial=True)]
    months = {datetime(2026, 11, 1)}
    assert returns_not_known(files, months) == months                       # tail to 9 Dec: window to 14 Dec not over
    assert returns_not_known(files, months, open_tail=True) == set()        # only the open tail: the 10th's run
    files[-1]["saved"] = date(2026, 12, 15)
    assert returns_not_known(files, months) == set()                        # the 15th's run reaches the 14th
    files[-1].update(partial=False, saved=date(2026, 12, 3))
    assert returns_not_known(files, months) == set()                        # a whole month's report
