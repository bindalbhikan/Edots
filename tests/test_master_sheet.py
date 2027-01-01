"""MasterSheet = the owner's OMSGuru mapping tool (legacy.py) + REMARK UNMAPPED (owner, 26 Nov 2026)."""
from datetime import date, datetime

from python_calamine import CalamineWorkbook

from edots.workings.core.xlsx import write_sheets
from edots.workings.master_sheet import legacy as L
from edots.workings.master_sheet import pipeline as P
from edots.workings.master_sheet.xlcompat import load_workbook, open_workbook


def test_values_come_back_as_openpyxl_and_xlrd_gave_them(tmp_path):
    path = write_sheets(tmp_path / "a.xlsx", [("S", ["A", "B", "C"], [[12, "x", date(2024, 1, 25)], [1.5, None, None]])])
    ws = load_workbook(path).worksheets[0]
    rows = list(ws.iter_rows(values_only=True))
    assert rows[1] == (12, "x", datetime(2024, 1, 25)) and isinstance(rows[1][0], int)
    assert rows[2] == (1.5, None, None)
    assert next(ws.iter_rows(min_row=2, max_row=2, values_only=True)) == rows[1]
    xls = open_workbook(path).sheet_by_index(0)        # xlrd: numbers as float, empty as ""
    assert xls.cell_value(1, 0) == 12.0 and isinstance(xls.cell_value(1, 0), float) and xls.cell_value(2, 1) == ""


def test_merged_cells_are_kept_and_read_for_every_row(tmp_path):
    rows = [["RU-1-M24", "D2"], ["UI-1-M24", ""], ["COORD-HP-A17", "D-129"]]
    path = write_sheets(tmp_path / "f.xlsx", [("Sheet1", ["SKU", "FABRCI CODE"], rows)],
                        merges={"Sheet1": [((1, 1), (2, 1))]})
    assert CalamineWorkbook.from_path(str(path)).get_sheet_by_name("Sheet1").merged_cell_ranges == [((1, 1), (2, 1))]
    got = L.read_sku_sheet(path, ("FABRIC CODE", "FABRCI CODE"))
    assert got == {"RU-1-M24": "D2", "UI-1-M24": "D2", "COORD-HP-A17": "D-129"}


def _row(sku, lid, channel):
    r = [None] * len(L.MASTER_COLUMNS)
    r[0], r[1], r[2] = sku, lid, channel
    return r


def test_a_listing_not_in_omsguru_is_unmapped():
    oms = [(2, "E-18-M", "111", "BINDAL EXPORTS LIMITED - Myntra PPMP", "E-18-M"),
           (3, "B0X", "B0X", "Amazon", "E-19-L")]
    rows = [_row("E-18-M", "111", "MYNTRA PPMP"),          # by listing id
            _row("b0x", "999", "AMAZON"),                 # listing id gone, its SKU code still there
            _row("E-20-S", "555", "FLIPKART")]            # only on the portal / old: UNMAPPED
    assert P.remarks_of(rows, [(i, s, lid, L.CHANNEL_ENTITY_PREFIX.sub("", c), p) for i, s, lid, c, p in oms]) == \
        ["", "", "UNMAPPED"]


def test_remark_tells_mapped_elsewhere_inactive_and_to_be_mapped():
    oms = [(2, "a", "111", "Myntra DressBerry CC", "A"), (3, "b", "B0X", "Amazon Direct Fulfillment", "B")]
    def portal(name, lid, status):
        r = [""] * len(L.COMBINED_COLUMNS)
        r[0], r[L.COMBINED_COLUMNS.index("Listing / SKU ID")], r[L.COMBINED_COLUMNS.index("Status")] = name, lid, status
        return r
    combined = [portal("FLIPKART", "LST1", "INACTIVE"), portal("AMAZON", "Z1", "Active"), portal("AMAZON", "Z1", "Inactive")]
    rows = [_row("x", 111, "MYNTRA PPMP"), _row("x", 111, "AJIO API"), _row("x", "LST1", "FLIPKART"),
            _row("x", "Z1", "AMAZON"), _row("x", "Z2", "AMAZON"), _row("x", "B0X", "AMAZON")]
    for i in (3, 4):
        rows[i][L.MASTER_COLUMNS.index("Product SkuCode (Reference Only)")] = "DELIST AZ1"
    assert P.remarks_of(rows, oms, combined, {"AMAZON DF"}) == \
        ["", "UNMAPPED", "INACTIVE", "UNMAPPED", "INACTIVE", "UNMAPPED"]


def test_disabled_channels_by_the_tools_names():
    rows = [("Ajio", "Disabled"), ("AJIO API", "Active"), ("Amazon Direct Fulfillment", "Disabled"), ("MEESHO", "Paused")]
    assert P.disabled_channels([{"channel": c, "status": st} for c, st in rows]) == {"AJIO", "AMAZON DF"}


