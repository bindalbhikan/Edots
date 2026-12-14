"""The made-up MasterSheet fixture: a MasterSheet.xlsx and an input/ folder of portal files and an OMSGuru export, all
invented. The repo keeps no xlsx or csv (.gitignore), so the files are kept as rust/fixtures/master_sheet.json (each
file's sheets and rows) and written out by `materialize` (Python, for the "master-sheet" golden) and by
master_sheet.rs `write_fixture` (the Rust test). Usage: uv run python rust/tools/master_sheet_fixtures.py (writes the
JSON)."""
from __future__ import annotations

from datetime import date, datetime
from pathlib import Path

import xlsxwriter

import json

SPEC = Path(__file__).resolve().parent.parent / "fixtures" / "master_sheet.json"
FILES: list[dict] = []


def _cell(v):
    if isinstance(v, datetime):
        return {"dt": v.isoformat(sep=" ")}
    if isinstance(v, date):
        return {"dt": v.isoformat(), "day": True}
    return v


def book(path: str, sheets: list[tuple[str, list[list]]], merges: dict | None = None) -> None:
    FILES.append({"path": path, "kind": "xlsx", "sheets": [
        {"name": n, "rows": [[_cell(v) for v in r] for r in rows], "merges": [list(m) for m in (merges or {}).get(n, ())]}
        for n, rows in sheets]})


def text_file(path: str, rows: list[list], delimiter: str = ",") -> None:
    assert not any(delimiter in str(v) or '"' in str(v) or "\n" in str(v) for r in rows for v in r), path
    FILES.append({"path": path, "kind": "text", "delimiter": delimiter, "rows": rows})


def _value(v):
    if isinstance(v, dict):
        t = datetime.fromisoformat(v["dt"]) if not v.get("day") else datetime.fromisoformat(v["dt"] + " 00:00:00")
        return t
    return v


def materialize(root: Path) -> None:
    """The fixture's files under root (from rust/fixtures/master_sheet.json)."""
    for f in json.loads(SPEC.read_text(encoding="utf-8"))["files"]:
        path = root / f["path"]
        path.parent.mkdir(parents=True, exist_ok=True)
        if f["kind"] == "text":
            path.write_text("".join(f["delimiter"].join(map(str, r)) + "\n" for r in f["rows"]), encoding="utf-8")
            continue
        _write_book(path, [(s["name"], [[_value(v) for v in r] for r in s["rows"]]) for s in f["sheets"]],
                    {s["name"]: [tuple(m) for m in s["merges"]] for s in f["sheets"]})


def _write_book(path: Path, sheets: list[tuple[str, list[list]]], merges: dict | None = None) -> None:
    wb = xlsxwriter.Workbook(str(path))
    when = wb.add_format({"num_format": "yyyy-mm-dd"})
    for name, rows in sheets:
        ws = wb.add_worksheet(name)
        for r, row in enumerate(rows):
            for c, v in enumerate(row):
                if v is None:
                    continue
                if isinstance(v, (datetime, date)):
                    ws.write_datetime(r, c, v if isinstance(v, datetime) else datetime(v.year, v.month, v.day), when)
                else:
                    ws.write(r, c, v)
        for (r0, c0, r1, c1) in (merges or {}).get(name, ()):
            ws.merge_range(r0, c0, r1, c1, rows[r0][c0] if r0 < len(rows) and c0 < len(rows[r0]) else "")
    wb.close()


