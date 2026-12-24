"""Reorder list (owner, 24 Dec 2026): pieces to make per size from sale pace, stock and returns."""
from collections import Counter
from datetime import date, timedelta
from types import SimpleNamespace

import pytest
from python_calamine import CalamineWorkbook

from edots.workings.core.xlsx import write_sheets
from edots.workings.reorder import pipeline as R

FIRST = date(2026, 11, 24)                 # the first of the 30 days before 24 Dec
PLAN = R.Plan()


def rows_of(sold, stock, *, last=None, making=None, returns=None):
    last = last or {s: date(2026, 12, 23) for s in sold}
    return {r["SKU"]: r for r in R.work_out(Counter(sold), last, Counter(stock), making or {}, returns or R.Returns(), PLAN, FIRST)}


def test_pieces_are_the_period_less_stock_and_pieces_being_made():
    r = rows_of({"A-1-M": 60}, {"A-1-M": 20}, making={"A-1-M": 15})["A-1-M"]
    assert (r["A DAY"], r["NEED"], r["PIECES TO MAKE"], r["DAYS LEFT"]) == (2, 90, 55, 17.5)
    assert r["RETURN %"] is None                                     # not known is not 0 %
    assert rows_of({"A-1-M": 60}, {"A-1-M": -5})["A-1-M"]["PIECES TO MAKE"] == 90


def test_returned_pieces_are_sold_again_with_the_nearest_known_rate():
    returns = R.Returns(Counter({"A-1-M": 100, "A-1-L": 5, "B-2-M": 95}), Counter({"A-1-M": 40, "A-1-L": 5, "B-2-M": 5}))
    assert returns.rate("A-1-M") == (0.4, "SKU")
    assert returns.rate("A-1-L") == (45 / 105, "STYLE")              # 5 units say nothing about a rate
    assert returns.rate("C-3-M") == (0.25, "ALL")
    assert rows_of({"A-1-M": 60}, {"A-1-M": 0}, returns=returns)["A-1-M"]["PIECES TO MAKE"] == 54


def test_a_size_that_ran_out_keeps_the_pace_it_sold_at():
    last = {"A-1-M": FIRST + timedelta(days=9), "A-1-L": FIRST + timedelta(days=9), "A-1-S": FIRST}
    rows = rows_of({"A-1-M": 30, "A-1-L": 30, "A-1-S": 7}, {"A-1-M": 0, "A-1-L": 1, "A-1-S": 0}, last=last)
    assert [(rows[s]["OVER DAYS"], rows[s]["A DAY"]) for s in ("A-1-M", "A-1-L", "A-1-S")] == [(10, 3), (30, 1), (7, 1)]


def test_a_due_style_brings_every_short_size_and_no_other_style():
    sold = {"A-1-L": 30, "A-1-M": 30, "A-1-S": 30, "B-2-M": 30, "C-3-M": 9}
    stock = {"A-1-L": 30, "A-1-M": 5, "A-1-S": 500, "B-2-M": 30, "C-3-M": 0}
    got = R.to_make(list(rows_of(sold, stock).values()), PLAN)
    assert [(r["SKU"], r["PIECES TO MAKE"]) for r in got] == [("A-1-M", 40), ("A-1-L", 15)]   # B lasts 30 days, C sold too little
    assert R.size_sheet(got) == (["STYLE", "M", "L", "TOTAL"], [["A-1", 40, 15, 55], ["TOTAL", 40, 15, 55]])


@pytest.mark.parametrize("today, newest", [(date(2026, 12, 24), 11), (date(2026, 12, 15), 10), (date(2027, 1, 10), 11)])
def test_only_months_whose_return_window_is_over(today, newest):
    assert R.closed_months(today)[0] == date(2026, newest, 1) and len(R.closed_months(today)) == 3


class Folder:
    def __init__(self, files):
        self.files = files

    def children(self):
        return self.files

    def download(self, name, dest):
        if name not in self.files:
            return None
        dest.write_bytes(self.files[name])
        return dest

    def subfolder(self, name, create=False):
        return self

    def put(self, src, mime=""):
        self.files[src.name] = src.read_bytes()


def test_the_run_from_the_sources_to_the_workbook(monkeypatch, tmp_path):
    head = "MONTH,PORTAL,MY SKU,QTY,ORDER STATUS\n"
    months = R.closed_months(date.today())
    template = f"AJIO {months[0]:%b-%y}".upper() + " TEMPLATE.csv"
    returns = Folder({template: (head + "x,AJIO,a-1-m,15,Delivered\nx,AJIO,A-1-M,5,Return\n").encode()})
    ready = Folder({R.ready_stock.LIST: write_sheets(tmp_path / "l.xlsx", [("S", ["SKU", "QTY"], [["RS-1-M", 100], ["A-1-M", 0]])]).read_bytes()})
    out = Folder({})
    folders = {R.ready_stock.FOLDER: ready, R.FOLDER: out}
    monkeypatch.setenv("RETURN_DRIVE_FOLDER_ID", "x")
    monkeypatch.setattr(R, "agent_folder", lambda name, create=False: folders[name])
    monkeypatch.setattr(R, "DriveFolder", lambda _id: returns)
    monkeypatch.setattr(R, "output_dir", lambda _bot: tmp_path)
    csv = b"Item SkuCode,Qty\nA-1-M,4\nRS-1-M,100\n"
    client = SimpleNamespace(warehouses=lambda: [], export_inventory=lambda wait_minutes: csv)
    monkeypatch.setattr(R.clients, "omsguru", lambda: client)

    def line(sku, qty, status="Shipped"):
        return {"day": date.today() - timedelta(days=1), "status": status, "qty": qty, "skus": [(sku, qty)] if sku else []}
    monkeypatch.setattr(R, "order_lines", lambda _c, _d: ([line("A-1-M", 60), line("A-1-M", 50, "Cancelled"), line("RS-1-M", 30),
                                                           line("COMBO-1", 3), line("", 2)], {}))
    sent = {}
    monkeypatch.setattr(R.dashboard, "publish", lambda key, data: sent.update({key: data}))
    monkeypatch.setattr(R.telegram, "send", lambda text: sent.update(text=text))
    monkeypatch.setattr(R.telegram, "send_document", lambda path, caption: sent.update(file=path))
    assert R.run(SimpleNamespace(no_upload=False, no_telegram=False)) == 0

    with CalamineWorkbook.from_path(str(sent["file"])) as wb:
        sheets = {n: wb.get_sheet_by_name(n).to_python() for n in wb.sheet_names}
    assert sheets["SIZE SHEET"] == [["STYLE", "M", "TOTAL"], ["A-1", 64, 64], ["TOTAL", 64, 64]]       # 2 a day x 75 % x 45 - 4
    assert sheets["READY STOCK"][1][2] == "RS-1-M" and sheets["READY STOCK"][1][-2:] == [34, 100]
    assert sheets["NOT IN STOCK FILE"][1] == ["COMBO-1", 3]
    assert R.FILE in out.files and sent["reorder"]["pieces"] == 64 and "A-1" in sent["text"]
    notes = " ".join(sent["reorder"]["notes"])
    assert "2 units on order lines without a SKU" in notes and "Return figures not there: MYNTRA" in notes and R.MAKING in notes

    del ready.files[R.ready_stock.LIST]
    with pytest.raises(RuntimeError, match="MASTER-SKU"):                 # its typed stock would pass for counted pieces
        R.run(SimpleNamespace(no_upload=True, no_telegram=True))