def test_omsguru_unmanaged_listings_are_marked_unmanaged():
    from edots.core.html import parse
    from edots.portals.omsguru import unmanaged_rows
    row = """<tr class="hasChild sku7">{first}<td><a data-id="7" class="PageUrl"><img title="SELLER LIMITED - Amazon - {sku}"/></a></td>
        <td><input name="data[1][channel_listing_id]" value="{lid}" class="cListingId"/><input value="{sku}" class="cSkuName"/>
        <input name="data[1][channel_company_sku_id]" value="{lid}9"/></td></tr>"""
    page = "<table><tbody>" + row.format(first="<td>Top<br/>Sku Code : E-18-M<br/>Category: Top</td>", sku="FSH-E-18-M", lid="Z1") \
        + row.format(first="", sku="FSH-E-18-M2", lid="Z2") + "</tbody></table>"
    got = unmanaged_rows(parse(page))
    assert [(g["channel"], g["listing"], g["listing_sku"], g["sku"]) for g in got] == \
        [("SELLER LIMITED - Amazon", "Z1", "FSH-E-18-M", "E-18-M"), ("SELLER LIMITED - Amazon", "Z2", "FSH-E-18-M2", "E-18-M")]
    oms = [(0, g["listing_sku"], g["listing"], "Amazon", g["sku"]) for g in got]
    rows = [_row("x", "Z1", "AMAZON"), _row("x", "Z1", "AMAZON FLEX"), _row("fsh-e-18-m", "OLD", "AMAZON"), _row("x", "Z3", "AMAZON")]
    assert P.remarks_of(rows, [], unmanaged=oms) == ["UNMANAGED", "UNMANAGED", "UNMANAGED", "UNMAPPED"]
    assert P.remarks_of(rows[:1], oms, unmanaged=oms) == [""]


def test_more_unmanaged_listings_than_50_small_pages_are_all_read(monkeypatch):
    import types

    import pytest

    from edots.portals import omsguru as O
    urls = []

    def client(total, pages):
        def get(url):
            urls.append(url)
            page = int(url.rpartition("/page:")[2]) if "/page:" in url else 1
            return types.SimpleNamespace(text=f"{page} {total if page <= pages else 0}")
        return types.SimpleNamespace(get=get)
    monkeypatch.setattr(O, "parse", lambda text: [int(x) for x in text.split()])
    monkeypatch.setattr(O, "_records", lambda soup: soup[1])
    monkeypatch.setattr(O, "unmanaged_rows", lambda soup: [{"id": str(i)} for i in range((soup[0] - 1) * 100, min(soup[0] * 100, soup[1]))])
    assert len(O.OmsGuruClient.unmanaged_listings(client(935, 10))) == 935 and len(urls) == 10
    assert all("/limit:100" in u for u in urls)
    assert O.OmsGuruClient.unmanaged_listings(client(0, 0)) == []
    with pytest.raises(O.OmsGuruError):         # a list cut short is never taken as whole
        O.OmsGuruClient.unmanaged_listings(client(935, 5))


def test_the_workbook_has_no_portal_combined(tmp_path):
    P.write(tmp_path / "m.xlsx", {"rows": [_row("a", "1", "AMAZON")], "costs": [None], "remarks": [""], "statuses": ["ACTIVE"], "combined": [["x"]]},
            [("FABRIC CODE", ["SKU"], [["E-18"]], [])])
    assert CalamineWorkbook.from_path(str(tmp_path / "m.xlsx")).sheet_names == ["MASTER DATA", "FABRIC CODE"]


def test_fresh_flipkart_file_is_read_by_the_tool_and_replaces_the_owners(tmp_path, monkeypatch):
    from edots.workings.master_sheet import portal_files as F

    class Client:
        def listings(self, state):
            return [{"title": "T", "sku_id": f"E-18-{state[:1]}", "product_id": "FSN" + state, "listing_id": "LST" + state,
                     "internal_state": state}] if state in ("ACTIVE", "INACTIVATED_BY_FLIPKART") else []

    monkeypatch.setattr(F.clients, "flipkart", Client)
    monkeypatch.setattr(F, "ACCOUNTS", {"MAIN": 1})
    monkeypatch.setattr(F, "ajio", lambda out: (_ for _ in ()).throw(RuntimeError("down")))
    monkeypatch.setattr(F, "listings_report", lambda *a, **k: (_ for _ in ()).throw(RuntimeError("down")))
    monkeypatch.setattr(F, "myntra_styles", lambda *a: (_ for _ in ()).throw(RuntimeError("down")))
    (tmp_path / "FLIPKART-ARCHIVE.xls").write_bytes(b"old")
    (tmp_path / "MYNTRA-LISTING-MAIN.csv").write_bytes(b"old")
    notes = []
    assert F.refresh(tmp_path, notes) == ["Flipkart 2"]
    assert sorted(p.name for p in tmp_path.iterdir()) == ["FLIPKART-LISTINGS.xls", "MYNTRA-LISTING-MAIN.csv"]
    assert len(notes) == 3 and "AJIO" in notes[0] and "Myntra MAIN" in notes[1] and "Myntra MAIN style" in notes[2]
    rows, _ = L.combined_portal_rows(tmp_path)
    assert [(r[3], r[-1]) for r in rows if r[0] == "FLIPKART"] == [("LSTACTIVE", "ACTIVE"), ("LSTINACTIVATED_BY_FLIPKART", "BLOCKED")]


def test_flipkart_reasons_are_names():
    from edots.workings.flipkart_price.listing_file import reasons
    assert reasons({"reason_for_deactivation": [{"reason_code_display_name": "Low Product Rating"}] * 2}) == "Low Product Rating"
    assert reasons({}) is None


