"""A whole Python AJIO TAT run on made-up orders, its shadow bundle as the golden answer (rust/fixtures/golden/ajio_tat.json).

The production `ultron.workings.ajio_tat.pipeline.run` runs end to end with every outside service replaced by the
made-up data below (OMSGuru, the courier sites, the ERP, AJIO's order report and tickets, Drive, Telegram) and the
clock fixed at 14 Dec 2026 18:05. Nothing goes on the network; the tickets run dry. The Rust test
(crates/ultron-workings/tests/ajio_tat_parity.rs) reruns the rules on the bundle and must find no difference.

The orders cover: a complete order (skipped), an open pickup from before the window (read again, follow-up due on
its courier ticket), one too old to track, a PENDING- row replaced by its invoice, one AJIO order on two invoices,
a cancelled order never picked up, an order with an old ticket in the master, one without a courier, a two-item
invoice, pickup scans (exact, Ekart, first movement, attempt only), a date-only dispatch log, ERP label prints
(earliest wins, an empty "printed by"), AJIO pickup times and customer order numbers, a tracking failure.
"""
from __future__ import annotations

import json
import os
import tempfile
from argparse import Namespace
from datetime import date, datetime
from pathlib import Path
from types import SimpleNamespace

NOW = datetime(2026, 12, 14, 18, 5, 0)
TODAY = date(2026, 12, 14)

OLD = [
    # complete: picked on time, delivered
    dict(inv="INV-1001", oid="300001", awb="BD1001", c="BLUEDART", ot="2026-12-05 09:30:00", pt="2026-12-05 11:00:00",
         rts="2026-12-05 15:00:00", ex=True, pk="2026-12-06 11:00:00", item="Shipped", cs="DELIVERED", lu="2026-12-06"),
    # open pickup from before the window: read again; its courier ticket gets a follow-up
    dict(inv="INV-1002", oid="300002", awb="DL1002", c="DELHIVERY", ot="2026-12-10 14:00:00", pt="2026-12-10 16:00:00",
         rts="2026-12-11 10:00:00", ex=True, item="Ready to ship", cs="PENDING", lu="2026-12-13"),
    # open but older than TRACK_DAYS
    dict(inv="INV-1003", oid="300003", awb="XB1003", c="XPRESSBEES", ot="2026-11-01 12:00:00", pt="2026-11-01 15:00:00",
         rts="2026-11-02 10:00:00", ex=True, item="Ready to ship", cs="PENDING", lu="2026-11-02"),
    # no invoice yet: replaced by INV-1005 from OMSGuru
    dict(inv="PENDING-300005", oid="300005", ot="2026-12-13 11:00:00", item="Pending", lu="2026-12-13"),
    # one AJIO order on two invoices: the newest row stays
    dict(inv="INV-1006", oid="300006", awb="BD1006", c="BLUEDART", ot="2026-12-07 09:00:00", pt="2026-12-07 10:00:00",
         rts="2026-12-07 11:00:00", ex=True, pk="2026-12-07 12:30:00", item="Delivered", cs="DELIVERED", lu="2026-12-08"),
    dict(inv="INV-1007", oid="300006", awb="BD1007", c="BLUEDART", ot="2026-12-07 09:00:00", pt="2026-12-07 10:00:00",
         rts="2026-12-07 11:00:00", ex=True, pk="2026-12-08 09:00:00", item="Delivered", cs="DELIVERED", lu="2026-12-12"),
    # cancelled after it was processed, never picked up: one ticket
    dict(inv="INV-1008", oid="300008", awb="SF1008", c="SHADOWFAX", ot="2026-12-09 10:30:00", pt="2026-12-09 12:00:00",
         rts="2026-12-09 14:00:00", ex=True, item="Cancelled", cs="PENDING", lu="2026-12-12"),
    # an old one-per-order ticket in the master
    dict(inv="INV-1009", oid="300009", awb="EC1009", c="Ecom Express", ot="2026-12-11 13:00:00", pt="2026-12-11 16:00:00",
         rts="2026-12-11 17:00:00", ex=True, item="Packed", tk="TK-8001", lu="2026-12-12"),
    # no courier name
    dict(inv="INV-1010", oid="300010", awb="NA1010", ot="2026-12-12 09:00:00", pt="2026-12-12 11:00:00",
         rts="2026-12-12", ex=False, item="Ready to ship", lu="2026-12-12"),
]

