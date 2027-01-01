"""MASTER DATA's FIRST INWARD DATE from OMSGuru's stock log (owner, 31 Dec 2026)."""
from datetime import date, datetime
from types import SimpleNamespace

import pytest

from edots.workings.master_sheet import first_inward as F
from edots.workings.master_sheet import legacy as L
from edots.workings.master_sheet import pipeline as P

ARCHIVE = "User,Sku Code,Warehouse,Transaction,RackSpace,Qty,New InStock,Time,Notes\n"
EXPORT = "Id,Name,Name,Sku Code,Action,Qty,Date,Modifier,New In Stock,Notes\n"


def _archive(*lines):
    return (ARCHIVE + "".join(f"BE,{s},W,{a},,{q},{q},{t},{n}\n" for s, a, q, t, n in lines)).encode()


def _export(*lines):
    return (EXPORT + "".join(f'1,W,,{s},{a},{q},"{t}",,{q},{n}\n' for s, a, q, t, n in lines)).encode()


def test_only_new_stock_counts_and_virtual_stock_is_new_stock():
    first = {}
    F.add(first, _archive(("A-1-L", "Blocked", 1, "2024-01-01 10:00:00", "Order # S1"),
                          ("A-1-L", "Putaway", 1, "2024-01-02 10:00:00", "Return Received S1"),
                          ("A-1-L", "Manual Adjustments", -5, "2024-01-03 10:00:00", "Bulk Qty Update"),
                          ("A-1-L", "Manual Adjustments", 5, "2024-01-05 10:00:00", "Bulk Qty Update"),
                          ("A-1-L", "Virtual Stock", 10, "2024-01-04 09:00:00", "Virtual Qty 10"),
                          ("b-1-m", "", 6, "2024-02-01 10:00:00", "Bulk Qty Update")))
    assert first == {"A-1-L": (date(2024, 1, 4), "Virtual Stock", "Virtual Qty 10"), "B-1-M": (date(2024, 2, 1), "", "Bulk Qty Update")}
    F.add(first, _export(("A-1-L", "Putaway", 9, "September 03, 2026 01:00:54 PM", "In word"),
                         ("C-1-S", "Putaway", 9, "September 03, 2026 01:00:54 PM", "In word"),
                         ("D-1-S", "Listing Status Change", 0, "September 01, 2026 01:00:54 AM", "x")))
    assert first["A-1-L"][0] == date(2024, 1, 4) and first["C-1-S"][0] == date(2026, 9, 3) and "D-1-S" not in first
    # Warehouse 4's set-up: a piece on every SKU, off again minutes later
    F.add(first, _archive(("E-1-S", "Auto Putaway", 1, "2025-12-01 16:40:44", "Bulk Qty Update"),
                          ("E-1-S", "Auto Putaway", 50, "2025-12-08 11:00:00", "Bulk Qty Update")))
    assert first["E-1-S"][0] == date(2025, 12, 8)
    # the set-up counts only while the log has nothing else, whichever is read first
    F.add(first, _archive(("F-1-S", "Auto Putaway", 1, "2025-12-01 16:41:00", "Bulk Qty Update"),
                          ("E-1-S", "Auto Putaway", 1, "2025-12-01 16:41:00", "Bulk Qty Update")))
    assert first["F-1-S"] == (date(2025, 12, 1), "Auto Putaway", F.SET_UP_NOTE) and first["E-1-S"][0] == date(2025, 12, 8)
    F.add(first, _archive(("F-1-S", "Putaway", 4, "2026-02-03 10:00:00", "In word")))
    assert first["F-1-S"][0] == date(2026, 2, 3)
    assert F.add(first, EXPORT.encode()) == 0       # a warehouse with no entries in those days
    with pytest.raises(ValueError):
        F.inwards(b"Sku Code,Qty\nA,1\n")


def test_the_set_up_and_the_mapped_style_only_fill_a_style_without_a_date():
    rows = [_row("A-1", "A-1-S", "A-1"), _row("A-1", "A-1-L", "A-1"), _row("B-1", "B-1-S", "B-1"), _row("CG-1-P1", "CG-1-P1-L", "CG-1-P1"),
            _row("CG-1-P17", "CG-1-P17-L", "CG-1-P17"), _row("D-1", "D-1-L", "D-1")]
    product = L.MASTER_COLUMNS.index("Product SkuCode (Reference Only)")
    rows[3][product], rows[1][product], rows[5][product] = "CG-1-P17-L", "CG-1-P17-L", "OUT OF STOCK"
    set_up = (date(2025, 12, 1), "Auto Putaway", F.SET_UP_NOTE)
    first = {"A-1-S": set_up, "A-1-L": (date(2026, 1, 5), "", ""), "B-1-S": set_up, "CG-1-P17-L": (date(2023, 9, 23), "", "")}
    assert F.by_style(rows, first, P.plain_style) == {"A-1": date(2026, 1, 5), "B-1": date(2025, 12, 1),
                                                      "CG-1-P17": date(2023, 9, 23), "CG-1-P1": date(2023, 9, 23)}


def _row(my, size, style):
    row = [None] * len(L.MASTER_COLUMNS)
    for name, value in zip(("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU"), (my, size, None, style)):
        row[L.MASTER_COLUMNS.index(name)] = value
    return row


