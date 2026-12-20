"""Whole Python runs of the morning report and the Flipkart TAT on made-up data, their shadow bundles as the golden
answers (rust/fixtures/golden/morning.json, flipkart_tat.json).

The production `run()` of each bot runs end to end with every outside service replaced by the data below (OMSGuru,
Flipkart FBF, Myntra SJIT, Ekart tracking, Drive, Telegram, the model) and the clock fixed. Nothing goes on the
network. The Rust tests (crates/ultron-sales/tests/parity.rs) rerun the rules on each bundle and must find no difference.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
from argparse import Namespace
from contextlib import contextmanager
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

NOW = datetime(2026, 12, 14, 18, 5, 0)
DAY = date(2026, 12, 13)
BEFORE = date(2026, 12, 6)


@contextmanager
def patched(patches, env):
    """Set module attributes and env vars for one run, then put everything back."""
    undo = [(m, n, getattr(m, n)) for m, n, _ in patches]
    saved = {k: os.environ.get(k) for k in env}
    try:
        for k, v in env.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        for m, n, v in patches:
            setattr(m, n, v)
        yield
    finally:
        for m, n, v in undo:
            setattr(m, n, v)
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def bundle_of(out: Path, bot: str) -> dict:
    return json.loads((out / "shadow" / bot / "bundle.json").read_text(encoding="utf-8"))


# ---- morning ---------------------------------------------------------------------------------------------------

# line -> (units day, units a week before, cancelled day)
BUSY = {
    "Myntra MAIN": (120, 100, 4), "Ajio": (0, 45, 0), "Flipkart": (30, 60, 2), "Amazon": (42, 10, 1),
    "Meesho": (130, 10, 0), "Nykaa": (0, 0, 0), "A very long channel name": (5, 0, 0), "Myntra PPMP": (19, 25, 3),
    "Amazon SC": (5000, 1, 0), "COCOBLU": (7, 7, 7), "(blank)": (3, 2, 0),
}
QUIET = {"Myntra MAIN": (0, 0, 0), "Ajio": (0, 3, 0)}


def morning_case(counts: dict, fbf, sjit, day: date = DAY, note: str = "") -> dict:
    from ultron.workings.core import rust_shadow
    from ultron.workings.morning import pipeline

    def oms_counts(days):
        gross = {n: {BEFORE: b, DAY: d} for n, (d, b, _) in counts.items()}
        canc = {n: {BEFORE: 0, DAY: c} for n, (_, _, c) in counts.items()}
        return gross, canc

    def fbf_source(days):
        if isinstance(fbf, Exception):
            raise fbf
        return {BEFORE: fbf[1], DAY: fbf[0]}, {BEFORE: 0, DAY: fbf[2]}

    def sjit_source(days, notes, alerts, ask=True):
        if isinstance(sjit, Exception):
            raise sjit
        units, cancel, covered, extra = sjit
        alerts.extend(extra)
        return {BEFORE: units[1], DAY: units[0]}, {BEFORE: 0, DAY: cancel}, covered

    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        patches = [(pipeline, "oms_counts", oms_counts), (pipeline, "fbf_source", fbf_source),
                   (pipeline, "sjit_source", sjit_source), (pipeline, "comment", lambda text: note),
                   (rust_shadow, "output_dir", lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot)]
        env = {"RUST_SHADOW": "1", "DROP_MIN_UNITS": None, "DROP_PCT": None}
        with patched(patches, env):
            args = Namespace(day=day.isoformat(), no_comment=not note, no_telegram=True)
            pipeline.run(args)
        return bundle_of(out, "morning")


def morning() -> dict:
    """A busy day (every kind of line and alert), a quiet one (a zero total), a run with the sources failing."""
    return {
        "busy": morning_case(BUSY, (12, 4, 1), ((40, 80), 5, [DAY, BEFORE], ["SJIT report <late> & short"]),
                             note="**Myntra** up; check <Ajio>."),
        "quiet": morning_case(QUIET, (0, 0, 0), ((0, 0), 0, [DAY], [])),
        "failing": morning_case(BUSY, RuntimeError("Seller Hub said <no> & " + "x" * 80),
                                ValueError("report missing")),
    }


# ---- morning: the sources as read (the whole Rust run, crates/ultron-cli/src/run_morning.rs) -------------------

# OMSGuru order list lines: (day, channel id, units, status); the channel names as the order list names them
RUN_LINES = [
    (DAY, "11", 40, "Shipped"), (BEFORE, "11", 30, "Delivered"), (DAY, "12", 5, "Cancelled Before Shipping"),
    (DAY, "11", 2, " cancelled "), (BEFORE, "13", 9, "Removed before shipping"), (DAY, "", 3, "Open"),
    (DAY, "99", 4, "Open"), (BEFORE, "14", 25, "Shipped"), (DAY, "15", 6, "Open"), (BEFORE, "15", 20, "Shipped"),
    (DAY, "16", 1, "RTO"), (BEFORE, "17", 11, "Shipped"), (DAY, "12", 7, "Packed"), (BEFORE, "18", 2, "CANCELLED"),
]
RUN_NAMES = {"11": "BINDAL EXPORTS LIMITED - MYNTRA", "12": "BINDAL EXPORTS LIMITED - Ajio Api", "13": "Ajio",
             "14": "BINDAL EXPORTS LIMITED - Flipkart", "15": "Meesho", "16": "FBF", "17": "BINDAL EXIM - Nykaa Fashion",
             "18": "SJIT"}
SJIT_HEAD = "Order Line Id,Created On,PO_TYPE,Order Status,Cancelled On,Packed On"
SJIT_PORTAL = "\n".join([SJIT_HEAD,
                         "L1,2026-12-13 10:00:00,SJIT,C,,2026-12-14 07:30:00",
                         "L2,2026-12-13 11:00:00,FBM,F,2026-12-13 12:00:00,",
                         "L3,2026-12-06 09:00:00,SJIT,F,,",
                         "L4,2026-12-06 09:30:00,PPMP,C,,",
                         "L5,2026-12-13 23:00:00,sjit,C,,"]) + "\n"
SJIT_DROPPED = "\n".join(["order line id,created on,po_type,order status,cancelled on",
                          "L1,2026-12-13 10:00:00,SJIT,F,2026-12-13 10:30:00",
                          "L6,2026-12-06 08:00:00,SJIT,C,",
                          "L7,2026-12-12 08:00:00,SJIT,C,"]) + "\n"


def morning_run_case(fbf, portal, dropped, warn: str = "") -> dict:
    """A whole morning run with only the outside services faked: OMSGuru's order list lines (the real oms_counts and
    units_by_channel count them), Flipkart's FBF units, the partner portal's reports and the SJIT Drive folder (the real
    sjit_source and sjit.parse read them). The inputs go with the bundle."""
    from ultron.portals import omsguru_orders as oo
    from ultron.workings.core import clients, rust_shadow
    from ultron.workings.morning import pipeline
    from ultron.workings.portals import myntra as mp
    from ultron.workings.sale import pipeline as sale
    from ultron.workings.sale import sjit
    from ultron.core import config as core_config

    def order_lines(client, days, max_pages=80):
        return [{"day": d, "channel": c, "qty": q, "status": s} for d, c, q, s in RUN_LINES if d in days], RUN_NAMES

    def fbf_source(days):
        if isinstance(fbf, Exception):
            raise fbf
        return Counter({BEFORE: fbf[1], DAY: fbf[0]}), Counter({DAY: fbf[2]})

    class Portal:
        def reports(self, days, extra_from=None, wait_minutes=20, poll_seconds=30, ask=True):
            assert not ask and extra_from == DAY - timedelta(days=29)
            if isinstance(portal, Exception):
                raise portal
            return [(name, text.encode("utf-8")) for name, text in portal[0]], set(portal[1])

        def cookies(self):
            return [{"name": "at", "value": "x"}]

    def myntra_portal(alerts):
        if warn:
            alerts.append(warn)
        return Portal()

    def files_from_drive(folder_id, limit=10):
        if isinstance(dropped, Exception):
            raise dropped
        return [(name, text.encode("utf-8")) for name, text in dropped]

    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        out_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot  # noqa: E731
        patches = [(oo, "order_lines", order_lines), (clients, "omsguru", lambda: None),
                   (pipeline, "fbf_source", fbf_source), (sale, "myntra_portal", myntra_portal),
                   (sale, "output_dir", out_dir), (mp, "save_to_worker", lambda env, cookies, account="MAIN": True),
                   (sjit, "files_from_drive", files_from_drive), (pipeline, "comment", lambda text: ""),
                   (rust_shadow, "output_dir", out_dir)]
        env = {"RUST_SHADOW": "1", "DROP_MIN_UNITS": None, "DROP_PCT": None, "SJIT_DRIVE_FOLDER_ID": "folder",
               "SJIT_FETCH_DAYS": None, "SJIT_WAIT_MINUTES": None}
        with patched(patches, env):
            pipeline.run(Namespace(day=DAY.isoformat(), no_comment=True, no_telegram=True))
        bundle = bundle_of(out, "morning")
    cfg = core_config.get()
    err = lambda e: {"error": str(e)} if isinstance(e, Exception) else None  # noqa: E731
    bundle["in"] = {
        "today": date.today().isoformat(),
        "lines": [[d.isoformat(), c, q, s] for d, c, q, s in RUN_LINES], "names": RUN_NAMES,
        "channels": {"strip_prefix": list(cfg.channel_prefixes), "names": [[k, v] for k, v in cfg.channel_names.items()]},
        "fbf": err(fbf) or [fbf[0], fbf[1], fbf[2]],
        "portal": err(portal) or {"files": portal[0], "fetched": [d.isoformat() for d in portal[1]]},
        "portal_session_expired": isinstance(portal, mp.SessionExpired),
        "dropped": err(dropped) or dropped, "warn": warn,
    }
    return bundle


def morning_run() -> dict:
    """Busy (every source read, the dropped report older than the portal's), SJIT short of a day, every source failing."""
    files = [("Seller_Orders_Report_1.csv", SJIT_PORTAL)]
    return {
        "busy": morning_run_case((12, 4, 1), (files, [DAY, BEFORE]), [("dropped.csv", SJIT_DROPPED)],
                                 warn="Myntra portal session expires 15 Dec 10:00 (in 1 day(s))"),
        "short": morning_run_case((0, 0, 0), ([("Seller_Orders_Report_2.csv", SJIT_HEAD + "\nL8,2026-12-13 05:00:00,SJIT,C,,\n")],
                                              [DAY]), []),
        "failing": morning_run_case(RuntimeError("Seller Hub said <no> & " + "x" * 80),
                                    RuntimeError("portal down: HTTP 502 " + "y" * 90), RuntimeError("Drive <gone>")),
        "expired": morning_run_case((1, 0, 0), _expired(), [("dropped.csv", SJIT_DROPPED)]),
    }


def _expired():
    from ultron.workings.portals import myntra as mp
    return mp.SessionExpired("portal answered HTTP 401: logged out")


# ---- Flipkart TAT ----------------------------------------------------------------------------------------------

OLD = [
    # complete: picked on time, delivered (not read again)
    dict(inv="FK-1001", oid="OD1001", awb="FMPC1001", c="Ekart", ot="2026-12-05 09:30:00", pt="2026-12-05 11:00:00",
         rts="2026-12-05 15:00:00", ex=True, pk="2026-12-05 15:30:00", item="Shipped", cs="DELIVERED", lu="2026-12-06",
         dl="2026-12-05 16:00:00"),
    # open pickup from before the window: tracked again
    dict(inv="FK-1002", oid="OD1002", awb="FMPC1002", c="Ekart", ot="2026-12-10 14:00:00", pt="2026-12-10 16:00:00",
         rts="2026-12-11 10:00:00", ex=True, item="Ready to ship", cs="PENDING", lu="2026-12-13",
         dl="2026-12-11 16:00:00"),
    # no invoice yet: replaced by FK-1005 from OMSGuru
    dict(inv="PENDING-OD1005", oid="OD1005", ot="2026-12-13 11:00:00", item="Pending", lu="2026-12-13"),
    # kept: not in this run's input
    dict(inv="FK-1006", oid="OD1006", awb="FMPC1006", c="Ekart", ot="2026-12-07 09:00:00", pt="2026-12-07 10:00:00",
         rts="2026-12-07 11:00:00", ex=True, pk="2026-12-08 09:00:00", item="Delivered", cs="DELIVERED",
         lu="2026-12-08", dl="2026-12-07 16:00:00"),
]

COLS = ["Input Identifier", "Internal Order ID", "Channel Order ID", "Sub-Order Internal ID", "SKU Code", "Qty",
        "Item Status", "Order Date", "Invoice Date", "SLA Date", "Pack Log", "Dispatch Log", "AWB / Shipment Tracker",
        "Shipping Company", "Warehouse", "Payment Mode", "Channel"]


def line(inv, internal, oid, item, od, inv_date="", sla="", dlog="", awb="", courier="Ekart", sku="SKU-1"):
    return dict(zip(COLS, [inv, internal, oid, internal + "-1", sku, 1, item, od, inv_date, sla, "", dlog, awb, courier,
                           "Main", "Prepaid", "Flipkart"]))


LINES = [
    line("FK-2001", "8001", "OD2001", "Shipped", "December 13, 2026 09:15:00 AM", "December 13, 2026 11:20:00 AM",
         "December 13, 2026 04:00:00 PM", "2026-12-13 15:00:05 by store", "FMPC2001 (Ekart)"),
    line("FK-2001", "8001", "OD2001", "Ready to ship", "December 13, 2026 09:15:00 AM", "December 13, 2026 11:20:00 AM",
         "December 14, 2026 04:00:00 PM", "2026-12-13 15:00:05 by store", "FMPC2001 (Ekart)", sku="SKU-2"),
    line("FK-2002", "8002", "OD2002", "Shipped", "December 13, 2026 02:45:00 PM", "December 13, 2026 06:00:00 PM",
         "December 14, 2026 04:00:00 PM", "", "FMPC2002"),
    line("FK-2003", "8003", "OD2003", "Ready to ship", "December 14, 2026 08:30:00 AM", "December 14, 2026 01:15:00 PM",
         "", "", "FMPC2003"),
    line("FK-2004", "8004", "OD2004", "Pending", "December 14, 2026 11:40:00 AM", "", "December 15, 2026 04:00:00 PM"),
    line("FK-1005", "8005", "OD1005", "Ready to ship", "December 13, 2026 11:00:00 AM", "December 14, 2026 10:00:00 AM",
         "December 14, 2026 04:00:00 PM", "2026-12-14", "FMPC1005"),
    line("FK-2006", "8006", "OD2006", "Cancelled", "December 13, 2026 10:05:00 AM", "December 13, 2026 01:00:00 PM",
         "not a time", "", "FMPC2006"),
    line("FK-1002", "8102", "OD1002", "Ready to ship", "December 10, 2026 02:00:00 PM", "December 10, 2026 04:00:00 PM",
         "December 11, 2026 04:00:00 PM", "", "FMPC1002"),
]

HIST = [("8001", "Processing", "December 13, 2026 11:00:00 AM"), ("8001", "Ready to ship", "December 13, 2026 03:30:00 PM"),
        ("8003", "Ready to ship", "December 14, 2026 01:30:00 PM"), ("8102", "Ready to ship", "December 11, 2026 10:00:00 AM"),
        ("8005", "Processing", "not a time")]

# AWB -> (partner, status, ok, error, [(seq, timestamp, status)])
TRACKING = {
    "FMPC2001": ("Ekart", "IN_TRANSIT", True, "", [(1, "2026-12-13 15:10:00", "Shipment Created"),
                                                    (2, "2026-12-13 15:50:00", "Dispatched to Motavarachahub")]),
    "FMPC2002": ("Ekart", "IN_TRANSIT", True, "", [(1, "2026-12-13T19:00:00", "Shipment Created"),
                                                   (2, "2026-12-14 17:00:00", "Dispatched to Surat hub")]),
    "FMPC2003": ("Ekart", "PENDING", True, "", [(1, "2026-12-14 15:00:00", "Shipment Created")]),
    "FMPC1002": ("Ekart", "PENDING", True, "", [(1, "2026-12-11 11:00:00", "Shipment Created"), (2, "bad time", "Pending")]),
    "FMPC1005": ("Ekart", "UNKNOWN", False, "timeout", []),
}


def flipkart_tat() -> dict:
    import polars as pl
    import golden_ajio_tat as g
    from ultron.workings.ajio_tat.tat_engine import normalize_master
    from ultron.workings.core import rust_shadow
    from ultron.workings.flipkart_tat import pipeline

    names = {"inv": "Invoice No", "oid": "Order ID", "awb": "AWB", "c": "Courier", "ot": "Order Time",
             "pt": "Processed Time", "rts": "RTS Time", "ex": "RTS Exact", "pk": "Pickup Time", "item": "OMS Item Status",
             "cs": "Courier Status", "lu": "Last Updated"}
    rows = [{names[k]: (str(v) if not isinstance(v, str) else v) for k, v in r.items() if k in names} for r in OLD]
    old = normalize_master(pl.DataFrame(rows, schema={c: pl.Utf8 for c in names.values()}))
    deadline = [datetime.fromisoformat(r["dl"]) if "dl" in r else None for r in OLD]
    old = old.with_columns(pl.Series("Dispatch Deadline", deadline, dtype=pl.Datetime("us")))

    def fetch_oms(start, end, skip):
        o = pl.DataFrame([r for r in LINES if r["Channel Order ID"] not in skip], schema_overrides={"Qty": pl.Int64})
        hist = pl.DataFrame([dict(zip(["Internal Order ID", "Status", "Timestamp"], h)) for h in HIST])
        hist = hist.with_columns(pl.col("Timestamp").cast(pl.Utf8).str.strip_chars()
                                 .str.to_datetime("%B %d, %Y %I:%M:%S %p", strict=False, time_unit="us").alias("ts"))
        return o, hist, ["8999: order page not read"]

    def track_results(pairs):
        out = []
        for awb, _ in pairs.select("AWB", "Courier").iter_rows():
            partner, status, ok, error, events = TRACKING.get(awb, ("?", "NOT_FOUND", False, "not found", []))
            out.append(g.Result(awb, partner, status, ok, error, events))
        return out

    from ultron.workings.ajio_tat import pipeline as ajio
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        patches = [(pipeline, "datetime", g.Clock), (pipeline, "output_dir", lambda bot: out),
                   (pipeline, "read_master_xlsx", lambda path: (old, datetime(2026, 12, 13, 18, 30))),
                   (pipeline, "save_master_xlsx", lambda *a, **k: None), (pipeline, "fetch_oms", fetch_oms),
                   (ajio, "track_results", track_results), (ajio, "datetime", g.Clock),
                   (rust_shadow.Recorder, "now", lambda self, key: (self.put(key, NOW), NOW)[1]),
                   (rust_shadow, "output_dir", lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot)]
        env = {"RUST_SHADOW": "1", "TRACK_DAYS": None, "RUN_MODE": "test", "AJIO_TAT_SHADOW": None}
        with patched(patches, env):
            args = Namespace(days=4, from_date=None, to_date=None, no_drive=True, no_telegram=True)
            pipeline.run(args)
        return bundle_of(out, "flipkart-tat")