COLS = ["Input Identifier", "Internal Order ID", "Channel Order ID", "Sub-Order Internal ID", "SKU Code", "Qty",
        "Item Status", "Order Date", "Invoice Date", "SLA Date", "Pack Log", "Dispatch Log", "AWB / Shipment Tracker",
        "Shipping Company", "Warehouse", "Payment Mode", "Channel"]


def line(inv, internal, oid, item, od, inv_date="", dlog="", awb="", courier="", sku="SKU-1"):
    return dict(zip(COLS, [inv, internal, oid, internal + "-1", sku, 1, item, od, inv_date, "", "", dlog, awb, courier,
                           "Main", "Prepaid", "AJIO"]))


LINES = [
    line("INV-2001", "9001", "400001", "Shipped", "December 13, 2026 09:15:00 AM", "December 13, 2026 11:20:00 AM",
         "2026-12-13 16:00:05 by store", "BD2001 (Bluedart)", "BLUEDART"),
    line("INV-2001", "9001", "400001", "Ready to ship", "December 13, 2026 09:15:00 AM", "December 13, 2026 11:20:00 AM",
         "2026-12-13 16:00:05 by store", "BD2001 (Bluedart)", "BLUEDART", sku="SKU-2"),
    line("INV-2002", "9002", "400002", "Shipped", "December 13, 2026 02:45:00 PM", "December 13, 2026 06:00:00 PM",
         "", "DL2002", "DELHIVERY"),
    line("INV-2003", "9003", "400003", "Ready to ship", "December 14, 2026 08:30:00 AM", "December 14, 2026 01:15:00 PM",
         "", "XB2003", "XPRESSBEES"),
    line("INV-2004", "9004", "400004", "Pending", "December 14, 2026 11:40:00 AM"),
    line("INV-1005", "9005", "300005", "Ready to ship", "December 13, 2026 11:00:00 AM", "December 14, 2026 10:00:00 AM",
         "2026-12-14", "SF1005", "SHADOWFAX"),
    line("INV-2006", "9006", "400006", "Ready to ship", "December 14, 2026 09:50:00 AM", "December 14, 2026 12:40:00 PM",
         "", "BD2006", "BLUEDART"),
    line("INV-2007", "9007", "400007", "Cancelled", "December 13, 2026 10:05:00 AM", "December 13, 2026 01:00:00 PM",
         "", "DL2007", "DELHIVERY"),
    line("INV-2009", "9009", "400009", "Shipped", "December 14, 2026 09:00:00 AM", "December 14, 2026 10:00:00 AM",
         "", "EK2009", "EKART"),
    line("INV-1002", "9102", "300002", "Ready to ship", "December 10, 2026 02:00:00 PM", "December 10, 2026 04:00:00 PM",
         "", "DL1002", "DELHIVERY"),
]

HIST = [("9001", "Processing", "December 13, 2026 11:00:00 AM"), ("9001", "Ready to ship", "December 13, 2026 03:30:00 PM"),
        ("9001", "Ready to ship", "December 13, 2026 04:10:00 PM"), ("9003", "Ready to ship", "December 14, 2026 01:30:00 PM"),
        ("9006", "Ready to ship", "December 14, 2026 12:45:00 PM"), ("9102", "Ready to ship", "December 11, 2026 10:00:00 AM"),
        ("9005", "Processing", "not a time")]

