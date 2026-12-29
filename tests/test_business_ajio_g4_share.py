"""AJIO business report: a line of an invoice with no invoice value (0 in the order report) still gets its part of the G4,
and a line left at PO created / Ready to ship with a shipment date counts as shipped once its file is old."""
from datetime import date, datetime

import polars as pl

from edots.workings.business_report import ajio
from edots.workings.payment_recon import recon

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


def _june(*line: str) -> dict:
    """An order of June: old enough for its money to be due at the ledger's last payment."""
    return _order(*line, day="Mon Jun 01 10:00:00 IST 2026", shipped="Tue Jun 02 10:00:00 IST 2026")


# an order of November, not due yet: the reports reach that far, so June's "PO created" is an old status
LATER = {**_order("Z", "Delivered", "100", "150", day="Sun Nov 15 10:00:00 IST 2026"), "Cust Order No": "O9", "Seller Invoice No": "INV9"}


def test_a_line_saved_before_ajio_invoiced_it_takes_its_total_value_when_the_ledger_agrees():
    """Its month's order report still says 0, so the payment list had nothing to check it against and left its money out."""
    orders = pl.DataFrame([{**_june("A", "PO created", "0", "500"), "Total Value": "457.22"},
                           {**_june("B", "Delivered", "300", "400"), "Total Value": "300"}, LATER])
    raw = ajio.raw_data(orders, None, _ledger(("G4", "INV1", "D1", "-756.46", None, None)), MASTER)          # (457.22 + 300) less 0.1 %
    assert dict(zip(raw["SELLER SKU"], raw["INVOICE VALUE"])) == {"A": 457.22, "B": 300.0, "Z": 100.0}
    assert raw["INVOICE PAID"].sum() == 756.46
    rec = recon.reconcile("AJIO", raw, date(2026, 12, 29))
    total = recon.summary(rec).filter(pl.col("ORDER MONTH") == "TOTAL")
    assert total["RECEIVED"].item() == total["SHOULD GET"].item() == 756.46 and rec.no_value == 0 and not rec.claims.height


def test_a_line_ajio_paid_less_for_keeps_no_value_and_its_money_is_named():
    """A piece AJIO never invoiced has a Total Value too: the G4 is lower, so the value stays not known."""
    orders = pl.DataFrame([{**_june("A", "PO created", "0", "500"), "Total Value": "457.22"},
                           {**_june("B", "Delivered", "300", "400"), "Total Value": "300"}, LATER])
    raw = ajio.raw_data(orders, None, _ledger(("G4", "INV1", "D1", "-400", None, None)), MASTER)
    assert dict(zip(raw["SELLER SKU"], raw["INVOICE VALUE"])) == {"A": 0.0, "B": 300.0, "Z": 100.0}
    rec = recon.reconcile("AJIO", raw, date(2026, 12, 29))
    assert rec.no_value == 1 and rec.no_value_paid == 100.3                                                   # 400 less B's 299.70
    two = pl.DataFrame([{**_june("A", "PO created", "0", "500"), "Order Qty": "2", "Cancelled Qty": "1", "Total Value": "800"}])
    raw = ajio.raw_data(two, None, _ledger(("G4", "INV1", "D1", "-399.62", None, None)), MASTER)
    assert raw["INVOICE VALUE"].to_list() == [400.0]                                                            # one of the two went out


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


def _ledger(*lines: tuple) -> pl.DataFrame:
    """(DT, REFERENCE, DOCNO, AMOUNT, INVOICE REFERENCE NUMBER, PONO), all cleared."""
    return pl.DataFrame([{"DT": dt, "REFERENCE": ref, "DOCNO": doc, "AMOUNT": amount, "DOCDATE": "15.09.2026", "CLEARINGDOCUMENTDATE": "20.09.2026",
                          "INVOICE REFERENCE NUMBER": of, "PONO": po} for dt, ref, doc, amount, of, po in lines],
                        schema={c: pl.Utf8 for c in [*LEDGER_COLS, "PONO"]})


def _return(sku: str, challan: str, note: str | None, value: str, qty: str = "1", no: str = "RT1", kind: str = "RVP") -> dict:
    return {"RETURN ORDER NUMBER": no, "SELLER SKU": sku, "Cust Order No": "O1", "Return Created Date": "Mon Aug 10 10:00:00 IST 2026",
            "Return Type": kind, "Return QTY": qty, "Return Status": "RETURN_DELIVERED", "Cust Return Reason": "Size", "Credit Note Number": None,
            "Credit Note Value": note, "FWD B2B Invoice Amt": value, "Delivery Challan No": challan}