def main() -> None:
    FILES.clear()
    E = "BINDAL TEST LIMITED - "
    text_file("input/omsguru-channel_listing_mapping.csv", [
        ["Channel Name", "Channel Listing SKU Code", "Channel Listing Id", "Product SkuCode"],
        [E + "Myntra", "KU-1-M", "1001", "KU-1-M"],
        [E + "Myntra", "KU-1-L", "1002", "KU-1-L"],
        [E + "Myntra", "TOP-RED-3-M", "1003", "TOP-3-M"],
        [E + "Myntra PPMP", "DRESS-1-S", "1004", "DRESS-1-S"],
        [E + "Myntra", "FYR1-PANT-2-XL", "1005", "PANT-2-XL"],
        [E + "Amazon", "KU-1-M", "AL1", "KU-1-M"],
        [E + "Amazon", "B0AAAAAAA2", "AL2", "TOP-3-M"],
        [E + "Flipkart", "KU-1-L", "LSTFK1", "KU-1-L"],
        [E + "Meesho", "KU-1-M", "P1_M", "KU-1-M"],
        [E + "AJIO", "KU-1-M", "400123456001", "KU-1-M"],
        [E + "Snapdeal", "KU-1-M", "SUPC1", "KU-1-M"],
        [E + "Nykaa Fashion", "KU-1-M", "NYK1", "KU-1-M"],
        [E + "Myntra FMCC", "KU-2-M", "9001", "KU-2-M"],
        [E + "Myntra", "KU-2-S", "9002", "KU-2-S"],
        [E + "Amazon", "SHIRT-4-PARENT", "AL9", ""],
    ])
    text_file("input/myntra_listing.csv", [
        ["seller sku code", "sku id", "style id", "sku code", "van", "size", "brand", "style name",
         "listing status description", "color", "article no", "style catalogued date"],
        ["KU-1-M", "1001", "S1", "SKUC1", "KU-1", "M", "Leia", "Kurta one", "Live", "Red", "KU-1-M", "20250105"],
        ["KU-1-L", "1002", "S1", "SKUC2", "KU-1", "L", "Leia", "Kurta one", "Live", "Red", "KU-1-L", "20250103"],
        ["TOP-RED-3-M", "1003", "S3", "SKUC3", "", "M", "Serein", "Top three", "Live", "", "TOP-RED-3-M", "20250201"],
        ["DRESS-1-S", "1004", "S4", "SKUC4", "", "S", "Murcia", "Dress", "Inactive", "Blue", "DRESS-1-S", "2025"],
        ["FYR1-PANT-2-XL", "1005", "S5", "SKUC5", "", "XL", "Fashfun", "Pant", "Live", "Black", "", ""],
        ["PARENT", "1006", "S6", "", "", "", "", "", "", "", "", ""],
        ["NEW-9-M", "1007", "S7", "SKUC7", "", "M", "Leia", "New kurta", "Live", "Pink", "NEW-9-M", "20250301"],
        ["KU-2-M", "9001", "S8", "SKUC8", "", "M", "Leia", "Kurta two", "Live", "", "KU-2-M", "20250110"],
        ["KU-2-S", "9002", "S8", "SKUC9", "", "S", "Leia", "Kurta two", "Live", "", "KU-2-S", "20250111"],
        ["OLD-1-M", "8888", "S9", "SKUC10", "", "M", "Leia", "Old", "Inactive", "", "OLD-1-M", ""],
    ])
    text_file("input/Amazon_All_Listings.txt", [
        ["seller-sku", "item-name", "listing-id", "asin1", "product-id", "status"],
        ["KU-1-M", "Leia Kurta (KU-1-M)", "AL1", "B0AAAAAAA1", "", "Active"],
        ["B0AAAAAAA2", "Plain top (TOP-3-M)", "AL2", "B0AAAAAAA2", "", "Inactive"],
        ["SHIRT-4-M", "Shirt", "AL5", "", "B0AAAAAAA5", "Active"],
    ], "\t")
    book("input/flipkart_listing.xls", [("Listings", [
        ["Listing ID", "Flipkart Serial Number", "Seller SKU Id", "Product Title", "Listing Status"],
        ["(the listing's id)", "", "", "", ""],
        ["LSTFK1", "FSN1", "KU-1-L", "Kurta", "ACTIVE"],
        ["LSTFK2", "FSN2", "DRESS-1-S", "Dress", "INACTIVE"],
        ["LSTFK3", "FSN3", 12345, "Number seller sku", "ACTIVE"],
    ])])
    book("input/meesho_inventory.xlsx", [("Inventory-Update-Data-Fill This", [
        ["Catalog ID", "Product ID", "Style ID", "Variation ID", "Variation", "Product Name", "Stock"],
        ["fill the stock", None, None, None, None, None, None],
        ["C1", "P1", "KU-1", "V1", "M", "Leia Kurta", 10],
        ["C1", "P2", 12345, "V2", "L", "Leia Kurta", 0],
        ["C2", "P3", "TOP-3", "V3", "S", "Serein Top", 4],
    ])])
    text_file("input/meesho_catalog_export.csv", [
        ["catalog_id", "product_id", "product_identifier", "sku_id"],
        ["C1", "P1", "PI-1", "SKU1"],
        ["C2", "", "PI-3", "P3_S"],
    ])
    book("input/AJIO-INV-leia.xlsx", [("B2C InventoryView", [
        ["B2C inventory view"],
        ["JioCode", "EAN", "Seller SKU", "Seller Style Code", "Size", "Color"],
        ["400123456001", "EAN1", "KU-1-M", "KU-1", "M", "Red"],
        ["400123457002", "EAN2", "", "TOP-3", "L", "Green"],
        [400123458003, "EAN3", "PANT-2-S", "PANT-2", "S", ""],
    ])])
    book("input/snapdeal_catalog.xlsx", [("Sheet1", [
        ["SUPC", "SKU Code", "Product Name", "Enabled By Seller"],
        ["SUPC1", "KU-1-M", "Kurta", "Yes"],
        [None, "X-1-M", "No supc", "Yes"],
        ["SUPC2", "PANT-2-XL", "Pant", "No"],
    ])])
    text_file("input/nykaa_inventory.csv", [
        ["Nykaa SKU Code", "Vendor SKU Code", "Brand Name", "Inventory"],
        ["NYK1", "KU-1-M", "Leia", "5"],
    ])
    text_file("input/myntra_discounts.csv", [["style id", "discount"], ["S1", "10"]])

    head = ["Channel Listing SKU Code", "Channel Listing Id", "Channel Name", "Brand", "COLOR",
            "Product SkuCode (Reference Only)", "MY SKU", "SIZE SKU", "MASTER SKU", "MASTER STYLE CODE", "DESIGN-NO",
            "COST", "STATUS", "SIZE", "LAUNCH DATE", "PORTAL LISTING DATE", "MYNTRA STYLE ID", "MYNTRA SKU CODE",
            "FLIPKART FSN", "MEESHO PRODUCT ID", "MEESHO CATALOG ID", "MEESHO PRODUCT IDENTIFIER", "AMAZON ASIN",
            "AJIO JIOCODE", "REMARK", "OWNER NOTE"]

    def row(sku, lid, channel, brand, my, size, final, final_my, design=None, launch=None, product=None, color=None):
        r = dict.fromkeys(head)
        r.update({"Channel Listing SKU Code": sku, "Channel Listing Id": lid, "Channel Name": channel, "Brand": brand,
                  "MY SKU": my, "SIZE SKU": size, "MASTER SKU": final, "MASTER STYLE CODE": final_my,
                  "DESIGN-NO": design, "LAUNCH DATE": launch, "Product SkuCode (Reference Only)": product,
                  "COLOR": color, "OWNER NOTE": "keep"})
        return [r[h] for h in head]

    master = [head,
              row("KU-1-M", 1001, "MYNTRA", "Leia", "KU-1", "KU-1-M", "KU-1-M", "KU-1", "D-1", datetime(2025, 1, 1), "KU-1-M"),
              row("TOP-RED-3-M", "1003", "MYNTRA", "Serein", "TOP-RED-3", "TOP-RED-3-M", None, "TOP-3", None, None, "TOP-3-M"),
              row("FYR1-PANT-2-XL", 1005, "MYNTRA", "Fashfun", "FYR1-PANT-2", "FYR1-PANT-2-XL", "FYR1-PANT-2-XL",
                  "FYR1-PANT-2", "D-2", datetime(2024, 12, 1, 10, 30), "PANT-2-XL"),
              row("B0AAAAAAA2", "AL2", "AMAZON", None, None, None, None, None, None, None, "TOP-3-M"),
              row("OLD-1-M", 8888, "MYNTRA", "Leia", "OLD-1", "OLD-1-M", "OLD-1-M", "OLD-1"),
              row("OLD-2-M", 7777, "MYNTRA", "Leia", "OLD-2", "OLD-2-M", "OLD-2-M", "OLD-2", None, None, "DELIST-OLD-2-M"),
              row("OLD-3-M", 6666, "MYNTRA", "Leia", "OLD-3", "OLD-3-M", "OLD-3-M", "OLD-3", None, None, "DELIST-OLD-3"),
              row("KU-1-L", "LSTFK1", "FLIPKART", "Leia", "KU-1", "KU-1-L", "KU-1-L", "KU-1", None, None, "KU-1-L", "Red"),
              ]
    book("MasterSheet.xlsx", [
        ("MASTER DATA", master),
        ("MASTER SKU", [["NEW STYLE", "NEW SKU", "MASTER STYLE", "MASTER SKU"], ["OLD-1", "OLD-1-M", "OLD-1", "OLD-1-M"]]),
        ("FABRIC CODE", [["SKU", "FABRCI CODE"], ["KU-1", "F-10"], ["KU-2", None], ["OLDONLY", "F-99"], ["TOP-3", "#N/A"]]),
        ("LAUNCH DATE & SIZE COUNT", [["SKU", "SIZES", "DATE"], ["KU-1", "s, m ,l", datetime(2025, 1, 2)],
                                     ["TOP-3", "M,L", date(2025, 2, 3)], ["OLD-1", "#REF!", None]]),
        ("Notes", [["A", "B", None], [1, 2.5, "x"], ["merged", None, True], [None, None, None]]),
        ("REMOVED LISTINGS", [["old"], ["gone"]]),
    ], merges={"FABRIC CODE": [(1, 1, 2, 1)], "Notes": [(2, 0, 2, 1)]})
    SPEC.write_text(json.dumps({"files": FILES}, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
