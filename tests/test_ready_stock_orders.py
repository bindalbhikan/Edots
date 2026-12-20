"""Ready stock orders: READY STOCK MASTER SHEET.xlsx is the only list of ready stock SKUs (owner, 20 Dec 2026). A style
removed or renamed in the master leaves ORDER SHEET.xlsx on the next run; the rows of listed styles stay, REMARK too."""
from __future__ import annotations

from datetime import datetime

from ultron.workings.ready_stock_orders import pipeline as p


def row(order: str, sku: str, status: str = "New", remark: str = "") -> list:
    return [datetime(2026, 12, 10, 10, 0), "", "AJIO", order, sku, 1, status, remark]


def test_rows_of_styles_the_master_no_longer_lists_are_removed():
    # 17 Dec 2026: the owner replaced the DRESS styles with RD-KNT ones in the master
    sheets = {"DEC-26": [row("A-1", "DRESS-YE-B40-L", remark="old"), row("A-2", "RD-KNT-D1-S21-BLACK-S", remark="keep"),
                         row("A-3", "RD-KNT-D1-S24-RED-M")]}
    skus = {"RD-KNT-D1-S21-BLACK": "VOLCO-PUNA", "RD-KNT-D1-S24-RED": "VOLCO-PUNA"}
    names, out, added, changed, removed = p.merge(["DEC-26"], sheets, {}, skus)
    assert removed == 1
    assert [r[4] for r in out["DEC-26"]] == ["RD-KNT-D1-S21-BLACK-S", "RD-KNT-D1-S24-RED-M"]
    assert out["DEC-26"][0][7] == "keep"
    assert (added, changed) == ([], 0)


def test_a_renamed_style_keeps_only_its_new_name():
    sheets = {"DEC-26": [row("A-1", "OLD-NAME-M")]}
    found = p.ready_lines([{"order": "A-9", "ordered": datetime(2026, 12, 18, 9, 0), "channel": "1", "status": "New",
                            "skus": [("NEW-NAME-M", 2)]}], {"NEW-NAME": ""}, {"1": "AJIO"})
    names, out, added, changed, removed = p.merge(["DEC-26"], sheets, found, {"NEW-NAME": ""})
    assert removed == 1
    assert [r[4] for r in out["DEC-26"]] == ["NEW-NAME-M"]
    assert len(added) == 1


def test_nothing_removed_while_every_style_is_listed():
    sheets = {"DEC-26": [row("A-1", "DRESS-YC-B40-L"), row("A-2", "DRESS-YC-B40")]}
    names, out, added, changed, removed = p.merge(["DEC-26"], sheets, {}, {"DRESS-YC-B40": ""})
    assert removed == 0 and len(out["DEC-26"]) == 2