def test_master_rows_read_the_owners_column_names(tmp_path):
    head = [P.SHEET_NAME.get(c, c) for c in L.MASTER_COLUMNS] + ["REMARK"]
    row = [None] * len(head)
    row[:3], row[7] = ["E-18-M", 111, "MYNTRA"], "E-18-M"
    path = write_sheets(tmp_path / "m.xlsx", [("MASTER DATA", head, [row])])
    got = P.master_rows(path)
    assert len(got) == 1 and len(got[0]) == len(L.MASTER_COLUMNS)
    assert got[0][L.MASTER_COLUMNS.index("FINAL SKU")] == "E-18-M" and got[0][1] == 111


def test_the_owners_column_order_is_kept(tmp_path):
    """The owner moves columns in the sheet: the run reads them by name and writes the same order back (3 Dec 2026)."""
    from python_calamine import CalamineWorkbook
    mine = P.default_columns()
    mine.remove("STATUS")
    mine = ["COLOR", *[c for c in mine if c != "COLOR"]]                  # moved; STATUS not there yet; one of the owner's own
    row = [f"{c} value" for c in mine]
    path = write_sheets(tmp_path / "m.xlsx", [("MASTER DATA", [*mine, "MY NOTE"], [[*row, "x"]])])
    order, unknown = P.column_order(path)
    assert unknown == ["MY NOTE"] and [c for c in order if c != "STATUS"] == mine and order[order.index("COST") + 1] == "STATUS"
    rows = P.master_rows(path)
    out = tmp_path / "out.xlsx"
    P.write(out, {"rows": rows, "costs": [5], "remarks": ["REMARK value"], "statuses": ["ACTIVE"]}, [], order)
    head, got = CalamineWorkbook.from_path(str(out)).get_sheet_by_name("MASTER DATA").to_python()
    assert head == order and dict(zip(head, got)) == {**dict(zip(mine, row)), "COST": 5, "STATUS": "ACTIVE", "SIZE": "", "FIRST INWARD DATE": ""}
    assert P.column_order(out) == (order, []) and P.master_rows(out) == rows


def test_master_sku_sheet_reads_the_old_and_the_renamed_columns(tmp_path):
    old = (["SIZE SKU", "MY SKU", "MASTER SKU", "MASTER STYLE CODE"], [["A-1-L", "A-1", "TOP-1-L", "TOP-1"]])
    new = (["NEW STYLE", "NEW SKU", "MASTER STYLE", "MASTER SKU", "SIZE", "SIZE"],
           [["A-1", "A-1-L", "TOP-1", "TOP-1-L", "L", "S,M,L"]])
    for i, (head, rows) in enumerate((old, new)):
        folder = tmp_path / str(i)
        folder.mkdir()
        P.supporting_files([("MASTER SKU", head, rows, [])], folder, [])
        got = L.FinalSkus(folder / "Final Sku Sheet.xlsx")
        assert got.by_size == {"A-1-L": ("TOP-1-L", "TOP-1")} and got.by_family == {"A-1": "TOP-1"}


def _ajio_file(path, codes):
    return write_sheets(path, [("B2C InventoryView", ["Catalog Data"] + [""] * 10, [
        ["JioCode", "EAN", "Seller Style Code", "Seller SKU", "Size", "Color", "HSN", "MRP", "Trade discount", "A-1", "B-1"],
        *([c, c, "E-18", "E-18-M", "M", "Blue", "61", "999", "60", "0", "7"] for c in codes)])])


def test_ajio_files_are_the_portals_own_and_give_the_brand(tmp_path, monkeypatch):
    from edots.workings.master_sheet import portal_files as F
    (tmp_path / "in").mkdir()

    def listing(code, brand):
        return {"jioCode": code, "ean": code, "sellerStyleCode": "E-18", "sellerSKU": "E-18-M", "tradeDiscount": 60,
                "product": {"size": "M", "color": "Blue", "mrp": "999", "style": {"brand": brand, "brandId": brand[:2], "hsn": "61"}}}

    class Client:
        def listings(self):
            return [listing("1", "FASHFUN CLOTHING"), listing("2", "Fyre Rose"), *(listing(c, "LEIA") for c in "3456")]

        def inventory_exports(self, brands):        # LEIA's leaves out 6
            assert brands == {"FA": "FASHFUN CLOTHING", "Fy": "Fyre Rose", "LE": "LEIA"}
            return {i: _ajio_file(tmp_path / "x.xlsx", {"FA": "1", "Fy": "2", "LE": "345"}[i]).read_bytes() for i in brands}

    class Drive:
        saved: list = []

        def put(self, path, mime):
            self.saved.append(path.name)

    monkeypatch.setattr(F.clients, "ajio", Client)
    monkeypatch.setattr(F, "flipkart", lambda out: (_ for _ in ()).throw(RuntimeError("down")))
    monkeypatch.setattr(F, "ACCOUNTS", {})
    (tmp_path / "in" / "AJIO-INV-LEIA.xlsx").write_bytes(b"old")
    assert F.refresh(tmp_path / "in", [], Drive()) == ["AJIO 6 (1 not in its Excel)"]
    files = ["AJIO-INV-FASHFUN.xlsx", "AJIO-INV-FYRE-ROSE.xlsx", "AJIO-INV-LEIA.xlsx", "AJIO-LISTING-LEIA.xlsx"]
    assert sorted(p.name for p in (tmp_path / "in").iterdir()) == files == Drive.saved
    brands = F.ajio_brands(tmp_path / "in")
    assert brands == {"1": "Fashfun", "2": "Fyre Rose", **dict.fromkeys("3456", "LEIA")}
    rows = [_row("x", 1, "AJIO API"), _row("x", 2, "AJIO API"), _row("x", 3, "MYNTRA"), _row("x", 9, "AJIO API")]
    rows[0][3] = "Serein"
    assert F.set_ajio_brands(rows, brands) == 2 and [r[3] for r in rows] == ["Fashfun", "Fyre Rose", None, None]
    assert sorted(r[3] for r in L.combined_portal_rows(tmp_path / "in")[0]) == list("123456")


