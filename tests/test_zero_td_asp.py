"""Myntra zero TD ASP: the PRICE CHECK SHEET read, each style once with the zero TD sheet, ASP of the sizes in stock,
the 999-1100 band."""
import polars as pl
import xlsxwriter

from edots.workings.myntra_zero_td import pipeline


def _style(sid, prices):
    sizes = [{"label": str(i), "available": True, "sizeSellerData": [{"availableCount": 2, "mrp": 2000,
                                                                       "discountedPrice": p}]}
             for i, p in enumerate(prices)]
    return {"id": sid, "mrp": 2000, "sizes": sizes, "sellers": []}


def test_price_sheet_and_asp(tmp_path):
    path = tmp_path / "PRICE CHECK SHEET.xlsx"
    wb = xlsxwriter.Workbook(str(path))
    ws = wb.add_worksheet("Input")
    ws.write_row(0, 0, ["Style ID", "URL", "HSN", "GST", "TP With GST"])
    for r, row in enumerate([[11, None, None, None, 500], [12, None, None, None, None], [12, None, None, None, 1],
                             ["x"], [13]], 1):
        ws.write_row(r, 0, row)
    wb.add_worksheet("Instructions")
    wb.close()
    price = pipeline.read_price_sheet(path)
    assert price["STYLE ID"].to_list() == [11, 12, 13]           # duplicates and bad ids dropped

    zero = {"MAIN": pl.DataFrame({"STYLE ID": [10, 11], "ACCOUNTS": ["MAIN", "MAIN"], "BRAND": ["B", "B"],
                                  "MY SKU": ["A", "C"], "FINAL SKU": [None, "FC"]})}
    found = {10: pipeline.check(_style(10, [1000, 1100])), 11: pipeline.check(_style(11, [999])),
             12: pipeline.check(_style(12, [1200, 1300])), 13: pipeline.check("no answer")}
    master = {"DBCC": pl.DataFrame({"STYLE ID": [12], "BRAND": ["M"], "MY SKU": ["S12"], "FINAL SKU": [None]})}
    asp = pipeline.asp_table(zero, price, found, master)
    assert asp["STYLE ID"].to_list() == [10, 11, 12, 13]           # each style once
    assert asp["IN"].to_list() == ["ZERO TD SHEET", "BOTH", "PRICE CHECK", "PRICE CHECK"]
    assert asp["ASP"].to_list() == [1050.0, 999.0, 1250.0, None]   # not checked: no ASP, never 0
    assert asp.filter(pl.col("STYLE ID") == 12)["SKU"].item() == "S12"
    assert pipeline.asp_band(asp)["STYLE ID"].to_list() == [10, 11]