# AWB -> (partner, status, ok, error, [(seq, timestamp, status)])
TRACKING = {
    "BD2001": ("Bluedart", "IN_TRANSIT", True, "", [(1, "2026-12-13 16:30:00", "Manifested"),
                                                    (2, "2026-12-14 11:05:00", "Shipment Picked Up")]),
    "DL2002": ("Delhivery", "IN_TRANSIT", True, "", [(1, "2026-12-13T19:00:00", "Data Received"),
                                                     (2, "2026-12-14 14:00:00", "In Transit")]),
    "XB2003": ("Xpressbees", "OUT_FOR_PICKUP", True, "", [(1, "2026-12-14 15:00:00", "Out for Pickup")]),
    "EK2009": ("Ekart", "IN_TRANSIT", True, "", [(1, "2026-12-14 11:30:00", "PickupReceived - Motavarachahub_STV_PL")]),
    "DL1002": ("Delhivery", "PENDING", True, "", [(1, "2026-12-11 11:00:00", "Pickup Scheduled"),
                                                  (2, "bad time", "Pending")]),
    "BD2006": ("Bluedart", "UNKNOWN", False, "timeout", []),
    "DL2007": ("Delhivery", "CANCELLED", True, "", []),
}

TICKETS = [
    {"ticketId": "TK-9001", "subject": "PICKUP NOT DONE | DELHIVERY | 1 order", "createdDate": "2026-12-12T10:00:00",
     "orderId": "300002"},
    {"ticketId": "TK-7001", "subject": "PICKUP NOT DONE | Order 300099", "createdDate": "2026-12-01T10:00:00",
     "orderId": "300099"},
]
DETAILS = [{"ticketId": "TK-9001", "createdDate": "2026-12-12T10:00:00", "comments": [],
            "description": "Hi Team,\n\n1. Order ID 300002 - AWB DL1002\n\nThanks"}]

AJIO_REPORT = [
    {"Cust Order No": "FN1001", "FWD Seller Order NO": "400001", "FWD AWB": "BD2001", "Seller Invoice No": "INV-2001",
     "Pickup Timestamp": "Mon Dec 14 11:20:00 IST 2026", "Status": "SHIPPED"},
    {"Cust Order No": "FN1002", "FWD Seller Order NO": "400002.0", "FWD AWB": "dl2002", "Seller Invoice No": "INV-2002",
     "Pickup Timestamp": None, "Status": "SHIPPED"},
    {"Cust Order No": "FN1005", "FWD Seller Order NO": "300005", "FWD AWB": "SF1005", "Seller Invoice No": "INV-1005",
     "Pickup Timestamp": "", "Status": "PACKED"},
    {"Cust Order No": None, "FWD Seller Order NO": "400003", "FWD AWB": "XB2003", "Seller Invoice No": "INV-2003",
     "Pickup Timestamp": "Mon Dec 14 17:00:00 IST 2026", "Status": "SHIPPED"},
]

ERP = [{"Order ID": "sf1005 ", "Created On": datetime(2026, 12, 14, 10, 5, 7), "Created By": "packer1"},
       {"Order ID": "BD2001", "Created On": "2026-12-13 15:10:00", "Created By": "packer2"},
       {"Order ID": "BD2001", "Created On": "2026-12-13 14:00:00", "Created By": "packer3"},
       {"Order ID": "XB2003", "Voucher Date": datetime(2026, 12, 14, 13, 20, 0, 500000), "Created By": None}]


class Clock(datetime):
    """datetime with the clock fixed at NOW."""

    @classmethod
    def now(cls, tz=None):
        return NOW


class Day(date):
    @classmethod
    def today(cls):
        return TODAY


class Result:
    def __init__(self, awb, partner, status, ok, error, events):
        self.awb, self.partner, self.status, self.ok, self.error, self.events = awb, partner, status, ok, error, events

    def summary_row(self):
        return [self.awb, self.partner, self.status, self.status, "", "", ""]

    def event_rows(self):
        return [[self.awb, seq, ts, st, ""] for seq, ts, st in self.events]


