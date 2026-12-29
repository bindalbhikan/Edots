"""Business report Myntra in Polars (docs/libraries/06-polars.md): the helpers' rules."""
from datetime import datetime

import polars as pl

from edots.workings.business_report import myntra as m


def test_dates_in_the_three_iso_shapes_and_1970_dropped():
    s = pl.DataFrame({"d": ["2026-10-05", "2026-10-05 12:34:56", "2026-10-05 12:34:56.000", "1970-01-01", "", None, "x"]})
    got = s.select(m.pdt(pl.col("d")))["d"].to_list()
    assert got[:3] == [datetime(2026, 10, 5), datetime(2026, 10, 5, 12, 34, 56), datetime(2026, 10, 5, 12, 34, 56)]
    assert got[3:] == [None, None, None, None]


def test_commission_read_exactly_then_rounded_as_numpy():
    """16 Nov 2026: pandas read "13.145000000000001" as 13.145 and showed 13.14; the text rounds to 13.15."""
    s = pl.DataFrame({"c": ["13.145000000000001", "13.145", "2.675", "10"]})
    got = s.select(m.round2(m.pnum(pl.col("c"))))["c"].to_list()
    assert got == [13.15, 13.14, 2.68, 10.0]          # numpy's own results (the old reports): 13.145 -> 13.14, 2.675 -> 2.68


def test_ids_without_dot_zero_quote_or_nan():
    s = pl.DataFrame({"i": ["19170.0", "'12345", "nan", "None", None, "AB-1"]})
    assert s.select(m.pids(pl.col("i")))["i"].to_list() == ["19170", "12345", None, None, None, "AB-1"]


def test_rto_from_the_return_sheet_even_when_the_order_says_cancelled():
    """Owner, 17 Nov 2026: RTO / cancelled must match the return sheet (Myntra turns a returned RTO order to F)."""
    from edots.workings.business_report.myntra import raw_data_pl
    text = lambda d: pl.DataFrame(d, schema={k: (pl.Int64 if k == "_order" else pl.Utf8) for k in d})  # noqa: E731
    o = text({"ACCOUNT": ["MAIN"] * 4, "order line id": ["1", "2", "3", "4"], "created on": ["2026-10-02"] * 4,
                      "order status": ["F", "F", "C", "C"], "store order id": ["s"] * 4, "order release id": ["r"] * 4,
                      **{c: [None] * 4 for c in ["style id", "myntra sku code", "seller sku code", "brand", "article type",
                                                  "size", "po_type", "total mrp", "discount", "final amount", "seller price",
                                                  "cancellation reason", "delivered on", "cancelled on", "rto creation date",
                                                  "courier code", "city", "state"]}})
    r = text({"order_line_id": ["1", "3"], "type": ["RTO", "Return"], "return_created_date": [None, "2026-10-20"],
                      "order_rto_date": ["2026-10-10", None], "_order": [0, 0],
                      **{c: [None] * 2 for c in ["exchange_id", "return_id", "order_id", "return_reason", "status", "refunded_date"]}})
    master = text({"Channel Name": ["MYNTRA"], "MYNTRA SKU CODE": ["x"], "Channel Listing SKU Code": ["x"],
                           **{c: ["v"] for c in m.MCOLS}})
    d = raw_data_pl(o, r, master, pl.DataFrame())
    got = dict(zip(d["ORDER LINE ID"].to_list(), zip(d["FINAL STATUS"].to_list(), d["SUB STATUS"].to_list())))
    assert got["1"] == ("RTO", "RTO (order report: cancelled)")
    assert got["2"] == ("Cancelled", "Cancelled before dispatch")
    assert got["3"][0] == "Customer Return" and got["4"][0] == "Delivered"


def test_a_cancelled_order_that_myntra_calls_complete_is_cancelled():
    """25 Dec 2026: Myntra's order reports of Apr to Jun 2026 give status C to orders with a cancelled day and no delivered day, none ever
    paid: 389 of them were Delivered here, and "Not paid" in the payment reconciliation."""
    o = days({"order status": ["C", "C", "C", "F", "SH"], "cancelled on": ["2026-05-04 10:00:00", None, "2026-05-04", "2026-05-04", None],
              "delivered on": [None, "2026-05-09 11:00:00", "2026-05-03", None, None]})
    assert o.select(m._status().alias("s"))["s"].to_list() == ["F", "C", "C", "F", "SH"]


