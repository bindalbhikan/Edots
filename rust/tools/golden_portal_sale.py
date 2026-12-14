"""The portal sale report's counting, writing and Telegram report on made-up portal reports: its shadow bundle as the
golden answer (rust/fixtures/golden/portal_sale.json).

The production counts (`portal_sale.numbers`: Myntra, Flipkart, AJIO), `pipeline.flipkart_latest` (OMSGuru and Seller
Hub stubbed), `pipeline.write_source` and `pipeline.report_text` run on the made-up reports below, in the order
`pipeline.run` calls them, with a small in-memory workbook in place of PORTAL SALE REPORT.xlsx; nothing goes on the
network. The Rust test (crates/ultron-sales/tests/parity.rs) reruns them on the bundle and must find no difference.
"""
from __future__ import annotations

import json
import os
import tempfile
from collections import Counter
from datetime import date
from pathlib import Path

FIRST, LAST = date(2026, 11, 20), date(2026, 12, 12)


def frame(rows: list[dict]):
    import polars as pl
    return pl.DataFrame(rows, infer_schema_length=None)


def myntra_reports():
    a = [
        {"created on": "2026-11-20 10:00:00", "po_type": "PPMP", "order status": "C", "rto creation date": None,
         "return creation date": None},
        {"created on": "2026-11-20 11:00:00", "po_type": "PPMP", "order status": "F", "rto creation date": None,
         "return creation date": None},
        {"created on": "2026-11-20 12:00:00", "po_type": "PPMP", "order status": "F", "rto creation date": "2026-11-29",
         "return creation date": None},
        {"created on": "2026-12-02 09:00:00", "po_type": " fbm ", "order status": "RTO", "rto creation date": None,
         "return creation date": None},
        {"created on": "2026-12-02 09:30:00", "po_type": "SJIT", "order status": "C", "rto creation date": None,
         "return creation date": "2026-12-09"},
        {"created on": "2026-12-05", "po_type": None, "order status": None, "rto creation date": None,
         "return creation date": None},
        {"created on": None, "po_type": "PPMP", "order status": "C", "rto creation date": None, "return creation date": None},
        {"created on": "05/12/2026", "po_type": "PPMP", "order status": "C", "rto creation date": None,
         "return creation date": None},
    ]
    b = [{"created on": "2026-12-11 08:00:00", "po_type": "PPMP", "order status": "WP", "rto creation date": None,
          "return creation date": None}] * 3
    return [frame(a), frame(b)]


def flipkart_report():
    rows = [
        {"order_date": "2026-11-21 10:00:00", "quantity": "2", "fulfilment_type": "NON_FBF", "order_item_status": "DELIVERED"},
        {"order_date": "2026-11-21 11:00:00", "quantity": None, "fulfilment_type": "FBF", "order_item_status": "RETURNED"},
        {"order_date": "2026-11-21 12:00:00", "quantity": "abc", "fulfilment_type": "f b f", "order_item_status": "cancelled"},
        {"order_date": "2026-12-03", "quantity": "1", "fulfilment_type": None, "order_item_status": "RETURN_REQUESTED"},
        {"order_date": "2026-12-03", "quantity": "0", "fulfilment_type": "FBF_LITE", "order_item_status": "DELIVERED"},
        {"order_date": "2026-12-10", "quantity": "3", "fulfilment_type": "FBF", "order_item_status": " Cancelled "},
        {"order_date": None, "quantity": "1", "fulfilment_type": "FBF", "order_item_status": "DELIVERED"},
    ]
    return frame(rows)


def ajio_reports():
    orders = frame([
        {"cust order no": "A1", "cust order date": "Fri Nov 20 10:00:00 IST 2026", "order qty": "2", "cancelled qty": "1"},
        {"cust order no": "A1", "cust order date": "Sat Nov 28 10:00:00 IST 2026", "order qty": "1", "cancelled qty": None},
        {"cust order no": "A2", "cust order date": "Wed Dec 02 18:30:00 IST 2026", "order qty": None, "cancelled qty": "0"},
        {"cust order no": "A3", "cust order date": "Sat Dec 05 07:00:00 IST 2026", "order qty": "1", "cancelled qty": None},
        {"cust order no": "A4", "cust order date": "Thu Dec 05 07:00:00 IST 2026", "order qty": "1", "cancelled qty": None},
        {"cust order no": None, "cust order date": "Sat Dec 05 08:00:00 IST 2026", "order qty": "4", "cancelled qty": None},
    ])
    returns = frame([
        {"cust order no": "A1", "3pl delivery status": "Delivered", "return order number": "R1", "seller sku": "S1", "return qty": "1"},
        {"cust order no": "A1", "3pl delivery status": "Delivered", "return order number": "R1", "seller sku": "S1", "return qty": "5"},
        {"cust order no": "A2", "3pl delivery status": "Pickup Cancelled", "return order number": "R2", "seller sku": "S2", "return qty": "1"},
        {"cust order no": "A2", "3pl delivery status": None, "return order number": "R3", "seller sku": "S2", "return qty": None},
        {"cust order no": "A9", "3pl delivery status": "Delivered", "return order number": "R4", "seller sku": "S9", "return qty": "1"},
        {"cust order no": "A4", "3pl delivery status": "In transit", "return order number": "R5", "seller sku": "S4", "return qty": "1"},
    ])
    return orders, returns