def track_results(pairs):
    out = []
    for awb, _ in pairs.select("AWB", "Courier").iter_rows():
        partner, status, ok, error, events = TRACKING.get(awb, ("?", "NOT_FOUND", False, "not found", []))
        out.append(Result(awb, partner, status, ok, error, events))
    return out


class Ajio:
    seller_id = "S1"

    def ticket_list(self, first, last):
        from ultron.workings.portals.ajio import PICKUP_NOT_DONE
        return [{**t, "subCategory": PICKUP_NOT_DONE} for t in TICKETS]

    def ticket_details(self, ids):
        return [d for d in DETAILS if d["ticketId"] in ids]

    def ticket_detail(self, tid):
        return next((d for d in DETAILS if d["ticketId"] == tid), None)


class Erp:
    @classmethod
    def from_env(cls):
        return cls()

    def login(self):
        pass

    def packed(self, portal, first):
        return list(ERP)


def master():
    from ultron.workings.ajio_tat.tat_engine import normalize_master
    import polars as pl
    names = {"inv": "Invoice No", "oid": "Order ID", "awb": "AWB", "c": "Courier", "ot": "Order Time",
             "pt": "Processed Time", "rts": "RTS Time", "ex": "RTS Exact", "pk": "Pickup Time", "item": "OMS Item Status",
             "cs": "Courier Status", "tk": "Pickup Ticket", "lu": "Last Updated"}
    rows = [{names[k]: (str(v) if not isinstance(v, str) else v) for k, v in r.items()} for r in OLD]
    df = pl.DataFrame(rows, schema={c: pl.Utf8 for c in names.values()})
    return normalize_master(df).with_columns(pl.lit(None, dtype=pl.Datetime("us")).alias("Dispatch Deadline"))