def days(cols: dict) -> pl.DataFrame:
    """An order report's status and day columns; the ones not given are empty."""
    n = len(cols["order status"])
    names = ["order status", "packed on", "fmpu date", "inscanned on", "shipped on", "delivered on", "cancelled on", "rto creation date"]
    return pl.DataFrame({c: cols.get(c, [None] * n) for c in names}, schema=dict.fromkeys(names, pl.Utf8))


def test_the_days_decide_not_the_status_letter():
    """25 Dec 2026 (audit): the letters of Apr to Jun 2026 are mixed up. 367 paid lines with a delivered day said F or RTO, and cancelled
    lines that were never packed have a pickup date."""
    d = "2026-05-04 10:00:00"
    o = days({"order status": ["F", "RTO", "RTO", "RTO", "F", "F", "F"],
              "packed on": [d, d, None, d, None, d, d], "fmpu date": [d, d, d, d, d, None, d], "shipped on": [d, d, None, d, None, None, None],
              "delivered on": [d, d, None, None, None, None, None], "cancelled on": [None, None, d, d, d, d, d]})
    got = o.select(m._status().alias("s"), m._picked().alias("p"), m._never_left().alias("n"))
    assert got["s"].to_list() == ["C", "C", "F", "RTO", "F", "F", "F"]
    assert got["p"].to_list() == [True, True, False, True, False, False, True]          # a pickup date alone is none
    assert got["n"].to_list() == [False, False, True, False, True, True, False]


def test_payment_files_with_total_convenience_commission_give_the_logistics_fee():
    """Myntra's newer payment files (Nov-26) name the logistics fee total_convenience_commission and have no
    Logistics_Commission: Settled_Amount = customer_paid_amt - Commission - TCS - TDS - that fee."""
    text = lambda d: pl.DataFrame(d, schema={k: pl.Utf8 for k in d})  # noqa: E731
    new = text({"Payment_Date": ["2026-11-27"], "utrNumber": ["U1"], "Order_Type": ["Forward"], "order_line_id": ["1"],
                "Seller_Id": ["32207"], "customer_paid_amt": ["594.0"], "Commission": ["2.829"], "TDS": ["0.566"],
                "IGST_TCS": ["0"], "CGST_TCS": ["0"], "SGST_TCS": ["0"], "total_convenience_commission": ["7.6464"],
                "Settled_Amount": ["582.959"]})
    old = text({"Payment_Date": ["2026-10-27"], "utrNumber": ["U2"], "Order_Type": ["Forward"], "order_line_id": ["2"],
                "Seller_Id": ["32207"], "customer_paid_amt": ["59.75"], "Commission": ["5.64"], "TDS": ["0.057"],
                "IGST_TCS": ["0.285"], "CGST_TCS": ["0"], "SGST_TCS": ["0"], "Logistics_Commission": ["5.07518"],
                "Settled_Amount": ["48.693"]})
    p = m.payments_pl(pl.concat([new, old], how="diagonal"))
    got = dict(zip(p["order_line_id"].to_list(), p["Logistics_Commission"].to_list()))
    assert got == {"1": 7.65, "2": 5.08}
    row = p.filter(pl.col("order_line_id") == "1").row(0, named=True)
    paid_less_fees = row["customer_paid_amt"] - row["Commission"] - row["TAX"] - row["Logistics_Commission"]
    assert abs(paid_less_fees - row["Settled_Amount"]) < 0.05          # each part rounded to the paisa


def test_a_sale_settled_without_the_customers_price_is_not_paid_too_much():
    """Nov-26: 2 lines of 80,000 have customer_paid_amt 0 and no commission beside a right settlement: the price is what the line's sum says."""
    p = pl.DataFrame({"customer_paid_amt": [0.0, 594.0, 0.0], "Commission": [0.0, 2.83, 0.0], "Logistics_Commission": [0.0, 7.65, 0.0],
                      "TAX": [0.57, 0.57, 0.0], "fwdAdditionalCharges": [0.0, 0.0, 0.0], "Settled_Amount": [535.26, 582.95, 0.0]})
    assert p.select(m.customer_paid().alias("x"))["x"].round(2).to_list() == [535.83, 594.0, 0.0]