def test_a_myntra_style_list_is_unpacked_and_reused_the_same_day(monkeypatch):
    import gzip
    import json
    from datetime import datetime, timedelta

    import pytest
    from edots.workings.portals import myntra as mp
    csv = b"BRAND NAME,ARTICLE NO,COLOR,STYLE ID\r\nFashfun,E-18,Blue,1\r\n"

    class Answer:
        def __init__(self, body, code=200):
            self.content, self.status_code = body if isinstance(body, bytes) else json.dumps({"data": [body] if body else []}).encode(), code

        def json(self):
            return json.loads(self.content)

    def portal(made, file):
        job = {"id": 7, "status": "COMPLETED", "successFileName": "f", "createdOn": made.timestamp() * 1000}
        p = mp.MyntraPortal.__new__(mp.MyntraPortal)
        p.calls = []

        class Http:
            def request(self, method, url, **kw):
                p.calls.append(url.rsplit("/pricing/", 1)[1])
                return Answer(file if url.endswith("download") else job)
        p.http = Http()
        return p
    p = portal(datetime.now(), gzip.compress(csv))
    assert p.style_list() == csv and p.calls == ["jobtracker/job/filterjobs", "jobtracker/download"]
    p = portal(datetime.now() - timedelta(days=1), csv)
    assert p.style_list() == csv and p.calls[1] == "triggerDownloadStyles/2297/BulkDownloadSeller"
    with pytest.raises(RuntimeError, match="no styles"):
        portal(datetime.now(), b"<html>").style_list()


def test_the_owners_files_are_not_read_once_fresh_ones_are_saved():
    from edots.workings.master_sheet.portal_files import superseded
    names = {"FLIPKART-ARCHIVE.xls", "FLIPKART-LISTINGS.xlsx", "AJIO-INV-LEIA.xlsx", "AMAZON-LISTING.txt"}
    assert [n for n in sorted(names) if superseded(n, names)] == ["FLIPKART-ARCHIVE.xls"]
    assert not superseded("AJIO-INV-LEIA.xlsx", names | {"AJIO-LISTING-LEIA.xlsx"})


