"""What an OMSGuru order page says about a return: received or not, and whose piece it is."""
import sys
from datetime import datetime
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from edots.portals.omsguru import OmsGuruError
from edots.workings.portals.omsguru_returns import ReturnLookup, parse_order_page

LOOP = '<br><b>Tag Loop:</b><a class="md-trigger editable-click">Enter Tag Loop</a>'


def item(sku, status, log="", loop=""):
    """An item row as OMSGuru writes it; `loop` is what came between Qty and SKU in December 2026."""
    got = f"<dt>Return Log</dt><dd>{log} ( 2026-10-16) 1 Qty</dd>" if log else ""
    return (f'<tr data-id="1"><td>438797<br><b>Qty:</b> 1{loop}</td><td><p><span class="sku">{sku} - Womens Top - Blue</span><a></a></p><p>Packaging: <span class="label">'
            f'Transparent</span></p><span class="label status">{status}</span><div class="popover_status"><dl><dt>Return Reason</dt><dd>SIZE</dd>{got}</dl></div></td>'
            '<td>320</td><td>0</td><td>320</td></tr>')


def page(*items):
    return ('<div id="tab-details"><dl><dt>Shipment Tracker:</dt><dd>FMPP1 (Ekart)</dd></dl></div><div id="order-items"><table><thead><tr><th>Item</th></tr></thead><tbody>'
            + "".join(items) + "</tbody></table></div>")


class Client:
    workers = 1

    def __init__(self, **pages):
        self.pages = pages

    def search(self, term, kind="AWB"):
        return [k[1:] for k in self.pages] if term == "RT1" else []

    def get(self, url):
        return type("R", (), {"text": self.pages["p" + url.rsplit("/", 1)[-1]]})


def ask(sku, ours="", **pages):
    return ReturnLookup(Client(**pages)).lookup({"return_awb": "RT1", "order_id": "OD1", "sku": sku, "ours": ours})


def test_words_between_the_quantity_and_the_sku_do_not_become_the_sku():
    items, order = parse_order_page(page(item("ZQ-1-M51-L", "Return Received", "RT260858", LOOP), item("TOP-DW-1-M51-S", "Return Init")))
    assert [(i["sku"], i["status"], i["log"], i["received_on"]) for i in items] == [
        ("ZQ-1-M51-L", "Return Received", "RT260858", datetime(2026, 10, 16)), ("TOP-DW-1-M51-S", "Return Init", "", None)]
    assert order["forward_awb"] == "FMPP1" and order["carrier"] == "Ekart"


def test_a_page_whose_items_cannot_be_read_is_an_error_not_a_missing_piece():
    with pytest.raises(OmsGuruError):
        parse_order_page('<div id="order-items"><p>Qty: 1 ZQ-1-M51-L</p></div>')
    lookup = ReturnLookup(Client(p7="<div></div>"))
    found, failed = lookup.lookup_many([{"return_awb": "RT1", "sku": "A"}])
    assert not found and len(failed) == 1


def test_the_piece_is_found_by_the_portals_sku_by_ours_and_as_the_only_item():
    got = page(item("COORD-ED-1-N17-S", "Cancelled Return Received", "RT259710", LOOP))
    two = page(item("COORD-ED-1-N17-S", "Return Received", "RT259710"), item("TOP-A-L", "Delivered"))
    assert ask("FSH-COORD-ED-1-N17-S", p7=two)["received_row"]["Return Log ID"] == "RT259710"
    assert ask("FSH-COORD-GB-1-N17-S", "COORD-ED-1-N17-S", p7=two)["status"] == "Return Received"
    assert ask("FSH-COORD-GB-1-N17-S", p7=got)["received_row"]["Item SkuCode"] == "FSH-COORD-GB-1-N17-S"
    unknown = ask("FSH-COORD-GB-1-N17-S", p7=two)             # another item of the order says nothing about this one
    assert unknown["status"] == "" and unknown["received_row"] is None
    assert ask("FSH-TOP-A-L", p7=two)["received_row"] is None
