"""AJIO sends the returns of its newer listings with an empty SELLER SKU: the JioCode names it from the order lines."""
from __future__ import annotations

import json
from datetime import date, datetime

import polars as pl
from openpyxl import Workbook

from edots.workings.ajio_spf import master_engine as engine
from edots.workings.business_report import ajio
from edots.workings.order_recon import sources

ORDERS = pl.DataFrame({"Cust Order No": ["FN1", "FN1", "FN2", "FN3"], "Seller SKU": ["A-M", "B-M", "C-M", "D-M"],
                       "JioCode": ["701", "702.0", "703", "703"]})


def test_an_empty_sku_is_named_by_the_jiocode_and_a_given_one_stays():
    rtv = pl.DataFrame({"Cust Order No": ["FN1", "FN1", "FN2", "FN9"], "SELLER SKU": ["A-M", None, " ", "X-M"], "JioCode": ["701", "702", "703", "701"]})
    got = ajio.with_skus(rtv, ORDERS)
    assert got.columns == rtv.columns
    assert got["SELLER SKU"].to_list() == ["A-M", "B-M", None, "X-M"]            # 703 is sold under two SKUs: it names neither
    assert ajio.with_skus(None, ORDERS).height == 0


def test_the_order_list_sees_the_return_of_the_piece():
    orders = pl.DataFrame({"Cust Order No": ["FN1", "FN1"], "Seller SKU": ["A-M", "B-M"], "JioCode": ["701", "702"], "FWD Seller Order NO": ["1", "1"],
                           "FWD AWB": ["F1", "F1"], "Order Qty": ["1", "1"], "Cust Order Date": ["Tue Dec 01 10:00:00 IST 2026"] * 2, "Status": ["Delivered"] * 2,
                           "Pickup Timestamp": [None, None]}, schema_overrides={"Pickup Timestamp": pl.Utf8})
    rtv = pl.DataFrame({"Cust Order No": ["FN1"], "SELLER SKU": [None], "JioCode": ["702"], "RETURN ORDER NUMBER": ["RT1"], "Return QTY": ["1"],
                        "Return Status": ["RETURN_DELIVERED"], "3PL Delivery Status": ["Return Delivered"], "Return AWB No": ["R1"],
                        "Return Delivered Date": ["Tue Dec 08 10:00:00 IST 2026"], "Return Created Date": ["Fri Dec 04 10:00:00 IST 2026"],
                        "Return Carrier Name": ["DELHIVERY"], "Delivery Challan No": ["5"]}, schema_overrides={"SELLER SKU": pl.Utf8})
    lines = sources.ajio_lines(orders, rtv)
    assert dict(lines.select("SKU", pl.col("p_back").fill_null(False)).iter_rows()) == {"A-M": False, "B-M": True}


def test_the_master_names_its_own_lines_and_the_report_s_before_it_compares_them(tmp_path, monkeypatch):
    heads = list(dict.fromkeys([*engine.REQUIRED_HEADERS, "Return Status", "Return AWB No", "SELLER SKU", "JioCode", "FWD B2B INVOICE No", "FWD AWB",
                                "Return Delivered Date", engine.IMPORTED_HEADER, engine.SUMMARY_ACCOUNT_HEADER]))
    at = {h: i for i, h in enumerate(heads)}
    row = dict.fromkeys(heads)
    row.update({"RETURN ORDER NUMBER": "RT1", "FWD B2B INVOICE No": "I1", "JioCode": 702, "Return Created Date": date(2026, 12, 8), "FWD AWB": "F1",
                "Return Status": "RETURN_CREATED"})
    rows = [[row[h] for h in heads]]
    wb = Workbook()
    wb.worksheets[0].append(["RETURN ORDER NUMBER", "FWD B2B INVOICE No", "SELLER SKU", "JioCode", "Return Created Date", "Return Status", "FWD AWB", "POB ID"])
    for line in (["RT1", "I1", "B-M", "702", datetime(2026, 12, 8), "RETURN_DELIVERED", "F1", "P"],      # AJIO has named it since: the same line
                 ["RT2", "I2", None, "701", datetime(2026, 12, 9), "RETURN_CREATED", "F2", "P"],         # two pieces of one parcel, both without a SKU
                 ["RT2", "I2", None, "704", datetime(2026, 12, 9), "RETURN_CREATED", "F2", "P"]):
        wb.worksheets[0].append(line)
    wb.save(tmp_path / "r.xlsx")
    (tmp_path / "names.json").write_text(json.dumps({"701": "A-M", "702": "B-M", "704": "E-M"}), encoding="utf-8")
    monkeypatch.setattr(engine, "SKU_NAMES", tmp_path / "names.json")
    monkeypatch.setattr(engine, "input_files", lambda: [tmp_path / "r.xlsx"])
    engine.ingest_input(heads, rows)
    assert [(r[at["RETURN ORDER NUMBER"]], r[at["SELLER SKU"]], r[at["Return Status"]]) for r in rows] == [
        ("RT1", "B-M", "RETURN_DELIVERED"), ("RT2", "A-M", "RETURN_CREATED"), ("RT2", "E-M", "RETURN_CREATED")]
