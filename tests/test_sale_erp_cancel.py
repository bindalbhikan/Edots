"""Sale report CANCEL from the ERP: the day is the date in Trans. Remarks, never the voucher date."""
from datetime import date, datetime

from edots.workings.sale import erp_cancel as ec


def row(remark, portal="MYNTRA", firm="EXPT", qty=1, voucher=datetime(2026, 12, 7), kind="Cancel"):
    return {"Stock Type": kind, "Trans. Remarks": remark, "Order Portal Name": portal, "Order Firm Name": firm,
            "Qty (Pcs.)": qty, "Voucher Date": voucher, "Voucher No.": "00740/GRP"}


def test_remark_day():
    assert ec.remark_day("CANCLE 06-12-2026 NEW BARCODE") == date(2026, 12, 6)
    assert ec.remark_day("CANCEL 6.12.26") == date(2026, 12, 6)
    assert ec.remark_day("CANCEL 13-08-2026 AND 14-08-26") is None      # two days: not guessed
    assert ec.remark_day("CANCEL") is None


def test_cancels_by_remark_day_and_block():
    days = [date(2026, 12, 6), date(2026, 12, 7)]
    rows = [row("CANCLE 06-12-2026 NEW BARCODE"), row("CANCLE 06-12-2026", firm="DBCC"),
            row("CANCEL 06-12-2026", portal="FLIPKART", firm="-"), row("CANCEL 06-12-2026", firm="EXIM"),
            row("CANCEL 06-12-2026", portal="FSH", firm="-"), row("CANCEL", voucher=datetime(2026, 12, 7)),
            row("CANCEL 06-12-2026", kind="Fresh")]
    got, notes = ec.cancels_by_day(rows, days, myntra=["MYNTRA EXIM"])
    assert got == {(date(2026, 12, 6), "MYNTRA"): 2, (date(2026, 12, 6), "FLIPKART"): 1,
                   (date(2026, 12, 6), "MYNTRA EXIM"): 1}
    assert any("FSH" in n for n in notes) and any("no single date" in n for n in notes)


class Book:
    def __init__(self, cells):
        self.cells = dict(cells)

    def myntra_blocks(self, day):
        return []

    def blocks(self, day):
        return ["MYNTRA", "FLIPKART", "FBF", "SJIT", "TOTAL"]

    def has_metric(self, day, block, metric):
        return True

    def read(self, day, block, metric):
        return self.cells.get((day, block), 0)

    def write(self, day, block, metric, value, only_if_empty=False):
        self.cells[(day, block)] = value
        return True


def test_fill_skips_hand_typed_days_and_portal_blocks():
    nov, dec = date(2026, 11, 30), date(2026, 12, 6)
    book = Book({(nov, "MYNTRA"): 9, (dec, "FBF"): 4})
    notes = ec.fill_cancels(book, [nov, dec], [row("CANCEL 06-12-2026"), row("CANCEL 30-11-2026")])
    assert book.cells[(nov, "MYNTRA")] == 9                    # before 1 Dec: typed by hand, kept
    assert book.cells[(dec, "MYNTRA")] == 1 and book.cells[(dec, "FLIPKART")] == 0
    assert book.cells[(dec, "FBF")] == 4 and (dec, "SJIT") not in book.cells
    assert notes == []