class Sheet:
    def __init__(self, cells: dict):
        self.cells = cells

    def cell(self, r, c):
        class Cell:
            value = self.cells.get((r, c))
        return Cell()


class Book:
    """PORTAL SALE REPORT in memory: one row per day, one column per block and metric (NYKAA has no CANCEL)."""

    def __init__(self, days: list[date], blocks: list[str], metrics: tuple):
        self.rows = {d: i + 4 for i, d in enumerate(days)}
        self.layout_map = {b: {m: 2 + j * 3 + k for k, m in enumerate(metrics) if not (b == "NYKAA" and m == "CANCEL")}
                           for j, b in enumerate(blocks)}
        self.cells: dict = {}

    def write(self, day, block, metric, value):
        col = self.layout_map.get(block, {}).get(metric)
        if col and day in self.rows:
            self.cells[(self.rows[day], col)] = value

    def month_sheet(self, year, month):
        return Sheet(self.cells)

    def layout(self, ws):
        return self.layout_map, self.rows, None

    def month_sum(self, day, block, metric):
        from ultron.workings.sale.workbook import SaleWorkbook
        rows = {d: r for d, r in self.rows.items() if (d.year, d.month) == (day.year, day.month)}
        saved, self.rows = self.rows, rows
        try:
            return SaleWorkbook.month_sum(self, day, block, metric)
        finally:
            self.rows = saved


def run() -> dict:
    from ultron.workings.core import rust_shadow
    from ultron.workings.portal_sale import numbers as n
    from ultron.workings.portal_sale import pipeline as p

    days = p.span(FIRST, LAST)
    saved = os.environ.get("RUST_SHADOW")
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        os.environ["RUST_SHADOW"] = "1"
        undo = rust_shadow.output_dir
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        try:
            shadow = rust_shadow.start("portal-sale")
            book = Book(p.span(date(2026, 12, 1), date(2026, 12, 31)), p.BLOCKS, p.METRICS)
            # December days written before this run: one left blank (its source failed then), one a formula
            book.cells[(book.rows[date(2026, 12, 1)], book.layout_map["MEESHO"]["GROSS"])] = 6
            book.cells[(book.rows[date(2026, 12, 2)], book.layout_map["MEESHO"]["GROSS"])] = "=1+1"
            book.cells[(book.rows[date(2026, 12, 3)], book.layout_map["MEESHO"]["RETURN"])] = 2.0
            notes: list[str] = ["OMSGuru left out: login refused"]

            myntra = p.Numbers()
            for df in myntra_reports():
                myntra.add(n.myntra_orders(df))
            myntra.cover(("MYNTRA", "SJIT"), days)

            ajio = p.Numbers()
            orders, returns = ajio_reports()
            ajio.add(n.ajio_orders(orders, returns))
            ajio.cover(("AJIO B2C",), p.span(FIRST, date(2026, 12, 9)))

            flip = p.Numbers()
            flip.add(n.flipkart_orders(flipkart_report()))
            flip.cover(("FLIPKART", "FBF"), p.span(FIRST, date(2026, 12, 10)))
            flip.notes.append("Flipkart Orders 20 Nov to 12 Dec stops at 10 Dec")

            def oms(ds):
                got = p.Numbers()
                got.values["GROSS"].update({(date(2026, 12, 11), "FLIPKART"): 4})
                got.values["CANCEL"].update({(date(2026, 12, 11), "FLIPKART"): 1})
                got.cover({"FLIPKART"}, ds)
                return got

            def fbf(ds):
                return Counter({date(2026, 12, 11): 2, date(2026, 12, 12): 5}), Counter({date(2026, 12, 12): 1})

            for name, src in (("Myntra", myntra), ("AJIO", ajio), ("Flipkart", flip)):
                notes += src.notes
                if name == "Flipkart":
                    p.flipkart_latest(src, days, notes, oms=oms, fbf=fbf)
                p.write_source(book, src, days, notes, name)
            text = p.report_text(book, LAST, notes)
            p.record_month(shadow, book, LAST, notes, text)
            return json.loads((out / "shadow" / "portal-sale" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            rust_shadow.output_dir = undo
            if saved is None:
                os.environ.pop("RUST_SHADOW", None)
            else:
                os.environ["RUST_SHADOW"] = saved
