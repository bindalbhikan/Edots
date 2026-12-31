"""OMSGuru SKU mapping: what is suggested, what the owner typed stays, and only checked rows are sent."""
import json
from types import SimpleNamespace

import pytest

from edots.portals.omsguru import OmsGuruError
from edots.workings.portals import omsguru_import
from edots.workings.sku_map import oms, pipeline as P
from edots.workings.sku_map.oms import Listing

NEW = Listing("LST1", "MF-COORD-NB-B35-M", "FLIPKART")
MAPPED = [Listing("A1", "FSH-COORD-NB-B35-M", "MYNTRA", "", "COORD-NB-B35-M"), Listing("A2", "DB-COORD-NB-B35-M", "AJIO", "", "coord-nb-b35-m"),
          Listing("A3", "FSH-DRESS-XX-B1-S", "MYNTRA", "", "OUT OF STOCK"), Listing("A4", "FSH-DRESS-YY-B1-S", "MYNTRA", "", "DRESS-YY-B1-S"),
          Listing("A5", "AAY-DRESS-YY-B1-S", "MYNTRA", "", "RD-KNT-1-S")]


def _suggest(sku):
    x = Listing("X", sku)
    return P.suggest([x], MAPPED)["X"]


def test_a_sku_is_suggested_from_omsgurus_own_mapping_of_it():
    sku, why, sure = _suggest("MF-COORD-NB-B35-M")
    assert sku.upper() == "COORD-NB-B35-M" and sure and why.startswith("2 other listings")


@pytest.mark.parametrize("sku", ["MF-DRESS-XX-B1-S", "MF-DRESS-YY-B1-S", "MF-DRESS-ZZ-B9-S", "NOSIZE"])
def test_the_owner_decides_when_it_is_parked_or_unclear_or_unknown(sku):
    assert _suggest(sku)[2] is False


def test_what_the_owner_typed_stays():
    found = {"LST1": ("COORD-NB-B35-M", "why", True)}
    row = lambda **k: [{"LISTING ID": "LST1", "SUGGESTED SKU": "COORD-NB-B35-M", "MAP TO SKU": "COORD-NB-B35-M", "UPLOAD": "YES", **k}]  # noqa: E731
    assert P.to_map_rows([NEW], found, [])[0][:2] == ["YES", "COORD-NB-B35-M"]
    assert P.to_map_rows([NEW], found, row(UPLOAD="NO"))[0][0] == "NO"
    assert P.to_map_rows([NEW], found, row(**{"MAP TO SKU": "OTHER-1-M"}))[0][:2] == ["YES", "OTHER-1-M"]


def _row(upload="YES", sku="COORD-NB-B35-M", listing="MF-COORD-NB-B35-M", lid="LST1"):
    return {"UPLOAD": upload, "MAP TO SKU": sku, "LISTING SKU": listing, "LISTING ID": lid}


@pytest.mark.parametrize("rows, sent, left", [
    ([_row()], 1, 0), ([_row(upload="")], 0, 0), ([_row(upload="NO")], 0, 0), ([_row(sku="NOT-THERE-M")], 0, 1), ([_row(sku="")], 0, 1),
    ([_row(lid="GONE")], 0, 1), ([_row(listing="ANOTHER-M")], 0, 1), ([_row(), _row()], 0, 2)])
def test_only_checked_rows_with_yes_are_sent(rows, sent, left):
    plan, unmap, out = P.plan_of({P.TO_MAP: rows}, [NEW], MAPPED)
    assert (len(plan), unmap, len(out)) == (sent, [], left)


def test_only_a_listing_named_by_hand_is_unmapped_and_the_limit_holds():
    unmap = [{"UPLOAD": "YES", "LISTING ID": "A4", "LISTING SKU": "FSH-DRESS-YY-B1-S"}, {"UPLOAD": "YES", "LISTING ID": "A5", "LISTING SKU": "WRONG"}]
    assert P.plan_of({P.UNMAP: unmap}, [], MAPPED)[1:] == ([MAPPED[3]], ["Unmap WRONG: not one mapped listing with this id and SKU"])
    assert P.plan_of({P.TO_MAP: [_row()], P.UNMAP: unmap}, [NEW], MAPPED, limit=1)[:2] == ({NEW: P.plan_of({P.TO_MAP: [_row()]}, [NEW], MAPPED)[0][NEW]}, [])


