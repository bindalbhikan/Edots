"""AJIO: a blank invoice number (order line or ledger REFERENCE) matches nothing; such ledger lines are named."""
import polars as pl

from edots.workings.business_report import ajio


def _order(no, inv, status):
    return {"Cust Order No": no, "Seller SKU": "SKU1", "Cust Order Date": "Wed Oct 07 10:00:00 IST 2026", "Status": status,
            "Order Qty": "1", "Selling Price": "1000", "Invoice Value": "800", "Seller Invoice No": inv}


ORDERS = pl.DataFrame([_order("O1", None, "Cancelled"), _order("O2", " ", "Cancelled"), _order("O3", "INV3", "Delivered")])
LEDGER = pl.DataFrame({"DT": ["G4", "G4", "IC"], "REFERENCE": [None, "INV3", None], "DOCNO": ["D1", "D3", "D9"],
                       "AMOUNT": ["-5000", "-800", "100"], "CLEARINGDOCUMENTDATE": ["20.11.2026"] * 3,
                       "INVOICE REFERENCE NUMBER": [None, None, None]})
MASTER = pl.DataFrame({"Channel Name": ["AJIO"], "Channel Listing SKU Code": ["X"], "MY SKU": ["M"], "FINAL SKU": ["X"],
                       "FINAL MY SKU": ["M"], "DESIGN-NO": ["D"], "Brand": ["B"]})
RTV = pl.DataFrame(schema={c: pl.Utf8 for c in ["Cust Order No", "SELLER SKU", "RETURN ORDER NUMBER", "Return QTY",
                                                "Return Created Date", "Return Type"]})


def test_blank_invoice_matches_no_ledger_line():
    raw = ajio.raw_data(ORDERS, RTV, LEDGER, MASTER)
    got = {r["CUST ORDER NO"]: (r["INVOICE PAID"], r["CREDIT NOTE DEBIT"], r["PAYMENT STATUS"]) for r in raw.iter_rows(named=True)}
    assert got == {"O1": (None, None, "Not Applicable"), "O2": (None, None, "Not Applicable"),
                   "O3": (800.0, None, "Settled")}


def test_ledger_lines_on_no_order_line_are_listed():
    raw = ajio.raw_data(ORDERS, RTV, LEDGER, MASTER)
    left = ajio.unmatched_ledger(raw, LEDGER)
    assert sorted(left["DOCNO"].to_list()) == ["D1", "D9"]
    assert left.filter(pl.col("REFERENCE").is_null() & (pl.col("DT") == "G4")).height == 1


def test_blank_order_id_matches_no_omsguru_row(tmp_path):
    """The same for OMSGuru: a line with no order id does not take the status of an OMSGuru row with none."""
    from edots.workings.business_report import oms
    path = oms.write(tmp_path / "AJIO OMSGURU REPORT OCT-26.xlsx",
                     [["2026-10-07", "Ajio", None, "S1", 1, "Cancelled", 100], ["2026-10-07", "Ajio", "A1", "S1", 1, "Delivered", 100]])
    lines = oms.read([path])
    raw = pl.DataFrame({"ORDER ID": [None, "A1"], "FINAL SKU": ["S1", "S1"]})
    found, used = oms.match(raw, "ORDER ID", lines)
    assert found.to_list() == [-1, 1] and used == {1}
    assert lines["ORDER"].to_list() == [None, "A1"]


def test_a_line_cancelled_in_part_is_not_cancelled(tmp_path):
    """25 Dec 2026 (audit): 2 pieces, one cancelled and one delivered, are 2 rows in OMSGuru and one line in AJIO's report, which took the
    first row's word and became Cancelled. The cancelled rows come last on both sides."""
    from edots.workings.business_report import oms
    path = oms.write(tmp_path / "AJIO OMSGURU REPORT NOV-26.xlsx",
                     [["2026-11-25", "Ajio Api", o, "S1", 1, s, 100] for o in ("A1", "A2") for s in ("Cancelled", "Delivered")])
    lines = oms.read([path])
    raw = pl.DataFrame({"ORDER ID": ["A1", "A2", "A2"], "FINAL SKU": ["S1"] * 3, "FINAL STATUS": ["Delivered", "Cancelled", "Delivered"]})
    found, _ = oms.match(raw, "ORDER ID", lines)
    assert oms.status_of(raw, found, lines)[1].to_list() == ["Delivered", "Cancelled", "Delivered"]
