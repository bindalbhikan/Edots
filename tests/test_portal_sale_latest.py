"""Portal sale: Flipkart's Orders report runs about two days behind, so the daily run fills its newest days from
OMSGuru (FLIPKART) and Seller Hub metrics (FBF: gross and cancel, return left empty) until the report reaches them."""
from collections import Counter
from datetime import date

from ultron.workings.portal_sale import pipeline as p

D1, D2, D3, D4 = (date(2026, 12, d) for d in (10, 11, 12, 13))


def orders_through(day: date) -> p.Numbers:
    src = p.Numbers()
    src.values["GROSS"][(D1, "FLIPKART")] = 5
    src.cover(("FLIPKART", "FBF"), p.span(D1, day))
    return src


def oms_stub(days):
    out = p.Numbers()
    out.values["GROSS"].update({(D3, "FLIPKART"): 7, (D4, "FLIPKART"): 0})
    out.values["RETURN"][(D3, "FLIPKART")] = 1
    out.values["CANCEL"][(D3, "FLIPKART")] = 2
    out.cover({"FLIPKART"}, days)
    return out


def fbf_stub(days):
    return Counter({D3: 4, D4: 3}), Counter({D3: 1})


class Book:
    def __init__(self):
        self.cells = {}

    def write(self, day, block, metric, value):
        self.cells[(day, block, metric)] = value


def test_latest_days_come_from_omsguru_and_seller_hub():
    src, notes = orders_through(D2), []
    p.flipkart_latest(src, [D1, D2, D3, D4], notes, oms=oms_stub, fbf=fbf_stub)
    # D4 had no FLIPKART units in OMSGuru: left out, not 0
    assert src.covered["FLIPKART"] == {D1, D2, D3}
    assert src.covered["FBF"] == {D1, D2, D3, D4}
    assert (src.values["GROSS"][(D3, "FLIPKART")], src.values["RETURN"][(D3, "FLIPKART")],
            src.values["CANCEL"][(D3, "FLIPKART")]) == (7, 1, 2)
    assert src.values["GROSS"][(D4, "FBF")] == 3 and src.values["CANCEL"][(D3, "FBF")] == 1
    assert src.blank == {(D3, "FBF", "RETURN"), (D4, "FBF", "RETURN")}
    assert notes == ["FLIPKART 12 Dec: from OMSGuru until the Orders report reaches it",
                     "FBF 12 Dec to 13 Dec: gross and cancel from Seller Hub, return empty until the Orders report reaches it"]


def test_fbf_return_is_left_empty_in_the_workbook():
    src, notes = orders_through(D2), []
    p.flipkart_latest(src, [D1, D2, D3, D4], notes, oms=oms_stub, fbf=fbf_stub)
    book = Book()
    p.write_source(book, src, [D1, D2, D3, D4], notes)
    assert book.cells[(D3, "FBF", "GROSS")] == 4
    assert (D3, "FBF", "RETURN") not in book.cells
    assert book.cells[(D2, "FBF", "RETURN")] == 0          # a day the Orders report reached is written in full
    assert (D4, "FLIPKART", "GROSS") not in book.cells
    assert "FLIPKART left out: 13 Dec to 13 Dec (1 days)" in notes


def test_a_failing_latest_source_is_named_and_the_other_still_fills():
    def broken(days):
        raise RuntimeError("OMSGuru login refused")

    src, notes = orders_through(D2), []
    p.flipkart_latest(src, [D1, D2, D3, D4], notes, oms=broken, fbf=fbf_stub)
    assert src.covered["FLIPKART"] == {D1, D2}
    assert src.covered["FBF"] == {D1, D2, D3, D4}
    assert notes[0] == "FLIPKART latest days from OMSGuru failed: OMSGuru login refused"


def test_nothing_is_asked_when_the_orders_report_reaches_the_last_day():
    def never(days):
        raise AssertionError("not asked")

    src, notes = orders_through(D4), []
    p.flipkart_latest(src, [D1, D2, D3, D4], notes, oms=never, fbf=never)
    assert notes == [] and src.blank == set()


def test_nothing_is_asked_when_the_orders_report_gave_no_day():
    def never(days):
        raise AssertionError("not asked")

    notes = []
    p.flipkart_latest(p.Numbers(), [D1, D2], notes, oms=never, fbf=never)
    assert notes == []