def _by_sku(raw: pl.DataFrame, column: str) -> dict:
    return {k: round(v, 2) if v is not None else None for k, v in zip(raw["SELLER SKU"], raw[column])}


def test_a_credit_note_goes_to_the_piece_that_came_back_not_to_its_neighbours():
    """Oct 2026: the return report was saved before AJIO wrote the credit note; the IC was spread over all pieces and delivered ones
    looked taken back (97 of 102 AJIO payment claims were false)."""
    orders = pl.DataFrame([_order(sku, "Delivered", value, "500") for sku, value in (("A", "100"), ("B", "200"), ("C", "300"))])
    ledger = _ledger(("G4", "INV1", "D1", "-599.43", None, None), ("IC", None, "D2", "300", "D1", "CH1"))
    for note in (None, "200"):                                       # B's note missing, and there
        returns = pl.DataFrame([_return("A", "CH1", "100", "100"), _return("B", "CH1", note, "200")], infer_schema_length=None)
        raw = ajio.raw_data(orders, returns.with_columns(pl.col("Credit Note Value").cast(pl.Utf8)), ledger, MASTER)
        assert _by_sku(raw, "CREDIT NOTE DEBIT") == {"A": -100.0, "B": -200.0, "C": None}
        assert _by_sku(raw, "INVOICE PAID") == {"A": 99.91, "B": 199.81, "C": 299.71}


def test_money_taken_back_twice_stays_on_the_returned_piece():
    """The second IC names a challan no return report has."""
    orders = pl.DataFrame([_order("A", "Delivered", "100", "500"), _order("B", "Delivered", "200", "500")])
    ledger = _ledger(("G4", "INV1", "D1", "-299.7", None, None), ("IC", None, "D2", "100", "D1", "CH1"), ("IC", None, "D3", "100", "D1", "CH9"))
    raw = ajio.raw_data(orders, pl.DataFrame([_return("A", "CH1", "100", "100")]), ledger, MASTER)
    assert _by_sku(raw, "CREDIT NOTE DEBIT") == {"A": -200.0, "B": None}


def test_a_piece_ajio_never_invoiced_gets_no_part_and_one_without_a_value_gets_what_is_over():
    orders = pl.DataFrame([_order("A", "Shipped", "346.41", "620"), _order("B", "PO created", "0", "940")])
    raw = ajio.raw_data(orders, None, _ledger(("G4", "INV1", "D1", "-346.08", None, None)), MASTER)
    assert _by_sku(raw, "INVOICE PAID") == {"A": 346.08, "B": 0.0}
    # two lines without a value that came back: their return says what AJIO invoiced for each, not the selling price
    orders = pl.DataFrame([_order("A", "PO created", "0", "660"), _order("B", "PO created", "0", "680")])
    returns = pl.DataFrame([_return(sku, "CH1", value, value, kind="RTO") for sku, value in (("A", "522.53"), ("B", "444.17"))])
    raw = ajio.raw_data(orders, returns, _ledger(("G4", "INV1", "D1", "-965.73", None, None), ("IC", None, "D2", "966.70", "D1", "CH1")), MASTER)
    assert _by_sku(raw, "NET SETTLEMENT") == {"A": -0.52, "B": -0.45}


def test_an_order_never_invoiced_nor_picked_up_did_not_go_out():
    orders = pl.DataFrame([{**_order("A", "PO created", "0", "500"), "Seller Invoice No": None}, _order("B", "PO created", "0", "500"),
                           _order("C", "Delivered", "400", "500", day="Sun Nov 15 10:00:00 IST 2026")])
    raw = ajio.raw_data(orders, None, None, MASTER)
    assert dict(zip(raw["SELLER SKU"], raw["FINAL STATUS"])) == {"A": "In Transit", "B": "Delivered", "C": "Delivered"}


def test_a_return_with_quantity_0_and_a_credit_note_came_back():
    orders = pl.DataFrame([_order("A", "Delivered", "400", "500"), _order("B", "Delivered", "400", "500")])
    returns = pl.DataFrame([_return("A", "CH1", "400", "400", qty="0"), _return("B", "CH2", None, "400", qty="0", no="RT2")])
    raw = ajio.raw_data(orders, returns, None, MASTER)
    assert dict(zip(raw["SELLER SKU"], raw["FINAL STATUS"])) == {"A": "Customer Return", "B": "Delivered"}