ROW = ('<tr id="SkuRow{n}"><td>9</td><td><dl><dt>Sku Name:</dt><dd>MF-A-1-M</dd><input type="hidden" name="data[{n}][title]" value="A dress"/>'
       '<input type="hidden" name="data[{n}][sku_name]" value="MF-A-1-M"/><dt>Channel Listing ID:</dt><dd>'
       '<img src="https://client.omsguru.com/img/flipkart.png"/> &nbsp; LST{n}&nbsp;</dd></dl></td></tr>')


def _page(rows, total, more=""):
    return f"<div>showing {len(rows)} records out of {total} total</div><table>{''.join(ROW.format(n=n) for n in rows)}</table>{more}"


def test_every_unmapped_listing_is_read_or_it_stops():
    pages = {"/map_skus": _page([1, 2], 3, '<a href="/map_skus/index/page:2">2</a>'), "/map_skus/index/page:2": _page([3], 3)}
    client = SimpleNamespace(get=lambda url: SimpleNamespace(text=pages[url.removeprefix(oms.BASE_URL)]))
    got = oms.unmapped(client)
    assert [x.id for x in got] == ["LST1", "LST2", "LST3"] and got[0] == Listing("LST1", "MF-A-1-M", "FLIPKART", "A dress")
    pages["/map_skus"] = _page([1, 2], 3)
    with pytest.raises(OmsGuruError, match="2 of 3"):
        oms.unmapped(client)


def test_the_mapping_file_has_omsgurus_columns_and_what_stays_unmapped_is_named(monkeypatch):
    sent = []
    monkeypatch.setattr(oms.time, "sleep", lambda s: None)
    monkeypatch.setattr(omsguru_import, "send", lambda client, kind, name, data, what: sent.append((kind, data.decode())))
    monkeypatch.setattr(oms, "unmapped", lambda client: [Listing("LST2", "B-M")])
    assert oms.map_listings(None, "x.csv", {NEW: "COORD-NB-B35-M", Listing("LST2", "B-M"): "B-M"}, minutes=0) == {"LST2"}
    assert oms.unmap_listings(None, "x.csv", [Listing("LST2", "B-M"), MAPPED[0]], minutes=0) == {"A1"}
    assert sent[0] == ("8", "Channel Listing SKU Code,Channel Listing Id,Product SkuCode\r\nMF-COORD-NB-B35-M,LST1,COORD-NB-B35-M\r\nB-M,LST2,B-M\r\n")
    assert sent[1] == ("20", "Channel Listing Id,Channel Listing SKU Code\r\nLST2,B-M\r\nA1,FSH-COORD-NB-B35-M\r\n")


class ImportPage:
    """Import Data as the capture shows it: holds an uploaded file, gives the form of the asked type."""
    timeout = 5

    def __init__(self, held=()):
        self.held, self.posts, self.s = list(held), [], self

    def get(self, url):
        text = '<form id="fileupload"><input type="hidden" name="oms_token" value="t"/></form>' if "file_upload" in url else '<meta name="csrf-token" content="c"/>'
        return SimpleNamespace(text=text, status_code=200, content=json.dumps(self.held).encode())

    def post(self, url, data, files=None, **kw):
        self.posts.append((url.rsplit("/", 1)[-1], dict(data)))
        self.held += [{"name": "x"}] if files else []
        form = f'<form id="ImportDataIndexForm"><input type="hidden" name="data[ImportData][id]" value="{data.get("id")}"/></form>'
        return SimpleNamespace(text=form, status_code=200)


def test_an_import_is_uploaded_then_started_once_and_never_with_a_file_of_someone_else():
    page = ImportPage()
    omsguru_import.send(page, omsguru_import.MAP_SKUS, "x.csv", b"a", "SKU mapping")
    assert page.posts == [("upload", {"oms_token": "t"}), ("import_data", {"id": "8"}), ("import_data", {"data[ImportData][id]": "8"})]
    busy = ImportPage([{"name": "theirs"}])
    with pytest.raises(OmsGuruError, match="someone else"):
        omsguru_import.send(busy, omsguru_import.MAP_SKUS, "x.csv", b"a", "SKU mapping")
    assert busy.posts == []