def run(keep=None) -> dict:
    """keep(df): called with the run's final master (where the courier scorecard would be made)."""
    import polars as pl
    from ultron.workings.ajio_tat import pipeline, shadow
    from ultron.workings.portals import ajio, erp
    from ultron.workings.ajio_tat.tat_engine import DATA_COLS, dispatch_deadlines

    old = master()
    old = old.with_columns(dispatch_deadlines(old)).select(DATA_COLS)

    def fetch_oms(start, end, skip, extra=()):
        o = pl.DataFrame([r for r in LINES if r["Channel Order ID"] not in skip], schema_overrides={"Qty": pl.Int64})
        hist = pl.DataFrame([dict(zip(["Internal Order ID", "Status", "Timestamp"], h)) for h in HIST])
        hist = hist.with_columns(pl.col("Timestamp").cast(pl.Utf8).str.strip_chars()
                                 .str.to_datetime("%B %d, %Y %I:%M:%S %p", strict=False, time_unit="us").alias("ts"))
        return o, hist, ["9999: order page not read"]

    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        env = {"AJIO_TAT_SHADOW": "1", "AJIO_USERNAME": "seller@example.com", "ERP_USERNAME": "erp", "RUN_MODE": "test"}
        drop = ["TAT_GOOGLE_SHEET_ID", "TAT_DRIVE_FOLDER_ID", "TAT_DRIVE_FILE_ID", "TRACK_DAYS", "TAT_OPEN_RECHECK_CAP",
                "AJIO_PICKUP_DAYS", "TICKET_ONLY_OVER", "TICKET_GRACE_HOURS", "TICKET_CAP", "TICKET_FOLLOWUP_CAP",
                "TICKET_FOLLOWUP_HOURS", "AJIO_CHANNEL_IDS", "OMSGURU_WAREHOUSE_IDS", "AJIO_PICKUP_TICKETS"]
        saved = {k: os.environ.get(k) for k in [*env, *drop]}
        patches = [(pipeline, "datetime", Clock), (pipeline, "date", Day),
                   (pipeline, "time", SimpleNamespace(monotonic=lambda: 0.0, sleep=lambda s: None)),
                   (pipeline, "output_dir", lambda bot: out), (pipeline, "save_master_xlsx", lambda *a, **k: None),
                   (pipeline, "read_master_xlsx", lambda path: (old, datetime(2026, 12, 13, 18, 30))),
                   (pipeline, "fetch_oms", fetch_oms), (pipeline, "track_results", track_results),
                   (pipeline, "ajio_order_report", lambda first, last: pl.DataFrame(AJIO_REPORT)),
                   (pipeline, "clients", SimpleNamespace(ajio=Ajio)), (pipeline, "courier_scorecard", keep or (lambda df, now=None: "")),
                   (pipeline, "dashboard", SimpleNamespace(publish=lambda *a, **k: None)),
                   (shadow.Recorder, "now", lambda self, key: (self.put(key, NOW), NOW)[1]),
                   (ajio, "main_pob", lambda: "POB123"), (erp, "Erp", Erp)]
        undo = [(m, n, getattr(m, n)) for m, n, _ in patches]
        try:
            os.environ.update(env)
            for k in drop:
                os.environ.pop(k, None)
            for m, n, v in patches:
                setattr(m, n, v)
            args = Namespace(days=1, from_date=None, to_date=None, xlsx=False, no_sheet=True, no_drive=True,
                             no_telegram=True, seed_xlsx=None, orders=None, tickets=False, tickets_dry=True, probe=False)
            pipeline.run(args)
            return json.loads((out / "shadow" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            for m, n, v in undo:
                setattr(m, n, v)
            for k, v in saved.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v


# ------------------------------------------------------------------ what the whole run sends besides the bundle

DONE = [  # made-up pickup ticket records: every result the report names
    {"Order ID": "500001", "AWB": "BD5001", "Courier": "BLUEDART", "Pickup Deadline": datetime(2026, 12, 13, 12, 0),
     "Ticket": "TK-1", "Result": "created", "Cancelled": False, "Courier Site": "not picked", "New": "TK-1"},
    {"Order ID": "500002", "AWB": "BD5002", "Courier": "BLUEDART", "Pickup Deadline": datetime(2026, 12, 12, 12, 0),
     "Ticket": "TK-1", "Result": "created", "Cancelled": False, "Courier Site": "not picked", "New": "TK-1"},
    {"Order ID": "500003", "AWB": "XB5003", "Courier": "XPRESSBEES", "Pickup Deadline": datetime(2026, 12, 14, 12, 0),
     "Ticket": "TK-2", "Result": "created", "Cancelled": False, "Courier Site": "not picked", "New": "TK-2"},
    {"Order ID": "500004", "AWB": "DL5004", "Courier": "DELHIVERY", "Pickup Deadline": datetime(2026, 12, 11, 12, 30),
     "Ticket": "TK-0, TK-9", "Result": "followed up", "Cancelled": False, "Courier Site": "not picked"},
    {"Order ID": "500005", "AWB": "SF5005", "Courier": "SHADOWFAX", "Pickup Deadline": datetime(2026, 12, 15, 12, 30),
     "Ticket": "", "Result": "courier: picked", "Cancelled": False, "Courier Site": "picked"},
    {"Order ID": "500006", "AWB": "SF5006", "Courier": "SHADOWFAX", "Pickup Deadline": None,
     "Ticket": "", "Result": "courier: not checked", "Cancelled": False, "Courier Site": "not checked"},
    {"Order ID": "500007", "AWB": "EK5007", "Courier": "Ecom Express", "Pickup Deadline": datetime(2026, 12, 13, 23, 59),
     "Ticket": "", "Result": "error: Ticket create failed: HTTP 500", "Cancelled": False, "Courier Site": "not picked"},
]


def outputs() -> dict:
    """The courier scorecard (the model's take left out, its input kept), the dashboard's numbers, the pickup
    pending message (inline and as the Excel's rows), the pickup ticket report, texts and attachment rows, and the
    AJIO pickup form's lines, on the golden run's master and made-up ticket records; the master workbook too
    (rust/fixtures/golden/ajio_tat_book.json)."""
    import base64
    import io

    import polars as pl
    import xlsxwriter
    from openpyxl import load_workbook

    from ultron.core import llm
    from ultron.workings.ajio_tat import pickup_form, pipeline
    from ultron.workings.ajio_tat.tat_engine import write_excel
    from ultron.workings.core import dashboard, telegram
    from ultron.workings.portals import ajio

    captured: dict = {}

    def keep(df, now=None):
        captured["df"] = df
        return ""

    asked: list[str] = []

    def chat(messages, **kw):
        asked.append(messages[-1]["content"])
        raise RuntimeError("no model in the golden run")

    undo = [(llm, "chat", llm.chat), (pipeline, "datetime", pipeline.datetime),
            (pipeline, "date", pipeline.date), (ajio, "main_pob", ajio.main_pob),
            (xlsxwriter.core, "datetime", xlsxwriter.core.datetime), (pickup_form, "env", pickup_form.env)]
    try:
        run(keep)
        df = captured["df"]
        llm.chat = chat
        pipeline.datetime, pipeline.date = Clock, Day
        ajio.main_pob = lambda: "POB123"
        score = pipeline.courier_scorecard(df, NOW)
        dash = json.loads(json.dumps(pipeline.dashboard_data(df), default=dashboard._default))
        pending = pipeline.pickup_pending_report(df, NOW)
        rows_of = lambda report: [b.rows for b in report if isinstance(b, telegram.Listing)]  # noqa: E731
        live = [d for d in DONE if not d.get("Cancelled")]
        tickets = pipeline.pickup_ticket_report(live)
        recs = [d for d in DONE if d["Courier"] == "BLUEDART"]
        subject, description = pipeline.pickup_ticket_text("BLUEDART", recs, 2, 3)
        name, data = pipeline.pickup_ticket_file("BLUEDART", recs, NOW)
        wb = load_workbook(io.BytesIO(data))
        attachment = [[c.value for c in r] for r in wb["Pickup pending"].iter_rows()]
        pickup_form.env = lambda k, d="": {"AJIO_PICKUP_FORM": ""}.get(k, d)
        forms, _ = pickup_form.send_forms(DONE, NOW, {"Delhivery"})
        xlsxwriter.core.datetime = Clock
        with tempfile.TemporaryDirectory() as tmp:
            book = Path(tmp) / "AJIO_TAT_MASTER.xlsx"
            write_excel(df, book, "OMSGuru 13-Dec to 14-Dec (10 lines read) + courier tracking (9 open AWBs)",
                        datetime(2026, 12, 14, 17, 0, 0))
            spec = {"files": [{"path": book.name, "b64": base64.b64encode(book.read_bytes()).decode("ascii")}]}
    finally:
        for m, n, v in undo:
            setattr(m, n, v)
    enc = lambda rows: [{k: (v.strftime("%Y-%m-%d %H:%M:%S.%f") if isinstance(v, datetime) else v)  # noqa: E731
                         for k, v in r.items()} for r in rows]
    return {"now": NOW.strftime("%Y-%m-%d %H:%M:%S.%f"), "scorecard": score, "scorecard_input": asked,
            "dashboard": dash,
            "pending": {"inline": telegram.render(pending), "excel": telegram.render(pending, inline=False),
                        "rows": [enc(r) for r in rows_of(pending)]},
            "done": enc(DONE),
            "tickets": {"inline": telegram.render(tickets), "rows": [enc(r) for r in rows_of(tickets)]},
            "ticket_text": [subject, description], "followup_text": pipeline.pickup_followup_text(recs),
            "attachment": {"name": name, "cells": attachment},
            "forms": forms, "responses": [{**r, "since": r["since"].strftime("%Y-%m-%d %H:%M:%S.%f")}
                                           for r in pickup_form.responses(DONE, NOW)],
            "book": spec, "rows": pl.DataFrame(df).height}
