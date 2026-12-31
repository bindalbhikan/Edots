"""Myntra listing sheets: a sheet is checked before it is sent, never sent twice, and a failed lot says why."""
from datetime import date

import pytest

from edots.workings.core.xlsx import write_sheets
from edots.workings.myntra_listing import pipeline as P
from edots.workings.myntra_listing import portal as listing
from edots.workings.myntra_listing.sheet import Sheet, check
from edots.workings.portals import myntra as mp

HEAD = ["styleId", "styleGroupId", "vendorSkuCode", "brand"]
GOOD = [["", 1, "A-1-S", "Corsica"], ["", 1, "A-1-M", "Corsica"], ["", 2, "B-1-S", "Corsica"]]


def _file(tmp_path, rows, name="Tops", head=HEAD, more=()):
    p = write_sheets(tmp_path / "x.xlsx", [("__INSTRUCTIONS", ["Instructions"], []), (name, ["Version : 13"], [["Business"], head, *rows]),
                                           ("masterdata", ["Brand"], [["x"]]), *more])
    return check(p.read_bytes(), {"Tops", "Shirts"}, {"CORSICA", "Chemistry"})


def test_a_good_sheet_gives_its_article_type_brand_and_styles(tmp_path):
    assert _file(tmp_path, GOOD) == Sheet("Tops", "CORSICA", 2, 3, [])


@pytest.mark.parametrize("rows, name, why", [
    ([], "Tops", "no style"), ([["", "", "A-1-S", "Corsica"]], "Tops", "styleGroupId is empty in 1"), ([["", 1, "", "Corsica"]], "Tops", "vendorSkuCode is empty"),
    ([*GOOD, GOOD[0]], "Tops", "same SKU twice: A-1-S"), ([*GOOD, ["", 3, "C", "Chemistry"]], "Tops", "one brand a sheet"),
    ([["", 1, "A", "Murcia"]], "Tops", "not one of this account"), (GOOD, "Topz", "no article type")])
def test_what_myntra_would_refuse_is_named_before_it_is_sent(tmp_path, rows, name, why):
    assert any(why in p for p in _file(tmp_path, rows, name).problems)


def test_another_file_is_no_template(tmp_path):
    assert "headings" in _file(tmp_path, GOOD, head=["a", "b", "c", "d"]).problems[0]
    assert "2 data sheets" in _file(tmp_path, GOOD, more=[("Shirts", HEAD, [])]).problems[0]
    assert "not a readable" in check(b"text", set(), set()).problems[0]


def _row(n, status="CATALOGING_COMPLETED", failed=0, kinds=None, error=""):
    return {"id": n, "status": status, "brand": "CORSICA", "productsInside": 1, "createdAt": "2026-12-29T06:20:00Z", "messageData": {"errorMessage": error} if error else {},
            "metaData": {"articleType": "Shirts", "productFailed": failed, "errorTypeCountMap": kinds or {}, "studioName": "other_studios"}}


def test_a_lot_says_its_state_and_why():
    assert listing.lot_of(_row(1)).state == listing.DONE
    assert listing.lot_of(_row(1, "CATALOGING_IN_PROGRESS")).state == listing.WORKING
    part = listing.lot_of(_row(1, "CATALOGING_IN_PROGRESS", 1, {"Duplicate Found": 1}))
    assert (part.state, part.why) == (listing.FAILED, "Duplicate Found (1)")
    assert listing.lot_of(_row(1, "SHEET_VALIDATION_FAILED", error='"Sheet error":"has only 0."')).why == "Sheet error:has only 0."


class Portal:
    def __init__(self, rows, total=None):
        self.rows, self.total = rows, total or len(rows)

    def _call(self, method, path, params=None, **kw):
        at = params["start"]
        return {"status": {"totalCount": self.total}, "data": self.rows[at:at + params["fetchSize"]]}


def test_every_lot_is_read_or_it_stops():
    rows = [_row(n) for n in range(1, 6)]
    assert len(listing.lots(Portal(rows), date(2026, 12, 1), date(2026, 12, 31), size=2)) == 5
    with pytest.raises(RuntimeError, match="5 of 9"):
        listing.lots(Portal(rows, 9), date(2026, 12, 1), date(2026, 12, 31), size=2)


def test_only_checked_sheets_go_and_an_unsure_one_is_remembered(monkeypatch):
    sent = []

    def upload(portal, name, data, brand, article, studio):
        sent.append(name)
        if name == "unsure.xlsx":
            raise mp.PortalUnsure("no answer")
        return 77
    monkeypatch.setattr(listing, "upload", upload)
    ok = Sheet("Tops", "CORSICA", 1, 1)
    files = [("bad.xlsx", b"0", Sheet(problems=["no style in it"])), ("a.xlsx", b"1", ok), ("unsure.xlsx", b"2", ok), ("b.xlsx", b"3", ok)]
    rows = P.send(None, "EXIM", files, "other_studios", 0)
    assert sent == ["a.xlsx", "unsure.xlsx", "b.xlsx"] and [r[7] for r in rows] == ["77", "", "77"]
    assert [len(r) for r in rows] == [len(P.UPLOADS_HEAD)] * 3 and rows[1][9] == P.mark(b"2") and "NOT SURE" in rows[1][8]
    assert len(P.send(None, "EXIM", files, "s", 1)) == 1


def test_the_record_of_sent_files_is_read_back(tmp_path):
    p = write_sheets(tmp_path / P.BOOK, [("LOTS", P.LOTS_HEAD, []), ("UPLOADS", P.UPLOADS_HEAD, [["w", "EXIM", "a.xlsx", "b", "c", 1, 2, "77", "SENT", "123456"]])])
    assert P.read_uploads(p)[0][9] == "123456" and P.read_uploads(None) == []
    with pytest.raises(RuntimeError, match="nothing sent"):
        P.read_uploads(write_sheets(tmp_path / "y.xlsx", [("LOTS", P.LOTS_HEAD, [])]))