def test_every_size_has_the_earliest_size_s_date():
    rows = [_row("WU-1-M51", "WU-1-M51-L", "WU-1-M51"), _row("WU-1-M51", "WU-1-M51-S", "WU-1-M51"), _row("ZZ-1", "ZZ-1-L", "ZZ-1"),
            _row(None, None, None)]
    first = {"WU-1-M51-L": (date(2025, 4, 2), "", ""), "DB-WU-1-M51-XL": (date(2025, 4, 1), "", ""), "OOS": (date(2024, 1, 1), "", "")}
    dates = F.by_style(rows, first, P.plain_style)
    assert dates == {"WU-1-M51": date(2025, 4, 1)}
    assert F.dates_of(rows, dates) == [datetime(2025, 4, 1)] * 2 + [None, None]


class _Client:
    def __init__(self, fail=False):
        self.asked, self.house, self.fail = [], None, fail

    def warehouses(self):
        return {"1": "Warehouse 1", "2": "Warehouse 2"}

    def set_warehouse(self, house):
        self.house = house

    def stock_log_archives(self):
        return [(date(2026, 7, 1), date(2026, 7, 31), F.ARCHIVE + "jul-small", "jul-small"),
                (date(2026, 7, 1), date(2026, 7, 31), F.ARCHIVE + "jul", "jul"),
                (date(2026, 8, 1), date(2026, 8, 31), F.ARCHIVE + "aug", "aug")]

    def get(self, url):
        self.asked.append(url)
        day = {"jul-small": "2026-07-20", "jul": "2026-07-05", "aug": "2026-08-05"}[url]
        return SimpleNamespace(content=_archive(("A-1-L", "Putaway", 5, f"{day} 10:00:00", "In word")))

    def export_stock_log(self, start, end):
        if self.fail and self.house == "2":
            raise RuntimeError("not ready")
        self.asked.append((self.house, start, end))
        return _export(("B-1-L", "Putaway", 5, f"{start:%B %d, %Y} 10:00:00 AM", "In word"))


def test_the_logs_are_read_oldest_first_and_only_once(monkeypatch):
    client, first, read, notes = _Client(), {}, {}, []
    F.catch_up(client, first, read, date(2026, 9, 21), notes)
    assert client.asked == ["jul-small", "jul", "aug", ("1", date(2026, 9, 1), date(2026, 9, 15)), ("1", date(2026, 9, 16), date(2026, 9, 20)),
                            ("2", date(2026, 9, 1), date(2026, 9, 15)), ("2", date(2026, 9, 16), date(2026, 9, 20))]
    assert first["A-1-L"][0] == date(2026, 7, 5) and first["B-1-L"][0] == date(2026, 9, 1) and not notes
    client.asked = []
    F.catch_up(client, first, read, date(2026, 9, 21), notes)
    assert client.asked == []
    F.catch_up(client, first, read, date(2026, 9, 22), notes)
    assert client.asked == [("1", date(2026, 9, 21), date(2026, 9, 21)), ("2", date(2026, 9, 21), date(2026, 9, 21))]
    # an archive that comes late is still read, once, and an earlier day in it wins
    del read[F.ARCHIVE + "jul"]
    first["A-1-L"], client.asked = (date(2026, 7, 20), "", ""), []
    F.catch_up(client, first, read, date(2026, 9, 22), notes)
    assert client.asked == ["jul"] and first["A-1-L"][0] == date(2026, 7, 5)
    client.asked = []
    # long behind and OMSGuru slow: the run stops asking, and says what is left
    clock = iter(range(0, 10**6, 20 * 60))
    monkeypatch.setattr(F.time, "monotonic", lambda: next(clock))
    read.update({"1": date(2026, 9, 20), "2": date(2026, 9, 20)})
    F.catch_up(client, first, read, date(2026, 11, 21), notes)
    assert client.asked == [("1", date(2026, 9, 21), date(2026, 10, 5))] and len(notes) == 2 and "days left" in notes[0]
    assert read["1"] == date(2026, 10, 5) and read["2"] == date(2026, 9, 20)


def test_a_log_that_fails_keeps_what_was_read(tmp_path):
    class Folder:
        kept = None

        def download(self, name, dest):
            return self.kept

        def put(self, path):
            self.kept = path

    folder, notes, rows = Folder(), [], [_row("B-1", "B-1-L", "B-1"), _row("A-1", "A-1-L", "A-1")]
    dates = F.read(tmp_path, folder, rows, tmp_path / "none.xlsx", notes, True, P.plain_style, _Client(fail=True))
    assert set(dates) == {"A-1", "B-1"} and any("goes on from there" in n for n in notes)
    first, read = F.load(folder.kept)
    assert first["A-1-L"] == (date(2026, 7, 5), "Putaway", "In word") and "1" in read and "2" not in read
    # the file itself broken: the sheet's own dates stay
    folder.kept = tmp_path / "broken.xlsx"
    folder.kept.write_bytes(b"x")
    result = {"rows": rows, "costs": [None] * 2, "remarks": [""] * 2, "statuses": [""] * 2, "inward": F.dates_of(rows, dates)}
    P.write(tmp_path / "m.xlsx", result, [])
    assert F.read(tmp_path, folder, rows, tmp_path / "m.xlsx", notes, True, P.plain_style, _Client()) == dates


def test_the_column_is_right_of_the_portal_listing_date():
    order = P.default_columns()
    assert order[order.index("PORTAL LISTING DATE") + 1] == F.COLUMN