def test_an_approved_brand_prefix_is_not_part_of_a_sku():
    from edots.workings.master_sheet import pipeline as P
    for raw, sku in {"FYR1-TOP-FK-A33-M": "TOP-FK-A33", "MUR2-DRESS-XO-B1-XL": "DRESS-XO-B1", "COR-TOP-GI-BVN-11-XL": "TOP-GI-BVN-11",
                     "MURC-COORD-JJ-A17-L": "COORD-JJ-A17", "COORD-JJ-A17-L": "COORD-JJ-A17", "LIA3-UF-1-K30-S": "LIA3-UF-1-K30",
                     "FSH-E-18-M": "E-18", "SER-4-1-L": "SER-4-1"}.items():
        assert L.parse_and_clean(raw).my_sku == sku
    at = [L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU")]
    row, other = [None] * len(L.MASTER_COLUMNS), [None] * len(L.MASTER_COLUMNS)
    for i, v in zip(at, ("FSH2-TOP-FE-1-N45", "FSH2-TOP-FE-1-N45-L", "FSH2-TOP-FE-1-N45-L", "FSH2-TOP-FE-1-N45")):
        row[i] = v
    other[at[0]] = "SER-4-1"
    assert P.drop_approved_prefixes([row, other]) == 1 and other[at[0]] == "SER-4-1"
    assert [row[i] for i in at] == ["TOP-FE-1-N45", "TOP-FE-1-N45-L", "TOP-FE-1-N45-L", "TOP-FE-1-N45"]


def test_a_new_prefix_is_asked_about_not_removed():
    from edots.workings.master_sheet import pipeline as P

    def row(seller, my):
        r = [None] * len(L.MASTER_COLUMNS)
        r[0], r[L.MASTER_COLUMNS.index("MY SKU")] = seller, my
        return r
    rows = [row("FSH-DRESS-AQ-1-L", "DRESS-AQ-1"), row("AQ-1-L", "AQ-1"), row("FSH-DRESS-AY-1-L", "DRESS-AY-1"), row("AY-1-L", "AY-1"),
            row("LIA3-AQ-1-L", "LIA3-AQ-1"), row("LIA3-AY-1-L", "LIA3-AY-1"), row("ZZ-AQ-1-L", "ZZ-AQ-1")]
    assert P.new_prefixes(rows) == {"LIA3": (2, "LIA3-AQ-1-L")}
    # a style in use nowhere else: OMSGuru's own SKU of the listing shows the prefix
    new = row("QQ-TOP-GI-BVN-11-L", "QQ-TOP-GI-BVN-11")
    new[L.MASTER_COLUMNS.index("SIZE SKU")] = "QQ-TOP-GI-BVN-11-L"
    new[L.MASTER_COLUMNS.index("Product SkuCode (Reference Only)")] = "TOP-GI-BVN-11-L"
    assert P.new_prefixes([*rows, new]) == {"LIA3": (2, "LIA3-AQ-1-L"), "QQ": (1, "QQ-TOP-GI-BVN-11-L")}


def test_a_row_without_a_sku_takes_omsgurus():
    from edots.workings.master_sheet import pipeline as P
    at = [L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU")]

    def row(seller, product, my=None):
        r = [None] * len(L.MASTER_COLUMNS)
        r[0], r[L.MASTER_COLUMNS.index("Product SkuCode (Reference Only)")], r[at[0]] = seller, product, my
        return r
    rows = [row("FSH-UH-1-K27-L", "ZZ-9-L", "UH-1-K27"), row("B0HK", "UH-1-K27-L"), row("10_L", "OUT OF STOCK"), row("11_L", "QQ-1-L")]
    assert P.fill_from_omsguru(rows) == 1
    assert [rows[1][i] for i in at] == ["UH-1-K27", "UH-1-K27-L", "UH-1-K27-L", "UH-1-K27"]
    assert rows[0][at[0]] == "UH-1-K27" and not rows[0][at[1]] and not rows[2][at[0]] and not rows[3][at[0]]


def _status_file(path, active, inactive=(), permanent=(), fabric=(("A-1", "D-1"),)):
    from edots.workings.core.xlsx import write_sheets
    tabs = {"ACTIVE": active, "INACTIVE": inactive, "PERMANENT INACTIVE": permanent}
    similar = [["N-1", "N-1-L", "M-1", "M-1-L", "L", "S,M,L"], ["N-2", "N-2-L", "#N/A", "", "L", ""]]
    return write_sheets(path, [*((n, ["SKU", "STATUS"], [[s, n] for s in v]) for n, v in tabs.items()),
                               ("SIMILER", ["NEW STYLE", "NEW SKU", "MASTER STYLE", "MASTER SKU", "SIZE", "SIZE"], similar),
                               ("FABRIC CODE", ["SKU", "FABRCI CODE", "STATUS"], [[*r, "#N/A"] for r in fabric])])


def test_status_and_fabric_code_come_from_the_google_sheet(tmp_path):
    from edots.workings.master_sheet import status_sheet as F
    path = _status_file(tmp_path / "s.xlsx", ["a-1 ", "B-1"], ["C-1", "B-1"], ["M-1"], [("A-1", "D-1"), ("B-1", "#N/A"), ("C-1", "D-3")])
    fabric, status, twice, similar, skipped, size = F.parse(path)
    assert size == {}
    assert skipped == 1 and similar[1] == [["N-1", "N-1-L", "M-1", "M-1-L", "L", "S,M,L"]]
    own = [("FABRIC CODE", [], [], []), ("MASTER SKU", ["OLD"], [["x"]], [((1, 0), (2, 0))]), ("LAUNCH", [], [], [])]
    made = F.master_sku_sheet(own, similar)
    assert [s[0] for s in made] == ["FABRIC CODE", "MASTER SKU", "LAUNCH"] and made[1] == ("MASTER SKU", *similar, [])
    notes: list = []
    P.supporting_files(made[1:2], tmp_path, notes)
    assert L.FinalSkus(tmp_path / "Final Sku Sheet.xlsx").lookup("N-1", "N-1-L") == ("M-1-L", "M-1")
    assert fabric == {"A-1": "D-1", "C-1": "D-3"} and twice == ["B-1"]
    assert status == {"A-1": "ACTIVE", "B-1": "ACTIVE", "C-1": "INACTIVE", "M-1": "PERMANENT INACTIVE"}

    def row(my, master):
        r = [None] * len(L.MASTER_COLUMNS)
        r[L.MASTER_COLUMNS.index("MY SKU")], r[L.MASTER_COLUMNS.index("FINAL MY SKU")] = my, master
        return r
    assert F.statuses_of([row("A-1", "M-1"), row("N-1", "M-1"), row("N-1", "N-1"), row(None, None)], status) == [
        "ACTIVE", "PERMANENT INACTIVE", "", ""]
    sheets = [("MASTER SKU", ["X"], [], []), ("FABRIC CODE", ["SKU", "FABRCI CODE"], [["A-1", "D-9"], ["O-1", "D-7"], ["O-2", ""]], [((2, 1), (3, 1))])]
    out, kept = F.fabric_sheet(sheets, fabric)
    assert kept == 2 and out[1][2] == [["A-1", "D-1"], ["C-1", "D-3"], ["O-1", "D-7"], ["O-2", "D-7"]] and out[0] == sheets[0]


def test_the_last_copy_is_used_when_google_is_down(tmp_path, monkeypatch):
    from datetime import datetime, timezone

    import pytest
    from edots.workings.core import drive
    from edots.workings.master_sheet import status_sheet as F

    class Folder:
        http, copy = None, _status_file(tmp_path / "copy.xlsx", ["A-1"])

        def download(self, name, dest):
            return self.copy

        def put(self, *a):
            raise AssertionError("a copy is not saved over itself")

    def down(self):
        raise drive.DriveError("down")
    monkeypatch.setenv("STATUS_SHEET_ID", "x")
    monkeypatch.setattr(drive.DriveFile, "export_xlsx", down)
    notes: list = []
    assert F.read(tmp_path, Folder(), notes, True)[:2] == ({"A-1": "D-1"}, {"A-1": "ACTIVE"}) and "last copy" in notes[0]
    now = datetime(2026, 12, 3, 12, tzinfo=timezone.utc)
    assert F.being_edited((1, 1600), (1206, 1600), "2026-12-03T11:30:00.000Z", now)
    assert not F.being_edited((262, 1600), (1206, 1600), "2026-12-03T10:30:00.000Z", now)       # left so: meant
    assert not F.being_edited((1200, 1600), (1206, 1600), "2026-12-03T11:59:00.000Z", now)
    Folder.copy = None
    with pytest.raises(RuntimeError, match="nothing written"):
        F.read(tmp_path, Folder(), [], True)


def test_an_ajio_export_of_the_last_hour_is_taken_not_asked_for_again():
    import json
    from datetime import datetime, timedelta

    from edots.workings.portals import ajio as A

    class Answer:
        def __init__(self, body, code=200):
            self.status_code, self.content = code, body if isinstance(body, bytes) else json.dumps({"result": body}).encode()
            self.text = self.content.decode("latin-1")

        def json(self):
            return json.loads(self.content)

    def job(i, brand_id, brand, minutes):
        made = datetime.now(A.IST) - timedelta(minutes=minutes)
        return {"id": i, "status": "COMPLETED", "createdDate": made.strftime("%Y-%m-%dT%H:%M:%S.000"), "result": {"success": {"resourceId": "r" + i}},
                "batchInputs": {"stringInputMap": {"brandId": brand_id, "brand": brand, "ean": "", "catalogueStatus": "", "status": "ACTIVE", "brickId": ""}}}
    client, rows, asked = A.AjioClient.__new__(A.AjioClient), [job("a", "Y", "ONE", 10), job("b", "Z", "TWO", 300)], []
    client.seller_id = "s"

    def req(method, path, **kw):
        if method == "POST":
            asked.append(kw["json"]["batchInputs"]["stringInputMap"]["brand"])
            rows.append(job("c", "Z", "TWO", 0))
            return Answer(rows[-1], 201)
        return Answer({"content": rows}) if path.endswith("/batch") else Answer(b"PK" + path[-2:].encode())
    client._req = req
    assert client.inventory_exports({"Y": "ONE", "Z": "TWO"}) == {"Y": b"PKra", "Z": b"PKrc"} and asked == ["TWO"]


def test_one_style_has_one_my_sku():
    from types import SimpleNamespace
    at = [L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU")]

    def row(*skus):
        r = [None] * len(L.MASTER_COLUMNS)
        for i, v in zip(at, skus):
            r[i] = v
        return r
    rows = [row("BT-NEW", "BT-NEW-M", "BT-1-M", "BT-1"), row("E-123NEW", "E-123NEW-L", "E-123NEW-L", "E-123NEW"),
            row("E-123", "E-123-L", "E-123-L", "E-123"), row("QQ-NEW", "QQ-NEW-L", "QQ-NEW-L", "QQ-NEW"),
            row("ZZ-1-NEW", "ZZ-1-NEW-L", "AA-5-L", "AA-5")]
    finals = SimpleNamespace(by_family={"ZZ-1-NEW": "AA-5"})
    assert P.same_style(rows, finals) == 2
    assert [[r[i] for i in at] for r in rows] == [
        ["BT-1", "BT-1-M", "BT-1-M", "BT-1"], ["E-123", "E-123-L", "E-123-L", "E-123"], ["E-123", "E-123-L", "E-123-L", "E-123"],
        ["QQ-NEW", "QQ-NEW-L", "QQ-NEW-L", "QQ-NEW"], ["ZZ-1-NEW", "ZZ-1-NEW-L", "AA-5-L", "AA-5"]]
    rows = [row("KU-1-XS", "KU-1-XS-L", "KU-1-L", "KU-1"), row("KU-1-S", "KU-1-S-M", "KU-1-S-M", "KU-1-S"),
            row("JUMP-CC-1", "JUMP-CC-1-L", "JUMPSUIT-CC-1-L", "JUMPSUIT-CC-1"), row("BT-2-LACE", "BT-2-LACE-L", "BT-2-L", "BT-2"),
            row("LF-1", "LF-1-L", "FS-1-L", "FS-1"), row("LG-1", "LG-1-L", "FS-1-L", "FS-1"), row("QQ-L", "QQ-L-M", "QQ-L-M", "QQ-L"),
            row("KU-1-S", "KU-1-S-30", "KU-1-S-30", "KU-1-S")]
    finals.by_family["LF-1"] = "FS-1"           # in the sheet too, and named by the owner
    assert P.same_style(rows, finals) == 5
    assert [[r[i] for i in at] for r in rows] == [
        ["KU-1", "KU-1-L", "KU-1-L", "KU-1"], ["KU-1", "KU-1-M", "KU-1-M", "KU-1"],
        ["JUMPSUIT-CC-1", "JUMPSUIT-CC-1-L", "JUMPSUIT-CC-1-L", "JUMPSUIT-CC-1"], ["BT-2", "BT-2-L", "BT-2-L", "BT-2"],
        ["FS-1", "FS-1-L", "FS-1-L", "FS-1"], ["LG-1", "LG-1-L", "FS-1-L", "FS-1"], ["QQ-L", "QQ-L-M", "QQ-L-M", "QQ-L"],
        ["KU-1-S", "KU-1-S-30", "KU-1-S-30", "KU-1-S"]]
    assert P.same_style(rows, finals) == 0


def test_the_owners_spelling_of_a_style_is_used_and_keeps_its_status():
    from types import SimpleNamespace
    at = [L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU")]
    rows = [[None] * len(L.MASTER_COLUMNS) for _ in range(2)]
    for row, style in zip(rows, ("COORD-R-1-N5", "COORD-R1-N5")):
        for i, v in zip(at, (style, style + "-L", style + "-L", style)):
            row[i] = v
    assert P.same_style(rows, SimpleNamespace(by_family={})) == 1
    assert [rows[0][i] for i in at] == ["COORD-R1-N5", "COORD-R1-N5-L", "COORD-R1-N5-L", "COORD-R1-N5"] == [rows[1][i] for i in at]
    status = {"COORD-R-1-N5": "PERMANENT INACTIVE"}
    P.keep_respelled(status)
    assert P.status_sheet.statuses_of(rows, status) == ["PERMANENT INACTIVE"] * 2
    status["COORD-R1-N5"] = "ACTIVE"            # the sheet's own word for the right spelling wins
    P.keep_respelled(status)
    assert status["COORD-R1-N5"] == "ACTIVE"


def test_a_style_not_on_myntra_is_dated_by_its_launch():
    style, launch, listed = (L.MASTER_COLUMNS.index(n) for n in ("FINAL MY SKU", "LAUNCH DATE", "PORTAL LISTING DATE"))
    day, other = datetime(2026, 11, 21), datetime(2026, 12, 5)
    rows = [[None] * len(L.MASTER_COLUMNS) for _ in range(4)]
    for row, (s, d, m) in zip(rows, (("RD-KNT-D1-S26-BLUE", day, None), ("RD-KNT-D1-S26-BLUE", day, other),
                                     ("RD-KNT-D9", None, None), ("TOP-FN-1-N45", day, None))):
        row[style], row[launch], row[listed] = s, d, m
    assert P.launch_dated(rows) == 1
    assert [r[listed] for r in rows] == [day, other, None, None]    # Myntra's date stays, no launch = blank, other styles blank


def test_a_style_without_stock_takes_its_launch_date_as_first_inward_until_stock_comes():
    style, launch = (L.MASTER_COLUMNS.index(n) for n in ("FINAL MY SKU", "LAUNCH DATE"))
    rows = [[None] * len(L.MASTER_COLUMNS) for _ in range(6)]
    for row, (s, d) in zip(rows, (("TOP-ED-A41", datetime(2026, 7, 1)), ("TOP-ED-A41", None), ("WU-1-M51", date(2026, 7, 1)),
                                  ("LZ-A24", "2026-08-31"), ("K-19", None), (None, date(2026, 7, 1)))):
        row[style], row[launch] = s, d
    stock = {"WU-1-M51": date(2025, 4, 1)}
    assert P.launch_inward(rows, stock) == {"TOP-ED-A41": date(2026, 7, 1), "LZ-A24": date(2026, 8, 31)}
    assert P.launch_inward(rows, stock | {"TOP-ED-A41": date(2027, 1, 9)}) == {"LZ-A24": date(2026, 8, 31)}


def test_cost_is_the_master_styles_final_cost_next_to_master_sku(tmp_path, monkeypatch):
    from edots.workings.core import drive
    from edots.workings.master_sheet import cost_sheet as C
    sheet = write_sheets(tmp_path / "c.xlsx", [("SKU Monthly Cost", ["SKU", "FINAL COST", "Mar-26"], [
        ["e-18 ", 215.456, 1], ["E-19", 0, 0], ["E-20", 100, 1], ["E-20", 110, 1]])])
    assert C.parse(sheet) == ({"E-18": 215.46}, ["E-20"])
    at = [L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "FINAL SKU", "FINAL MY SKU")]
    rows = []
    for my, style in (("E-99", "E-18"), ("E-18", "E-19")):         # the master's cost, not MY SKU's
        r = [None] * len(L.MASTER_COLUMNS)
        for i, v in zip(at, (my, style + "-M", style)):
            r[i] = v
        rows.append(r)
    costs = C.costs_of(rows, C.parse(sheet)[0])
    assert costs == [215.46, None]
    out = tmp_path / "m.xlsx"
    P.write(out, {"rows": rows, "costs": costs, "remarks": ["", ""], "statuses": ["ACTIVE", ""]}, [])
    from python_calamine import CalamineWorkbook
    head, first, second = CalamineWorkbook.from_path(str(out)).get_sheet_by_name("MASTER DATA").to_python()
    i = head.index("COST")
    assert head[i - 1:i + 4] == ["DESIGN-NO", "COST", "STATUS", "SIZE", "LAUNCH DATE"] and head[-1] == "REMARK"
    assert first[head.index("MASTER SKU")] == "E-18-M" and first[i:i + 2] == [215.46, "ACTIVE"] and second[i] == ""
    assert [[r[j] for j in at] for r in P.master_rows(out)] == [[r[j] for j in at] for r in rows]

    class File:
        def __init__(self, *_):
            self.meta = {"trashed": True}

        def download(self, dest):
            return sheet
    monkeypatch.setenv("COST_SHEET_ID", "x")
    monkeypatch.setattr(drive, "DriveFile", File)
    notes: list = []
    assert C.read(tmp_path, out, notes) == {"E-18": 215.46} and "bin" in notes[0] and "kept" in notes[0]


def test_size_comes_from_the_sizes_tab_else_the_launch_sheet(tmp_path):
    """SIZE (owner, 12 Dec 2026): the Google Sheet's SIZES tab (SKU / SIZE, then RELIST SKU WITH DIFF SIZE / SIZE, which wins),
    else the workbook's LAUNCH DATE & SIZE COUNT sizes; MY SKU first, then MASTER STYLE CODE; blank when neither has it."""
    from python_calamine import CalamineWorkbook
    from edots.workings.master_sheet import status_sheet as F
    path = _status_file(tmp_path / "s.xlsx", ["A-1"])
    sizes = [["SKU", "SIZE", "", "RELIST SKU WITH DIFF SIZE", "SIZE"],
             ["coord-a-1 ", "XS, S,M,L,XL", "", "COORD-B-1", "S,M,L,XL"],
             ["COORD-B-1", "XS,S,M,L,XL", "", "", ""], ["COORD-C-1", "#N/A", "", "", ""]]
    with CalamineWorkbook.from_path(str(path)) as wb:
        tabs = [(n, *(lambda r: (r[0], r[1:]))(wb.get_sheet_by_name(n).to_python())) for n in wb.sheet_names]
    path = write_sheets(tmp_path / "s2.xlsx", [*tabs, ("SIZES", sizes[0], sizes[1:])])
    size = F.parse(path).size
    assert size == {"COORD-A-1": "XS,S,M,L,XL", "COORD-B-1": "S,M,L,XL"}

    def row(my, master):
        r = [None] * len(L.MASTER_COLUMNS)
        r[L.MASTER_COLUMNS.index("MY SKU")], r[L.MASTER_COLUMNS.index("FINAL MY SKU")] = my, master
        return r
    launch = [("LAUNCH DATE & SIZE COUNT", ["SKU", "SIZES", "SIZE COUNT", "DATE"],
               [["COORD-A-1", "S,M", 2, ""], ["TOP-9", "XS,S,M,L", 4, ""]], [])]
    got, where = F.sizes_of([row("COORD-A-1", "X"), row("N-1", "COORD-B-1"), row("TOP-9", "TOP-9"), row("Z", None)], size, launch)
    assert got == ["XS,S,M,L,XL", "S,M,L,XL", "XS,S,M,L", ""]
    assert where == {"SIZES": 2, "LAUNCH DATE & SIZE COUNT": 1, "": 1}


def test_every_row_of_a_style_gets_its_design_no():
    """A DESIGN-NO on one size and not the others is wrong (owner, 12 Dec 2026): the style's one code fills its blanks."""
    style, design = L.MASTER_COLUMNS.index("FINAL MY SKU"), L.MASTER_COLUMNS.index("DESIGN-NO")

    def row(s, d):
        r = [None] * len(L.MASTER_COLUMNS)
        r[style], r[design] = s, d
        return r
    rows = [row("XY-1-K35", "D-214"), row("xy-1-k35", None), row("A-1", "D-1"), row("A-1", "D-2"), row("A-1", ""),
            row("B-1", None), row(None, None)]
    assert P.same_design(rows) == (1, ["A-1"])
    assert [r[design] for r in rows] == ["D-214", "D-214", "D-1", "D-2", "", None, None]


def test_dates_are_dd_mm_yyyy_and_numbers_are_numbers(tmp_path):
    """Owner, 1 Jan 2027: every date dd-mm-yyyy, every number numeric, no green triangle."""
    import zipfile
    from datetime import date, datetime

    from python_calamine import CalamineWorkbook
    row = _row("57637306", "000123", "MYNTRA DBCC")
    row[L.MASTER_COLUMNS.index("LAUNCH DATE")] = datetime(2026, 7, 1)
    row[L.MASTER_COLUMNS.index("MYNTRA STYLE ID")] = "1234567890123456"
    out = tmp_path / "m.xlsx"
    sheets = [("LAUNCH DATE & SIZE COUNT", ["SKU", "SIZE COUNT", "DATE"], [["A-1", "5", "2024-01-10"], ["12E4", 5.5, date(2024, 1, 11)]], [])]
    P.write(out, {"rows": [row], "costs": [5.25], "remarks": [""], "statuses": [""]}, sheets)
    with CalamineWorkbook.from_path(str(out)) as wb:
        head, got = wb.get_sheet_by_name("MASTER DATA").to_python()
        launch = wb.get_sheet_by_name("LAUNCH DATE & SIZE COUNT").to_python()[1:]
    got = dict(zip(head, got, strict=True))
    assert got["Channel Listing SKU Code"] == 57637306.0 and got["COST"] == 5.25
    assert got["Channel Listing Id"] == "000123" and got["MYNTRA STYLE ID"] == "1234567890123456"   # a number cell would change them
    assert launch == [["A-1", 5.0, date(2024, 1, 10)], ["12E4", 5.5, date(2024, 1, 11)]]
    with zipfile.ZipFile(out) as z:
        styles, sheet = (z.read(n).decode() for n in ("xl/styles.xml", "xl/worksheets/sheet1.xml"))
    assert "dd-mm-yyyy" in styles and "yyyy-mm-dd" not in styles and 'numberStoredAsText="1"' in sheet
