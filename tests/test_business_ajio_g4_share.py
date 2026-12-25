"""AJIO business report: a line of an invoice with no invoice value (0 in the order report) still gets its part of the G4,
and a line left at PO created / Ready to ship with a shipment date counts as shipped once its file is old."""
from datetime import date, datetime

import polars as pl

from edots.workings.business_report import ajio

MASTER = pl.DataFrame(schema={c: pl.Utf8 for c in (
    "Channel Name", "Channel Listing SKU Code", "MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "Brand")})
LEDGER_COLS = ["DT", "REFERENCE", "DOCNO", "AMOUNT", "DOCDATE", "CLEARINGDOCUMENTDATE", "INVOICE REFERENCE NUMBER"]


def _order(sku: str, status: str, value: str, price: str, day: str = "Sat Aug 01 10:00:00 IST 2026",
           shipped: str | None = "Sun Aug 02 10:00:00 IST 2026") -> dict:
    return {"Cust Order No": "O1", "Seller SKU": sku, "Cust Order Date": day, "Status": status, "Order Qty": "1",
            "Selling Price": price, "Invoice Value": value, "Seller Invoice No": "INV1", "FWD Shipment Date": shipped}


def test_g4_is_shared_by_sale_value_when_a_line_has_no_invoice_value():
    orders = pl.DataFrame([_order("A", "Delivered", "400", "500"), _order("B", "PO created", "0", "500")])
    ledger = pl.DataFrame([{"DT": "G4", "REFERENCE": "INV1", "DOCNO": "D1", "AMOUNT": "-799.2", "DOCDATE": "15.09.2026",
                            "CLEARINGDOCUMENTDATE": "20.09.2026", "INVOICE REFERENCE NUMBER": None}],
                          schema={c: pl.Utf8 for c in LEDGER_COLS})
    raw = ajio.raw_data(orders, None, ledger, MASTER)
    paid = dict(zip(raw["SELLER SKU"], raw["INVOICE PAID"]))
    assert paid == {"A": 399.6, "B": 399.6}                  # not A 799.2 and B 0
    assert sum(paid.values()) == 799.2                         # no rupee counted twice


def test_po_created_with_a_shipment_date_is_shipped_once_the_file_is_old():
    orders = pl.DataFrame([
        _order("A", "PO created", "400", "500"),                                 # went out on 2 Aug
        _order("B", "PO created", "400", "500", shipped=None),                   # never went out
        _order("C", "Delivered", "400", "500", day="Sun Nov 15 10:00:00 IST 2026", shipped="Mon Nov 16 10:00:00 IST 2026"),
    ])
    raw = ajio.raw_data(orders, None, None, MASTER)
    assert dict(zip(raw["SELLER SKU"], raw["FINAL STATUS"])) == {"A": "Delivered", "B": "In Transit", "C": "Delivered"}


def test_an_order_is_still_with_us_by_its_status_and_the_pickup_not_by_the_shipment_date():
    new = [_order(sku, status, "400", "500", day="Tue Dec 22 10:00:00 IST 2026", shipped="Tue Dec 22 11:00:00 IST 2026")
           for sku, status in (("A", "PO created"), ("B", "PO created"), ("C", "Shipped"))]
    orders = pl.DataFrame([{**o, "FWD AWB": f"{i}.0", "Pickup Timestamp": "Wed Dec 23 10:00:00 IST 2026" if i == 2 else None} for i, o in enumerate(new, 1)])
    raw = ajio.raw_data(orders, None, None, MASTER)
    assert raw["FWD AWB"].to_list() == ["1", "2", "3"]
    assert dict(raw.select("SELLER SKU", ajio.not_picked_up(raw).alias("x")).iter_rows()) == {"A": True, "B": False, "C": False}


def test_a_cancelled_line_of_the_invoice_gets_no_part_of_the_g4():
    orders = pl.DataFrame([_order("A", "Delivered", "400", "500"), _order("B", "Cancelled", "0", "500", shipped=None)])
    ledger = pl.DataFrame([{"DT": "G4", "REFERENCE": "INV1", "DOCNO": "D1", "AMOUNT": "-399.6", "DOCDATE": "15.09.2026",
                            "CLEARINGDOCUMENTDATE": "20.09.2026", "INVOICE REFERENCE NUMBER": None}],
                          schema={c: pl.Utf8 for c in LEDGER_COLS})
    raw = ajio.raw_data(orders, None, ledger, MASTER)
    assert dict(zip(raw["SELLER SKU"], raw["INVOICE PAID"])) == {"A": 399.6, "B": 0.0}


def test_a_piece_cancelled_out_of_a_parcel_that_went_out_is_cancelled_and_gets_no_part():
    """The order report gives it the parcel's status (Delivered); only its Cancelled Qty tells."""
    lines = [("A", "165", "0", "1"), ("B", "130", "104.45", "0"), ("C", "130", "104.45", "0")]
    orders = pl.DataFrame([{**_order(sku, "Delivered", value, price), "Cancelled Qty": gone} for sku, price, value, gone in lines])
    ledger = pl.DataFrame([{"DT": "G4", "REFERENCE": "INV1", "DOCNO": "D1", "AMOUNT": "-208.72", "DOCDATE": "15.09.2026",
                            "CLEARINGDOCUMENTDATE": "20.09.2026", "INVOICE REFERENCE NUMBER": None}],
                          schema={c: pl.Utf8 for c in LEDGER_COLS})
    raw = ajio.raw_data(orders, None, ledger, MASTER)
    assert dict(zip(raw["SELLER SKU"], raw["FINAL STATUS"])) == {"A": "Cancelled", "B": "Delivered", "C": "Delivered"}
    assert dict(zip(raw["SELLER SKU"], raw["INVOICE PAID"])) == {"A": 0.0, "B": 104.36, "C": 104.36}


def test_an_invoice_cleared_for_a_day_to_come_is_not_paid_yet():
    row = {"DT": "G4", "REFERENCE": "INV1", "DOCNO": "D1", "AMOUNT": "-399.6", "DOCDATE": "15.09.2026",
           "CLEARINGDOCUMENTDATE": "28.12.2026", "INVOICE REFERENCE NUMBER": None}
    lines = pl.DataFrame([row], schema={c: pl.Utf8 for c in LEDGER_COLS})
    assert ajio.ledger(lines, date(2026, 12, 25))["paid"].to_list() == [None]
    assert ajio.ledger(lines, date(2026, 12, 28))["paid"].to_list() == [datetime(2026, 12, 28)]
