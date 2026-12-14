"""The business report's payment reconciliation and P&L on made-up order lines, their shadow bundle as the golden
answer (rust/fixtures/golden/business_report.json).

The production `payment_recon.report.make` and `business_report.pnl.write` run on each portal's lines below (Myntra,
Flipkart, AJIO) with the SPF masters and Drive stubbed and today fixed at 12 Dec 2026; nothing goes on the network.
The lines cover every SHOULD GET and PROBLEM rule (delivered, short and not paid, money taken back, returns and RTOs
charged more, debited returns not back, cancelled, not dispatched, not due yet, payment not known) and the P&L's
unknown, part-paid and no-cost months over two financial years. The Rust test (crates/ultron-sales/tests/parity.rs)
reruns the rules on the bundle and must find no difference.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
from datetime import date, datetime
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))

TODAY = date(2026, 12, 12)
OLD = datetime(2026, 9, 5)
NEW = datetime(2026, 12, 1)
PAID = datetime(2026, 12, 10)


def month(d: datetime) -> datetime:
    return datetime(d.year, d.month, 1)


def frame(base: dict, rows: list[dict]):
    import polars as pl
    out = []
    for r in rows:
        row = {**base, **r}
        row["ORDER MONTH"] = month(row["ORDER DATE"]) if row.get("ORDER DATE") else row.get("ORDER MONTH")
        out.append(row)
    return pl.DataFrame(out, infer_schema_length=None)


def myntra():
    base = {"ACCOUNT": "MAIN", "ORDER DATE": OLD, "STORE ORDER ID": "", "ORDER LINE ID": "", "SELLER SKU CODE": "AB-1-M",
            "FINAL MY SKU": "AB-1", "MY SKU": "AB-1-M", "QTY": 1, "SALE PRICE (FINAL AMOUNT)": 1000.0,
            "PORTAL ORDER STATUS": "Complete", "FINAL STATUS": "Delivered", "RETURN CREATED DATE": None, "RTO DATE": None,
            "FWD SETTLED AMT": 800.0, "FWD PAYMENT DATE": PAID, "COMMISSION": -150.0, "FWD LOGISTICS": -40.0,
            "TCS + TDS": -10.0, "REVERSE SETTLED AMT": None, "REVERSE PAYMENT DATE": None, "RETURN LOGISTICS FEE": None,
            "SPF / NOD AMT": None, "NET SETTLEMENT": 800.0, "PAYMENT STATUS": "Settled"}
    ret = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": datetime(2026, 9, 20), "RETURN LOGISTICS FEE": -60.0,
           "REVERSE SETTLED AMT": -1000.0, "REVERSE PAYMENT DATE": datetime(2026, 10, 2)}
    rows = [
        {"STORE ORDER ID": "ok", "ORDER LINE ID": "1"},
        {"STORE ORDER ID": "short", "ORDER LINE ID": "2", "FWD SETTLED AMT": 700.0, "NET SETTLEMENT": 700.123},
        {"STORE ORDER ID": "unpaid", "ORDER LINE ID": "3", "FWD SETTLED AMT": None, "NET SETTLEMENT": None,
         "PAYMENT STATUS": "Payment Pending"},
        {"STORE ORDER ID": "recent", "ORDER LINE ID": "4", "ORDER DATE": NEW, "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
        {"STORE ORDER ID": "taken", "ORDER LINE ID": "5", "REVERSE SETTLED AMT": -800.0, "NET SETTLEMENT": 0.0,
         "SELLER SKU CODE": "CD-2-S", "FINAL MY SKU": "CD-2", "MY SKU": "CD-2-S"},
        {**ret, "STORE ORDER ID": "fair", "ORDER LINE ID": "11", "NET SETTLEMENT": -260.0},
        {**ret, "STORE ORDER ID": "over", "ORDER LINE ID": "12", "NET SETTLEMENT": -400.0},
        {**ret, "STORE ORDER ID": "lost", "ORDER LINE ID": "13", "NET SETTLEMENT": -260.0},
        {**ret, "STORE ORDER ID": "claimed", "ORDER LINE ID": "14", "NET SETTLEMENT": -260.0},
        {**ret, "STORE ORDER ID": "nod", "ORDER LINE ID": "15", "NET SETTLEMENT": -260.0, "SPF / NOD AMT": 500.0},
        {"STORE ORDER ID": "rto", "ORDER LINE ID": "16", "FINAL STATUS": "RTO", "PORTAL ORDER STATUS": "RTO",
         "RTO DATE": datetime(2026, 9, 25), "FWD SETTLED AMT": None, "NET SETTLEMENT": -300.0, "COMMISSION": None,
         "TCS + TDS": None},
        {"STORE ORDER ID": "cancel", "ORDER LINE ID": "17", "FINAL STATUS": "Cancelled", "PORTAL ORDER STATUS": "Cancelled",
         "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
        {"STORE ORDER ID": "cancelcharged", "ORDER LINE ID": "18", "FINAL STATUS": "Cancelled", "FWD SETTLED AMT": None,
         "NET SETTLEMENT": -25.0},
        {"STORE ORDER ID": "stuck", "ORDER LINE ID": "19", "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed",
         "ORDER DATE": datetime(2026, 12, 1), "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
        {"STORE ORDER ID": "wp", "ORDER LINE ID": "20", "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "WP",
         "ORDER DATE": datetime(2026, 12, 9), "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
        {"STORE ORDER ID": "monthly", "ORDER LINE ID": "21", "ORDER DATE": datetime(2026, 7, 3),
         "PAYMENT STATUS": "No Payment Report", "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
        {"STORE ORDER ID": "two", "ORDER LINE ID": "22", "QTY": 2, "SALE PRICE (FINAL AMOUNT)": 2000.0,
         "FWD SETTLED AMT": 1600.0, "NET SETTLEMENT": 1600.0, "ORDER DATE": datetime(2026, 10, 14), "ACCOUNT": "PPMP"},
        {"STORE ORDER ID": "nostyle", "ORDER LINE ID": "23", "FINAL MY SKU": "", "MY SKU": "ZZ-9-M",
         "SELLER SKU CODE": "ZZ-9-M", "ORDER DATE": datetime(2026, 10, 20)},
        {"STORE ORDER ID": "march", "ORDER LINE ID": "24", "ORDER DATE": datetime(2026, 3, 15),
         "FWD PAYMENT DATE": datetime(2026, 4, 20)},
        {"STORE ORDER ID": "nodate", "ORDER LINE ID": "25", "ORDER DATE": None, "ORDER MONTH": datetime(2026, 8, 1),
         "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
    ]
    back = {"11": "Return Received", "12": "Return Received", "13": "", "14": "SPF Paid", "15": "",
            "5": "Payment Received"}
    return frame(base, rows), back


def flipkart():
    base = {"ORDER DATE": OLD, "SKU": "EF-3-M", "FINAL MY SKU": "EF-3", "MY SKU": "EF-3-M", "QTY": 1, "SALE VALUE": 600.0,
            "OMS STATUS": "", "FINAL STATUS": "Delivered", "DISPATCHED DATE": "2026-09-06", "RETURN DATE": None,
            "MARKETPLACE FEE": -90.0, "REVERSE SHIPPING FEE": None, "REFUND": None, "TCS": -3.0, "TDS": -2.0,
            "NET SETTLEMENT": 505.0, "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    rows = [
        {"ORDER ID": "ok"},
        {"ORDER ID": "reverse", "REVERSE SHIPPING FEE": -45.0, "NET SETTLEMENT": 460.0},
        {"ORDER ID": "nopay", "NET SETTLEMENT": None, "PAYMENT STATUS": "Payment Pending"},
        {"ORDER ID": "noreport", "NET SETTLEMENT": None, "PAYMENT STATUS": "No Payment Report"},
        {"ORDER ID": "ret", "FINAL STATUS": "Customer Return", "REFUND": -600.0, "REVERSE SHIPPING FEE": -45.0,
         "NET SETTLEMENT": -140.0, "OMS STATUS": "Return Received", "RETURN DATE": datetime(2026, 9, 18)},
        {"ORDER ID": "retover", "FINAL STATUS": "Customer Return", "REFUND": -600.0, "REVERSE SHIPPING FEE": -45.0,
         "NET SETTLEMENT": -400.0, "RETURN DATE": datetime(2026, 9, 18)},
        {"ORDER ID": "transit", "FINAL STATUS": "In Transit", "DISPATCHED DATE": None, "NET SETTLEMENT": None,
         "ORDER DATE": datetime(2026, 11, 20)},
        {"ORDER ID": "taken", "REFUND": -505.0, "NET SETTLEMENT": 0.0, "ORDER DATE": datetime(2026, 10, 1)},
        {"ORDER ID": "late", "ORDER DATE": datetime(2026, 11, 25), "NET SETTLEMENT": None},
        {"ORDER ID": "nan", "SALE VALUE": float("nan"), "ORDER DATE": datetime(2026, 10, 5)},
    ]
    return frame(base, rows)


def ajio():
    base = {"ORDER DATE": OLD, "SELLER SKU": "GH-4-L", "FINAL MY SKU": "GH-4", "MY SKU": "GH-4-L", "QTY": 1,
            "SALE VALUE": 2000.0, "INVOICE VALUE": 1500.0, "OMS STATUS": "", "FINAL STATUS": "Delivered",
            "SHIPMENT DATE": "2026-09-06", "RETURN CREATED DATE": None, "INVOICE PAID": 1498.5, "CREDIT NOTE DEBIT": None,
            "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    rows = [
        {"CUST ORDER NO": "sold"},
        {"CUST ORDER NO": "returned", "FINAL STATUS": "Customer Return", "CREDIT NOTE DEBIT": -1500.0,
         "RETURN CREATED DATE": datetime(2026, 9, 20)},
        {"CUST ORDER NO": "twice", "FINAL STATUS": "Customer Return", "CREDIT NOTE DEBIT": -3000.0,
         "RETURN CREATED DATE": datetime(2026, 9, 20)},
        {"CUST ORDER NO": "short", "INVOICE PAID": 1400.0},
        {"CUST ORDER NO": "novalue", "INVOICE VALUE": 0.0, "INVOICE PAID": 400.0},
        {"CUST ORDER NO": "back", "OMS STATUS": "Return Received", "CREDIT NOTE DEBIT": -1500.0},
        {"CUST ORDER NO": "rto", "OMS STATUS": "Cancelled Return Received", "CREDIT NOTE DEBIT": -1500.0},
        {"CUST ORDER NO": "kept", "OMS STATUS": "Delivered", "CREDIT NOTE DEBIT": -1500.0},
        {"CUST ORDER NO": "lost", "FINAL STATUS": "Customer Return", "CREDIT NOTE DEBIT": -1500.0,
         "RETURN CREATED DATE": datetime(2026, 9, 20)},
        {"CUST ORDER NO": " spaced ", "FINAL STATUS": "Customer Return", "CREDIT NOTE DEBIT": -1500.0,
         "RETURN CREATED DATE": datetime(2026, 9, 20)},
        {"CUST ORDER NO": "file", "PAYMENT STATUS": "As per monthly file"},
        {"CUST ORDER NO": "nov", "ORDER DATE": datetime(2026, 11, 1), "INVOICE PAID": None},
        {"CUST ORDER NO": "unpaid", "INVOICE PAID": None},
        {"CUST ORDER NO": "stuck", "FINAL STATUS": "In Transit", "SHIPMENT DATE": None, "INVOICE PAID": None,
         "ORDER DATE": datetime(2026, 11, 30)},
    ]
    for r in rows:      # the report's net settlement: the SRM ledger's G4 and IC of the line
        paid, credit = r.get("INVOICE PAID", base["INVOICE PAID"]), r.get("CREDIT NOTE DEBIT")
        r["NET SETTLEMENT"] = None if paid is None and credit is None else (paid or 0) + (credit or 0)
    back = {"lost|GH-4-L": "", "returned|GH-4-L": "Return Received", "spaced|GH-4-L": ""}
    return frame(base, rows), back


COSTS = {"AB-1": 300.0, "CD-2": 150.5, "EF-3": 210.0, "GH-4": 640.0, "UNUSED": 1.0}


def case(portal, raw, back, value, settle, recv_all, unknown, out: Path, costs=COSTS) -> None:
    from ultron.workings.business_report import pnl
    from ultron.workings.business_report.workbook import Report
    from ultron.workings.payment_recon import report
    rep = Report(portal=portal, raw=raw, raw_cols=raw.columns, value=value, settle=settle, unknown=unknown,
                 recv_all=recv_all)
    undo = [(report, n, getattr(report, n)) for n in ("myntra_back", "ajio_back")]
    try:
        report.myntra_back = lambda d: back
        report.ajio_back = lambda d: back
        report.make(rep, out, SimpleNamespace(no_upload=True), today=TODAY)
    finally:
        for m, n, v in undo:
            setattr(m, n, v)
    pnl.write(rep, out / pnl.file_name(portal, raw["ORDER MONTH"].min(), raw["ORDER MONTH"].max()), costs,
              "Cost sheet: made up")


def run() -> dict:
    from ultron.workings.core import rust_shadow
    m_raw, m_back = myntra()
    a_raw, a_back = ajio()
    saved = os.environ.get("RUST_SHADOW")
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        os.environ["RUST_SHADOW"] = "1"
        undo = rust_shadow.output_dir
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        try:
            rec = rust_shadow.start("business-report")
            case("MYNTRA", m_raw, m_back, "SALE PRICE (FINAL AMOUNT)", "NET SETTLEMENT", False,
                 {"recv": {datetime(2026, 7, 1)}, "nv": {datetime(2026, 8, 1)}}, out)
            case("FLIPKART", flipkart(), None, "SALE VALUE", "NET SETTLEMENT", True, {}, out)
            case("AJIO", a_raw, a_back, "SALE VALUE", "NET SETTLEMENT", True, {"gq": {date(2026, 11, 1)}}, out)
            case("AJIO", a_raw, None, None, None, True, {}, out, costs={})      # no value, no payment, no cost read
            rec.save()
            return json.loads((out / "shadow" / "business-report" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            rust_shadow.output_dir = undo
            if saved is None:
                os.environ.pop("RUST_SHADOW", None)
            else:
                os.environ["RUST_SHADOW"] = saved
