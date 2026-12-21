"""Sale today: MYNTRA from the Seller API (open lines created today) + OMSGuru's cancelled units; OMSGuru is the
backup per account. Live check 23 Nov 2026: GROSS 118 both ways, Cancel 6."""
from collections import Counter
from datetime import date, datetime

from edots.workings.portals import myntra_api
from edots.workings.sale import pipeline

TODAY = date(2026, 11, 23)
NAMES = {"45111": "BINDAL EXPORTS LIMITED - MYNTRA", "47460": "BINDAL EXPORTS LIMITED - Myntra DressBerry CC",
         "37863": "BINDAL EXPORTS LIMITED - Flipkart", "99999": "BINDAL EXPORTS LIMITED - Myntra Other"}
UNITS = Counter({(TODAY, "45111"): 51, (TODAY, "47460"): 48, (TODAY, "37863"): 300, (TODAY, "99999"): 4})
CANCEL = Counter({(TODAY, "45111"): 3, (TODAY, "47460"): 2})


def _lines(n, day=TODAY):
    return [{"createdOn": datetime(day.year, day.month, day.day, 10), "quantity": 1} for _ in range(n)]


class _Api:
    def __init__(self, lines):
        self.lines = lines

    def open_lines(self, start, end):
        return self.lines


def test_the_api_counts_myntra_and_omsguru_adds_its_cancellations(monkeypatch):
    open_by = {"MAIN": _lines(48) + _lines(5, date(2026, 11, 22)), "DBCC": _lines(46)}
    monkeypatch.setattr(myntra_api.MyntraApi, "for_account", classmethod(lambda cls, acc, oms=None: _Api(open_by[acc])))
    notes = []
    gross, cancel = pipeline.myntra_live(None, TODAY, UNITS, CANCEL, NAMES, notes)
    assert gross == {"MYNTRA": 48 + 3 + 46 + 2, "MYNTRA OTHER": 4} and cancel["MYNTRA"] == 5       # the channel with no API account counts OMSGuru's 4
    assert notes == ["Myntra BINDAL EXPORTS LIMITED - Myntra Other: OMSGuru (no Seller API account)"]


def test_an_account_whose_api_fails_counts_omsguru_and_is_named(monkeypatch):
    def for_account(cls, acc, oms=None):
        if acc == "DBCC":
            raise myntra_api.MyntraApiError("OMSGuru channel 47460 (DBCC) holds no Myntra API token")
        return _Api(_lines(48))
    monkeypatch.setattr(myntra_api.MyntraApi, "for_account", classmethod(for_account))
    notes = []
    gross, _ = pipeline.myntra_live(None, TODAY, UNITS, CANCEL, NAMES, notes)
    assert gross == {"MYNTRA": 48 + 3 + 48, "MYNTRA OTHER": 4}
    assert any(n.startswith("Myntra DBCC: Seller API failed, OMSGuru used") for n in notes)


def test_a_difference_between_the_two_is_named(monkeypatch):
    monkeypatch.setattr(myntra_api.MyntraApi, "for_account", classmethod(lambda cls, acc, oms=None: _Api(_lines(50))))
    notes = []
    pipeline.myntra_live(None, TODAY, UNITS, CANCEL, NAMES, notes)
    assert "Myntra MAIN: Seller API 50 open, OMSGuru 48 (live orders since)" in notes


def test_new_oms_marketplace_is_listed_before_first_sale_and_counted_once():
    from collections import Counter
    from datetime import date
    from edots.workings.sale.oms_sales import blocks_of, report_blocks
    from edots.workings.sale.pipeline import today_report

    names = {"1": "Seller - LimeRoad", "2": "Second seller - LIMEROAD", "3": "Seller - Snapdeal"}
    assert report_blocks(names).count("LIMEROAD") == 1
    day = date(2026, 11, 27)
    units = Counter({(day, "1"): 2, (day, "2"): 3, (day, "3"): 8, (day, "unknown"): 4})
    gross, missing = blocks_of(units, names)
    assert gross == {(day, "LIMEROAD"): 5}
    assert missing == {"unknown": 4}
    assert "limeroad" in today_report({"LIMEROAD": 5}, {}, []).lower()


def test_a_new_myntra_account_has_its_own_columns_after_myntra(tmp_path):
    from openpyxl import load_workbook
    from edots.workings.core.xlsx import write_sheets
    from edots.workings.sale.oms_sales import block_for, portal_of, report_blocks
    from edots.workings.sale.returns import portal_block
    from edots.workings.sale.workbook import SaleWorkbook
    assert block_for("BINDAL EXIM - MYNTRA EXIM") == "MYNTRA EXIM" and portal_of("MYNTRA EXIM") == "MYNTRA"
    assert {block_for(n) for n in NAMES.values()} == {"MYNTRA", "FLIPKART", "MYNTRA OTHER"}
    assert block_for("BINDAL EXPORTS LIMITED - Myntra PPMP") == "MYNTRA"
    assert "MYNTRA EXIM" in report_blocks({"64106": "BINDAL EXIM - MYNTRA EXIM"})
    assert portal_block("Myntra_Exim_EK", ["MYNTRA EXIM"]) == "MYNTRA EXIM" and portal_block("Myntra_Main_TLPL_FL", ["MYNTRA EXIM"]) == "MYNTRA"
    day, metrics = date(2026, 12, 1), ["GROSS", "RETURN", "Cancel", "NET"]
    path = write_sheets(tmp_path / "s.xlsx", [("DEC-26", ["December"] + [""] * 12, [
        ["", "MYNTRA", "", "", "", "SJIT", "", "", "", "Total", "", "", ""], ["", *metrics * 3],
        [day, 215, 100, 0, "", 7, 1, 0, "", "", "", "", ""],
        *([date(2026, 12, d), *[""] * 12] for d in range(2, 32)), ["TOTAL", *[""] * 12],
        ["", "", "", "", "=C35/E35*100", "", "", "", "=G35/I35*100", "", "", "", "=K35/M35*100"]])])
    book = SaleWorkbook(path)
    book.ensure_blocks(book.month_sheet(2026, 12), ["MYNTRA EXIM"])
    book.write(day, "MYNTRA EXIM", "GROSS", 16)
    book.save()
    ws = load_workbook(path)["DEC-26"]
    assert list(SaleWorkbook.layout(ws)[0]) == ["MYNTRA", "MYNTRA EXIM", "SJIT", "TOTAL"]
    assert [ws.cell(4, c).value for c in (2, 3, 6, 10, 14)] == [215, 100, 16, 7, "=SUM(B4,F4,J4)"]
    # the row under Total follows the new columns: RETURN / NET * 100 of its own block
    assert [c.value for c in ws[36] if c.value] == ["=C35/E35*100", "=G35/I35*100", "=K35/M35*100", "=O35/Q35*100"]
    assert pipeline.in_order(["NYKAA", "MYNTRA EXIM", "LIMEROAD"])[6:] == ["MYNTRA", "MYNTRA EXIM", "SJIT", "NYKAA", "LIMEROAD"]
