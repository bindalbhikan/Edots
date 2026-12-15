"""Shadow bundles of the production Python rules on made-up inputs, as the golden answers of the Rust shadow ports
(rust/fixtures/golden/shadow/<bot>.json; rust/docs/shadows.md).

    python rust/tools/golden_shadow.py          (from the repo root; also run by rust/tools/golden.py)

Each case calls the same Python functions the bot's run calls, on made-up data, and records them with the same
`record` step the run uses (ultron.workings.core.rust_shadow). The Rust test (crates/ultron-workings/tests/
shadow_parity.rs) runs `ultron shadow <bot>`'s comparison on each bundle and must find no difference. Nothing goes on
the network.
"""
from __future__ import annotations

import csv
import io
import json
import os
import sys
import tempfile
from argparse import Namespace
from collections import Counter
from datetime import date, datetime
from pathlib import Path

os.environ.setdefault("ULTRON_OUTPUT", tempfile.mkdtemp(prefix="golden_shadow_"))
os.environ["RUST_SHADOW"] = "1"

RUST = Path(__file__).resolve().parents[1]
OUT = RUST / "fixtures" / "golden" / "shadow"


def save(rec, name: str) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.json").write_text(json.dumps(rec.data, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                                      encoding="utf-8")


def stock() -> None:
    """Stock-out alert: cancelled lines, a SKU not in the inventory, negative stock, sizes in their order, a style with
    no size, a tie on pace, a cover of 3 days."""
    from ultron.workings.core import rust_shadow
    from ultron.workings.stock import pipeline as p
    today, days, min_sold, cover = date(2026, 12, 14), 14, 7, 3.0
    stock_ = Counter({"KURTA-AB-1-L": 0, "KURTA-AB-1-M": 4, "KURTA-AB-1-XL": 1, "KURTA-AB-1-S": 30, "DRESS-RED": 2,
                      "COORD-AE-1-N10-34": -2, "COORD-AE-1-N10-36": 3, "SET-9-FS": 5, "SLOW-1-M": 0, "TOP-7-XXL": 1})
    lines = [
        {"status": "Shipped", "skus": [("KURTA-AB-1-L", 20), ("KURTA-AB-1-M", 14)]},
        {"status": "Delivered", "skus": [("KURTA-AB-1-XL", 9), ("DRESS-RED", 14), ("COORD-AE-1-N10-34", 7)]},
        {"status": " cancelled ", "skus": [("KURTA-AB-1-S", 50)]},
        {"status": "Cancelled Before Shipping", "skus": [("SLOW-1-M", 40)]},
        {"status": "Ready to ship", "skus": [("COORD-AE-1-N10-36", 7), ("SET-9-FS", 28), ("COMBO-X", 30)]},
        {"status": "Pending", "skus": [("SLOW-1-M", 3), ("TOP-7-XXL", 14), ("KURTA-AB-1-S", 3)]},
        {"status": "Removed before shipping", "skus": [("DRESS-RED", 100)]},
    ]
    sold = p.sold_of(lines)
    risk = p.at_risk(sold, stock_, days, min_sold, cover)
    report = p.message(risk, days, cover, today) if risk else []
    p.record(rust_shadow.start("stock"), today, days, min_sold, cover, stock_, lines, sold, risk, report)
    save(rust_shadow.rec(), "stock")
    # many SKUs: the report does not fit one message, the list goes to the Excel
    big = Counter({f"STYLE-{i:03d}-{s}": i % 3 for i in range(140) for s in ("S", "M", "L")})
    big_lines = [{"status": "Shipped", "skus": [(sku, 7 + (i % 5)) for i, sku in enumerate(big)]}]
    sold = p.sold_of(big_lines)
    risk = p.at_risk(sold, big, days, min_sold, cover)
    report = p.message(risk, days, cover, today)
    p.record(rust_shadow.start("stock"), today, days, min_sold, cover, big, big_lines, sold, risk, report)
    save(rust_shadow.rec(), "stock_big")


class FakeFolder:
    """A Drive folder in memory: name -> local file; put() keeps the file's bytes."""

    def __init__(self, files: dict[str, Path] | None = None):
        self.files = dict(files or {})

    def children(self) -> dict:
        return {n: {"id": n, "mimeType": "x"} for n in self.files}

    def download(self, name: str, dest: Path):
        if name not in self.files:
            return None
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(self.files[name].read_bytes())
        return dest

    def put(self, path: Path, mime: str = "") -> str:
        keep = Path(tempfile.mkdtemp(prefix="put_")) / path.name
        keep.write_bytes(path.read_bytes())
        self.files[path.name] = keep
        return path.name


def xlsx(rows: list[list], name: str = "x.xlsx") -> Path:
    from ultron.workings.core.xlsx import write_sheets
    return write_sheets(Path(tempfile.mkdtemp(prefix="in_")) / name, [("Sheet1", rows[0], rows[1:])])


def fixed_today(module, day: date) -> None:
    class Day(date):
        @classmethod
        def today(cls):
            return day
    module.date = Day


def stock_update_case(name: str, list_rows: list[list], last_rows: list[list] | None, rack: dict[str, int],
                      dry: bool = False, refuse: set[str] = frozenset(), sold_now: dict[str, int] | None = None) -> None:
    """One stock-update run: OMSGuru's rack in memory (REMOVE takes pieces out at once; ADD makes a putaway that the run
    completes); `refuse` = SKUs the ADD import leaves out; `sold_now` = pieces sold between the plan and the removal."""
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.stock_update import oms
    from ultron.workings.stock_update import pipeline as p
    today = date(2026, 12, 14)
    fixed_today(p, today)
    os.environ["STOCK_UPDATE_WAREHOUSE"] = "21"
    root = FakeFolder({p.LIST: xlsx(list_rows, p.LIST)})
    last = FakeFolder({p.ADDED: xlsx(last_rows, p.ADDED)}) if last_rows else None
    day = FakeFolder()
    p.agent_folder = lambda *names, create=False: root if len(names) == 1 else (day if (create or day.files) else None)
    p.stock_days = lambda r, t: [(date(2026, 12, 13), last)] if last else []
    p.time.sleep = lambda s: None
    state = {"rack": dict(rack), "putaways": [], "sold": dict(sold_now or {})}

    def rack_stock(client, r):
        for sku, n in state.pop("sold", {}).items():
            state["rack"][sku] = state["rack"].get(sku, 0) - n
        return {k: v for k, v in state["rack"].items() if v}

    def run_import(client, name, data, wait_minutes=10):
        rows = list(csv.DictReader(io.StringIO(data.decode())))
        errors = {}
        if rows and rows[0]["InventoryAction"] == "ADD":
            lines = {}
            for r in rows:
                if r["Item SkuCode"] in refuse:
                    errors[r["Item SkuCode"]] = "SKU not found in the catalogue"
                else:
                    lines[(r["RackSpace"].upper(), r["Item SkuCode"])] = int(r["Qty"])
            state["putaways"].append([oms.Putaway("900", f"{today:%Y-%m-%d}-bulk_inventory", "Pending"), lines])
        else:
            for r in rows:
                state["rack"][r["Item SkuCode"]] = state["rack"].get(r["Item SkuCode"], 0) - int(r["Qty"])
        return "Import File Update InStock Qty done", errors

    def complete(client, pid):
        for pa, lines in state["putaways"]:
            if pa.id == pid:
                pa.status = "Completed"
                for (_, sku), n in lines.items():
                    state["rack"][sku] = state["rack"].get(sku, 0) + n

    oms.rack_stock, oms.run_import, oms.complete_putaway = rack_stock, run_import, complete
    oms.putaways = lambda client: [pa for pa, _ in state["putaways"]]
    oms.putaway_lines = lambda client, pid: next(lines for pa, lines in state["putaways"] if pa.id == pid)

    class Client:
        def set_warehouse(self, w):
            pass

    p.clients.omsguru = lambda: Client()
    telegram.send = lambda text: True
    try:
        p.run(Namespace(dry_run=dry, no_telegram=True))
    except ValueError:
        pass                    # a list the run refuses: the bundle holds the error
    save(rust_shadow.rec(), name)


def stock_update() -> None:
    head = ["SKU", "QTY"]
    stock_update_case("stock_update", [head, ["dress-a-s", 5], ["DRESS-A-M", 3.0], ["TOP-B-L", "4"], ["NEW-C-XL", 2],
                                       ["", None], ["ZERO-D", 0]],
                      [head, ["DRESS-A-S", 4], ["DRESS-A-M", 3], ["OLD-E-L", 6], ["GONE-F", 2]],
                      {"DRESS-A-S": 3, "DRESS-A-M": 5, "OLD-E-L": 6, "HAND-G": 9}, refuse={"NEW-C-XL"},
                      sold_now={"OLD-E-L": 1})
    stock_update_case("stock_update_first", [head, ["DRESS-A-S", 5], ["TOP-B-L", 1]], None, {"TOP-B-L": 4})
    stock_update_case("stock_update_dry", [head, ["DRESS-A-S", 5], ["TOP-B-L", 4]], [head, ["DRESS-A-S", 2]],
                      {"DRESS-A-S": 1, "TOP-B-L": 1}, dry=True)
    stock_update_case("stock_update_bad_list", [head, ["DRESS-A-S", 2.5], ["DRESS-A-S", 1], ["TOP-B-L", "x"],
                                                [None, 3], ["TOP-B-L", -1], ["it's", "nan"], ["TOP-B-L", 2]],
                      None, {})


def ready_stock_case(name: str, sheets: list | None, lines: list[dict]) -> None:
    """One ready stock orders run: the master, ORDER SHEET.xlsx as `sheets` ([(name, head, rows)], None: no file
    yet) and OMSGuru's order lines; Drive, OMSGuru and Telegram faked, nothing uploaded or sent."""
    from ultron.workings.core import rust_shadow
    from ultron.workings.core.xlsx import write_sheets
    from ultron.workings.ready_stock_orders import pipeline as p
    fixed_today(p, date(2026, 12, 14))
    master = xlsx([["SKU", "PARTY NAME"], ["DRESS-YC-B40", "Party A"], ["top-zz-1", None], ["KURTA-Q9", "Party B"],
                   [None, "no sku"]], p.MASTER)
    files = {p.MASTER: master}
    if sheets is not None:
        files[p.ORDERS] = write_sheets(Path(tempfile.mkdtemp(prefix="in_")) / p.ORDERS, sheets,
                                       datetime_format="dd-mm-yyyy hh:mm AM/PM")
    root = FakeFolder(files)
    p.agent_folder = lambda *names, create=False: root
    p.order_lines_range = lambda client, first, last, ids: lines
    p.channel_names = lambda client: {"11": "MYNTRA PPMP", "12": "AJIO", "13": "FLIPKART"}
    p.clients.omsguru = lambda: object()
    p.run(Namespace(since="", no_upload=True, no_telegram=True))
    save(rust_shadow.rec(), name)


def line(order: str, when: str, channel: str, status: str, skus: list, packed: str | None = None) -> dict:
    t = datetime.strptime(when, "%Y-%m-%d %H:%M")
    return {"day": t.date(), "ordered": t, "channel": channel, "order": order, "status": status, "awb": "", "skus": skus,
            "packed": datetime.strptime(packed, "%Y-%m-%d %H:%M") if packed else None}


def ready_stock() -> None:
    head = ["DATE", "PACKLOG DATE", "PORTAL", "ORDER ID", "SKU", "QTY", "STATUS", "REMARK"]
    old_head = ["DATE", "PORTAL", "ORDER ID", "SKU", "QTY", "STATUS", "REMARK"]     # before PACKLOG DATE
    sheets = [
        ("NOV-26", old_head, [[date(2026, 11, 30), "AJIO", "FL1001", "DRESS-YC-B40-M", 1, "Delivered", "ok"]]),
        ("DEC-26", head, [
            [datetime(2026, 12, 3, 9, 15), "", "MYNTRA PPMP", "A-77", "DRESS-YC-B40-L", 2, "Pending", "call party"],
            ["05-12-2026 10:30 AM", None, "AJIO", 12345, "KURTA-Q9-XL", 1.0, "", None],
            [datetime(2026, 12, 3, 9, 15), "", "MYNTRA PPMP", "a-77 ", "dress-yc-b40-l", 9, "twice", "dropped"],
            ["?", "", "FLIPKART", "Z-1", "TOP-ZZ-1", 1, "Packed", "no date"],
            [datetime(2026, 12, 2, 8, 0), "", "AJIO", "B-2", "OTHER-SKU", 1, "Shipped", "not ours now"],
        ]),
    ]
    lines = [
        line("A-77", "2026-12-03 09:15", "11", "Packed", [("DRESS-YC-B40-L", 2)], packed="2026-12-04 11:20"),
        line("12345", "2026-12-05 10:30", "12", "Shipped", [("KURTA-Q9-XL", 1)]),
        line("FL1001", "2026-11-30 18:00", "12", "Delivered", [("DRESS-YC-B40-M", 1)]),
        line("N-1", "2026-12-12 14:05", "13", "New", [("DRESS-YC-B40-S", 1), ("SHIRT-X-M", 3)]),
        line("N-1", "2026-12-12 14:05", "13", "Cancelled", [("DRESS-YC-B40-S", 2)]),
        line("N-1", "2026-12-12 14:05", "13", "New", [("DRESS-YC-B40-S", 1)]),
        line("N-2", "2026-12-13 23:59", "99", "Pending", [("TOP-ZZ-1", 4), ("KURTA-Q9-S", 1)]),
        line("", "2026-12-13 10:00", "11", "New", [("KURTA-Q9-M", 1)]),
        line("N-3", "2026-12-14 07:00", "11", "", [("KURTA-Q9", 2)]),
        line("N-0", "2026-12-12 14:05", "11", "New", [("KURTA-Q9-M", 1)]),
    ]
    ready_stock_case("ready_stock", sheets, lines)
    many = [line(f"M-{i:03d}", f"2026-12-{1 + i % 13:02d} {i % 24:02d}:{i % 60:02d}", str(11 + i % 3),
                 ["New", "Packed", "Shipped"][i % 3], [(f"KURTA-Q9-{i % 12}", 1 + i % 4)]) for i in range(60)]
    ready_stock_case("ready_stock_first", None, many)


def erp_case(name: str, grn: list[dict], dispatch: list[dict], prev: list[list] | None, answers: dict,
             limit: int = 0, test: bool = False) -> None:
    """One ERP to OMSGuru returns run: the ERP's GRN and dispatch rows, the last sheet (rows of COLUMNS), and each
    AWB's answer (an outcome and its fields; "raise": the try fails). One worker, so the tries go in order."""
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.erp_oms_return import pipeline as p
    from ultron.workings.erp_oms_return.accept import Result
    fixed_today(p, date(2026, 12, 14))
    os.environ["ERP_OMS_WORKERS"] = "1"
    files = {}
    if prev is not None:
        files[p.FILE] = write_sheets_at(p.FILE, [(p.SHEET, p.COLUMNS, prev)])
    root = FakeFolder(files)
    p.agent_folder = lambda *names, create=False: root

    class Erp:
        @classmethod
        def from_env(cls):
            return cls()

        def login(self):
            pass

        def grn(self):
            return grn

        def dispatch(self):
            return dispatch

    class Client:
        def warehouses(self):
            return [("21", "MAIN")]

        def set_warehouse(self, w):
            pass

    def accept(client, awb, skus, note, warehouses, dry_run, kind):
        a = answers.get(awb, {"outcome": "Would accept" if dry_run else "Accepted"})
        if a == "raise":
            raise RuntimeError("portal down")
        return Result(awb=awb, skus=skus, **a)

    p.Erp, p.accept = Erp, accept
    p.clients.omsguru = lambda: Client()
    telegram.send = lambda text: True
    p.run(Namespace(dry_run=False, no_upload=test, limit=limit, no_telegram=True))
    save(rust_shadow.rec(), name)


def write_sheets_at(name: str, sheets: list) -> Path:
    from ultron.workings.core.xlsx import write_sheets
    return write_sheets(Path(tempfile.mkdtemp(prefix="in_")) / name, sheets)


def erp() -> None:
    def g(when, no, portal, awb, sku, qty, stock="GOOD", item="", remark="", bar="890"):
        return {"Voucher Date": when, "Voucher No.": no, "Stock Type": stock, "Barcode": bar, "SKU Code": sku,
                "Order Portal Name": portal, "Order Tracking Id": awb, "Order Item Id": item, "Trans. Remarks": remark,
                "Qty (Pcs.)": qty}
    d1, d2, d3 = datetime(2026, 11, 28, 15, 0), datetime(2026, 12, 2, 11, 30), datetime(2026, 12, 9, 18, 45)
    grn = [
        g(d2, "GRN/12", "MYNTRA", "awb1 ", "dress-a-m", "1", item="I-1", remark=" fine "),
        g(d2, "GRN/12", "MYNTRA", "AWB1", "DRESS-A-L", 2, item="-"),
        g(d1, "GRN/07", "AJIO", "AWB2", "TOP-B-S", "1.0", stock=" DAMAGE "),
        g(d3, "GRN/20", None, "AWB3", "KURTA-C-XL", "3"),
        g(d3, "GRN/20", "FLIPKART", "AWB4", "KURTA-C-L", " 2 ", bar=None),
        g(d3, "GRN/21", "FLIPKART", "AWB5", "SET-D-M", 1),
        g(d3, "GRN/21", "FLIPKART", "AWB5", "SET-D-L", 1),
        g(d3, "GRN/21", "FLIPKART", "AWB5", "SET-D-M", 1),
        g(d2, "GRN/13", "AJIO", "AWB6", "TOP-B-M", "1"),
        g(d2, "GRN/13", "AJIO", "AWB7", "TOP-B-L", "1", stock=None),
        g(d1, "GRN/07", "AJIO", "AWB8", "TOP-B-XL", "4"),
        g(d1, "GRN/07", "MYNTRA", "OLD9", "DRESS-A-S", "1"),
        g(d1, "GRN/07", "MYNTRA", "OLD9", "DRESS-A-XS", "1"),
        g(d3, "GRN/22", "MYNTRA", "nan", "DRESS-A-S", "1"),
        g(d3, "GRN/22", "MYNTRA", "-", "DRESS-A-S", "2"),
        g(None, "GRN/23", "AJIO", "AWB10", "TOP-B-S", "1"),
        g(d3, None, "AJIO", "AWB11", "TOP-B-S", "0"),
        g(d3, "GRN/24", "AJIO", "AWB12", "nan", "1"),
        g(d3, "GRN/24", "AJIO", "AWB13", "TOP-B-S", "x"),
        g(d3, "GRN/24", "  ", "AWB14", "TOP-B-S", None, remark="nan"),
    ]
    dispatch = [{"Order ID": " awb1", "Voucher Date": datetime(2026, 11, 20, 9, 0)},
                {"Order ID": "AWB1", "Voucher Date": datetime(2026, 11, 18, 9, 0)},
                {"Order ID": "AWB2", "Voucher Date": None}, {"Order ID": None, "Voucher Date": d1},
                {"Order ID": "AWB5", "Voucher Date": datetime(2026, 11, 25, 10, 0)}]
    blank_row = ["" for _ in range(19)]

    def row(**kw):
        from ultron.workings.erp_oms_return.pipeline import COLUMNS
        r = list(blank_row)
        for k, v in kw.items():
            r[COLUMNS.index(k.replace("_", " "))] = v
        return r
    prev = [row(FWD_AWB="OLD9", SKU="DRESS-A-S", GRN_VOUCHER="GRN/07", ACTION="Accepted", ORDER_ID="O-9",
                OMS_CHANNEL="Myntra", NOTE_IN_OMS="Return accepted in ERP 28-11-2026"),
            row(FWD_AWB="old9", SKU="dress-a-xs", GRN_VOUCHER="GRN/07", ACTION="OMS shows cancelled: check",
                ORDER_ID="O-9b"),
            row(FWD_AWB="AWB8", SKU="TOP-B-XL", GRN_VOUCHER="GRN/07", ACTION="ERP qty above sent: check",
                OMS_STATUS="Delivered"),
            row(FWD_AWB="", SKU="X", ACTION="Accepted")]
    fields = {"order_no": "ORD", "order_date": "01-12-2026", "channel": "Myntra PPMP", "return_awb": "RT9",
              "status": "Return Received"}
    answers = {"AWB1": {"outcome": "Accepted", "note": True, **fields},
               "AWB2": {"outcome": "SKU not on the form", "order_no": "ORD2"},
               "AWB3": {"outcome": "Failed", "detail": "the order page did not answer after three tries in a row, try later"},
               "AWB4": "raise",
               "AWB5": {"outcome": "Partly received in OMS", "done": {"SET-D-M"}, "note": True, **fields},
               "AWB6": {"outcome": "Not found in OMS"},
               "AWB7": {"outcome": "Already accepted", "status": "Return Received"},
               "AWB8": {"outcome": "Qty above sent", "detail": ""},
               "OLD9": {"outcome": "OMS shows cancelled"}}
    erp_case("erp_oms_return", grn, dispatch, prev, answers)
    erp_case("erp_oms_return_test", grn, dispatch, None, {}, limit=3, test=True)
    many = [g(d3 if i % 2 else d2, f"GRN/{i % 5}", ["AJIO", "MYNTRA", "FLIPKART"][i % 3], f"F{i:03d}", f"SKU-{i % 7}",
              str(1 + i % 2)) for i in range(50)]
    erp_case("erp_oms_return_stopped", many, [], None, {f"F{i:03d}": "raise" for i in range(50)})


FAILURE_TEXTS = [
    "SessionExpired: portal answered HTTP 401: logged out", "RuntimeError: no Myntra Ads login saved",
    "RuntimeError: Myntra Ads boot call has no user", "RuntimeError: OMSGuru's Myntra API token for FMCC expired",
    "RuntimeError: OMSGuru channel 12 (EXIM) holds no Myntra API token", "SessionExpired: no PPMP session saved",
    "ValueError: Myntra session JSON not understood", "RuntimeError: Session expired / not logged in",
    "RuntimeError: Got the login page instead of the order page", "RuntimeError: OMSGuru login failed: HTTP 200",
    "RuntimeError: AJIO login rejected (bad password)", "RuntimeError: AJIO login callback answered HTTP 502",
    "RuntimeError: AJIO login page not found", "RuntimeError: Flipkart login failed", "RuntimeError: SRM login failed",
    "ErpError: ERP login now asks for an OTP", "ErpError: ERP login failed: 401", "RuntimeError: Slikk token refused",
    "KeyError: 'OMSGURU_EMAIL / OMSGURU_PASSWORD not set'", "RuntimeError: omsguru_email not set",
    "RuntimeError: AJIO_USERNAME not set", "RuntimeError: X_Y not settled", "Error: stopped after RUN_TIMEOUT 85m",
    "##[error]The job running on runner GitHub Actions 12 has exceeded the maximum execution time of 90 minutes.",
    "myntra ads LOGIN ENDED", "TimeoutError: read timed out", "", "portal answered HTTP 403 and then logged out",
    "portal answered HTTP 403\nlogged out",
]


def failures() -> None:
    """core/failures.explain on error texts (rust: failures.rs): fixtures/golden/shadow/failures.json."""
    from dataclasses import asdict

    from ultron.workings.core.failures import explain, hint
    OUT.mkdir(parents=True, exist_ok=True)
    rows = [{"text": t, "cause": asdict(c) if (c := explain(t)) else None, "hint": hint(t)} for t in FAILURE_TEXTS]
    (OUT / "failures.json").write_text(json.dumps(rows, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


def login_case(name: str, now: datetime, sessions: dict, ads, api: dict, signins: dict, slikk_ends: datetime | None,
               only: str = "") -> None:
    """One login check: per Myntra account its saved session ("": none), the error its check raises, the seller it
    opens and its expiry warning; the Ads, API, sign-in and Slikk answers (an exception: that check fails)."""
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.login_check import pipeline as p
    from ultron.workings.portals import myntra, myntra_ads, myntra_api, slikk

    class Now(datetime):
        @classmethod
        def now(cls, tz=None):
            return now if tz is None else now.replace(tzinfo=tz)
    p.datetime = Now

    def from_worker(env, account):
        return sessions[account].get("text", "session")

    class Portal:
        def __init__(self, session):
            self.account = session

        def check(self):
            if err := sessions[self.account].get("raise"):
                raise err

        def partner_id(self):
            return sessions[self.account].get("partner", myntra.ACCOUNTS[self.account])

    def fail_or(value):
        def call(*a, **k):
            if isinstance(value, BaseException):
                raise value
            return value
        return call
    myntra.from_worker, myntra.parse_session, myntra.MyntraPortal = from_worker, lambda text: text, Portal
    myntra.expiry_warning = lambda session, warn, now=None: sessions[session].get("soon", "")
    for account in myntra.ACCOUNTS:
        sessions.setdefault(account, {})
        sessions[account].setdefault("text", account)
    myntra_ads.connect = fail_or(ads)
    myntra_api.channels = lambda: {a: f"ch-{a}" for a in api}
    myntra_api.borrowed_token = lambda account, oms=None: fail_or(api[account])()
    slikk.saved_token = lambda: {"accessToken": "t"} if slikk_ends else {}
    slikk.expires = lambda token: slikk_ends
    p.clients.omsguru = lambda: object()
    p.CHECKS = [("Myntra", p.myntra_accounts), ("Myntra Ads", p.myntra_ads),
                ("OMSGuru", p._sign_in("OMSGuru", fail_or(signins.get("OMSGuru")))),
                ("Myntra API", p.myntra_api_tokens)] + [
               (n, p._sign_in(n, fail_or(signins.get(n)))) for n in ("AJIO", "AJIO SRM", "Flipkart", "ERP")] + [
               ("Slikk", p.slikk)]
    telegram.send = lambda text: True
    p.run(Namespace(only=only, no_telegram=True))
    save(rust_shadow.rec(), name)


def login_check() -> None:
    from ultron.workings.portals.myntra import SessionExpired
    from ultron.workings.portals.slikk import IST
    now = datetime(2026, 12, 15, 8, 0, 5)
    sessions = {"DBCC": {"text": ""}, "FMCC": {"raise": SessionExpired("portal answered HTTP 401: logged out")},
                "EXIM": {"soon": "the login runs out on 17 Dec (2 days)"}, "MAIN": {"partner": 99999}}
    login_case("login_check", now, sessions, RuntimeError("Myntra Ads login ended (HTTP 401)"),
               {"MAIN": "tok", "DBCC": RuntimeError("OMSGuru's Myntra API token for DBCC expired on 12 Dec")},
               {"AJIO": RuntimeError("AJIO login did not create a session"),
                "AJIO SRM": KeyError("SRM_PASSWORD not set"), "Flipkart": TimeoutError("read timed out " + "x" * 200)},
               datetime(2026, 12, 14, 9, 0, tzinfo=IST))
    login_case("login_check_fine", datetime(2026, 12, 15, 20, 30), {}, None, {"MAIN": "tok"}, {},
               datetime(2026, 12, 20, 9, 0, tzinfo=IST))
    login_case("login_check_only", now, {}, RuntimeError("no Myntra Ads login saved"), {},
               {"ERP": RuntimeError("ERP login now asks for an OTP")}, None, only="myntra ads, erp,slikk")


def reports_case(name: str, day: str, folders: dict, master: list | None, flipkart, ajio, myntra: int,
                 env: dict | None = None) -> None:
    """One morning reports batch run (`run.py reports --date day`): DAILY REPORTS folders in memory (portal -> names),
    the AJIO SPF master's sheets ([(name, head, rows)]; None: no master), the Flipkart and AJIO portals (an
    exception: that part fails), the Myntra part's exit code, the settings."""
    import ultron.workings.core.clients as clients
    import ultron.workings.core.portal_reports as pr
    from ultron.workings.ajio_spf import master_engine as me
    from ultron.workings.core import daily_reports as dr, telegram
    from ultron.workings.reports import pipeline as batch

    class Folder:
        def __init__(self, names):
            self.files = {n: {"id": f"id-{n}", "name": n} for n in names}

        def children(self):
            return dict(self.files)

        def put(self, src, mime="application/octet-stream"):
            self.files[src.name] = {"id": f"id-{src.name}", "name": src.name}
            return src.name
    for portal in folders:
        if not hasattr(folders[portal], "files"):
            folders[portal] = Folder(folders[portal])
    dr._folder = lambda portal, create=False: folders.get(portal.upper())

    def trash(folder, file_id, n):
        folder.files.pop(n)
    pr._trash = trash

    def fail_or(make):
        def call():
            if isinstance(make, BaseException):
                raise make
            return make
        return call
    clients.flipkart, clients.ajio = fail_or(flipkart), fail_or(ajio)
    batch.myntra_reports = lambda args: myntra
    telegram.send = lambda text: True
    os.environ.pop("SPF_MASTER_XLSX_PATH", None)
    if master is not None:
        path = write_sheets_at(f"{name}-master.xlsx", master)
        os.environ["SPF_MASTER_XLSX_PATH"] = str(path)
    for k in batch.SETTINGS:
        os.environ.pop(k, None)
    os.environ.update(env or {})
    assert me.INPUT_LOG_SHEET == "INPUT LOG"
    try:
        batch.run(Namespace(date=day, only=None, no_telegram=True))
    finally:
        for k in batch.SETTINGS:
            os.environ.pop(k, None)
        os.environ.pop("SPF_MASTER_XLSX_PATH", None)
    save(batch._REC, name)


def reports() -> None:
    """The 9 AM batch's plan: the Flipkart and AJIO windows, "already saved?" from the DAILY REPORTS names, the
    returns window from the master's INPUT LOG coverage (a gap) and the credit notes from its oldest open return; a
    second try that asks for nothing; a run where parts fail (the alert)."""
    from ultron.workings.ajio_spf import master_engine as me
    from ultron.workings.core import daily_reports as dr

    class Flipkart:
        def report(self, kind, first, last, wait):
            return f"{kind}.xlsx", b"orders"

    class Ajio:
        def rtv_reports(self, a, b):
            mid = date.fromordinal((a.toordinal() + b.toordinal()) // 2)
            return [(a, mid, b"r"), (date.fromordinal(mid.toordinal() + 1), b, b"r")]

        def credit_note_reports(self, a, b):
            return [(a, b, b"c")]

        def order_report_or_empty(self, a, b):
            return b""

    class Refused:
        def rtv_reports(self, a, b):
            raise RuntimeError("AJIO returns report <still running> after 30 min & gave up")

    log_head = list(me.INPUT_LOG_HEADERS)
    log_rows = [["MAIN", "", "", 10, "2026-06-01", "2026-07-31", "a.xlsx", ""],
                ["MAIN", "", "", 10, datetime(2026, 8, 1, 10, 30), date(2026, 9, 10), "b.xlsx", ""],
                ["MAIN", "", "", 10, "11/09/2026", "05-10-2026", "c.xlsx", ""],
                ["MAIN", "", "", 10, "2026-10-08", "2026-11-30", "d.xlsx", ""],
                ["MAIN", "", "", 10, "not a day", "2026-12-01", "e.xlsx", ""]]
    head = ["Return Created Date", "FINAL RETURN STATUS", "AWB"]
    master = [("INPUT LOG", log_head, log_rows),
              (me.SHEET, head, [["2026-08-20", "", "1"], ["2026-07-01", "CLAIMED", "2"], [datetime(2026, 9, 2), None, "3"]]),
              (me.TRANSIT_SHEET, head, [["15/08/2026", "", "4"], ["", "", "5"]])]
    folders: dict = {"FLIPKART": ["FLIPKART ORDER REPORT 2026-10-15 TO 2026-12-13.xlsx", "NOTES.txt"],
                     "AJIO": [dr.file_name("AJIO", "orders", date(2026, 10, 16), date(2026, 11, 14))]}
    reports_case("reports", "2026-12-14", folders, master, Flipkart(), Ajio(), 0)
    nothing = RuntimeError("must not ask again")
    reports_case("reports_again", "2026-12-14", folders, master, nothing, nothing, 0)
    late = {"FLIPKART": [], "AJIO": [dr.file_name("AJIO", "returns", date(2026, 9, 1), date(2026, 12, 20)),
                                     dr.file_name("AJIO", "orders", date(2026, 10, 1), date(2026, 12, 20))]}
    reports_case("reports_failed", "2026-12-20", late, [(me.SHEET, head, [["2026-01-05", "", "1"]])],
                 TimeoutError("Flipkart report <Orders> & not ready"), Refused(), 1,
                 {"MYNTRA_SPF_ORDER_DAYS": "45", "RTV_REFRESH_DAYS": "ninety", "CN_DAYS": " 90 "})


def ajio_spf_case(name: str, today: date, rows: list[dict], rules: tuple, mode: str, dry: bool, raised: list[dict],
                  replies: list[dict], ctx: dict, env: dict | None = None) -> None:
    """One AJIO SPF run's rules and summary: the run's own steps (claims.candidates / upcoming, describe, summary,
    dashboard_data and the recorder calls the run makes) on made-up master rows; the portal's answers (what was raised
    and replied) and the run's notes are given."""
    from ultron.workings.ajio_spf import claims, pipeline as spf
    from ultron.workings.core import rust_shadow
    os.environ.pop("DISPUTE_MAX_DAYS", None)
    os.environ.update(env or {})
    try:
        rec = rust_shadow.start("ajio-spf")
        r = claims.Rules(*rules)
        ctx = {"errors": [], **ctx, "master_only": mode == "master", "disputes_only": mode == "disputes"}
        ctx["manual"] = claims.candidates(rows, today, r, accepted=True)
        soon = claims.upcoming(rows, today, r)
        spf.record_rules(rec, rows, today, r, mode, dry)
        text = spf.summary(rows, raised, replies, soon, ctx, dry, today)
        board = spf.dashboard_data(rows, raised, replies, soon, ctx, dry, today)
        spf.record_summary(rec, raised, replies, ctx, text, board)
    finally:
        os.environ.pop("DISPUTE_MAX_DAYS", None)
    save(rec, name)


def ajio_spf() -> None:
    """AJIO SPF: every rule of claims.py (received, ticket, not picked up, credit note accepted, delivered by date or
    by status, the dispute and transit windows, cancelled, an order of several items), dates written several ways,
    the summary's parts and limits, the dashboard's age buckets."""
    from datetime import timedelta

    class Drive:
        meta = {"id": "x"}
        url = "https://docs.google.com/spreadsheets/d/made-up/edit"

    today = date(2026, 12, 16)

    def ago(n, how="date"):
        d = today - timedelta(days=n)
        return {"date": d, "dt": datetime(d.year, d.month, d.day, 14, 5), "ymd": f"{d:%Y-%m-%d}",
                "dmy": f"{d:%d-%m-%Y}", "slash": f"{d.day}/{d.month}/{d.year}", "spaced": f" {d:%d/%m/%Y} "}[how]

    def row(rt, **k):
        base = {"RETURN ORDER NUMBER": rt, "POB ID": "POB-1", "Return AWB No": f"AWB{rt}", "Return Carrier Name": "Xpress & Co",
                "SELLER SKU": "SKU-1", "FWD B2B Invoice Amt": 1000.0}
        base.update(k)
        return base
    rows = [
        row("RT01", **{"OMSGURU STATUS": "Return Received ERP", "Return Delivered Date": ago(6)}),
        row("RT02", **{"MANUAL RETURN STATUS": "return received ", "Return Delivered Date": ago(6)}),
        row("RT03", **{"TICKET ID": "#N/A", "Return Delivered Date": ago(6, "dt"), "G4 PAYMENT": 0}),
        row("RT04", **{"TICKET ID": 12345.0, "Return Delivered Date": ago(6)}),
        row("RT05", **{"COURIER PICKUP": "NOT PICKED UP", "Return Created Date": ago(70)}),
        row(None, **{"Return Created Date": ago(70)}),
        row("RT07", **{"Credit Note Acceptance date": ago(3, "dmy"), "Return Created Date": ago(65)}),
        row("RT08", **{"Credit Note Posting Status": "posting_completed", "Return Delivered Date": ago(8)}),
        row("RT09", **{"3PL Delivery Status": "Return Delivered", "Delivery Challan Date": ago(10, "slash"),
                       "G4 PAYMENT": "1234.5", "IC REVERSE": -1234.5}),
        row("RT10", **{"Return Status": "RETURN_PROCESSED", "Return Created Date": ago(61, "spaced")}),
        row("RT11", **{"Return Delivered Date": ago(4)}),
        row("RT12", **{"Return Delivered Date": ago(400, "ymd")}),
        row("RT13", **{"3PL Delivery Status": "RTO cancelled", "Return Created Date": ago(70)}),
        row("RT14", **{"Return Created Date": ago(75, "dt"), "FWD B2B Invoice Amt": "12.5"}),
        row("RT15", **{"Return Created Date": ago(55), "FWD B2B Invoice Amt": None}),
        row("RT16", **{"Return Created Date": ago(95), "FWD B2B Invoice Amt": 0.5}),
        row("RT16", **{"Return Created Date": ago(95), "FWD B2B Invoice Amt": 2.0, "SELLER SKU": "SKU-2"}),
        row("RT17", **{"Return Created Date": ago(90, "dmy"), "SELLER SKU": "A"}),
        row("RT17", **{"Return Created Date": ago(90, "dmy"), "SELLER SKU": "B", "OMSGURU STATUS": "In transit"}),
        row("RT18", **{"OMSGURU STATUS": "Return Received POD", "TICKET ID": "T-9", "STATUS": "Open"}),
        row("RT18", **{"OMSGURU STATUS": "Return Received POD", "TICKET ID": "T-9", "STATUS": "Open"}),
        row("RT19", **{"OMSGURU STATUS": "Return Received POD", "TICKET ID": "T-8", "STATUS": "Resolved"}),
        row("RT20", **{"Return Created Date": "05- 1-2026", "Return Delivered Date": "5/10/2026 10:00"}),
        row("RT21", **{"Return Delivered Date": ago(6, "spaced"), "Return AWB No": 778899.0, "Return Carrier Name": None}),
        row(1234567.0, **{"Return Created Date": ago(80, "ymd"), "POB ID": 42}),
        row("RT22", **{"Return Created Date": ago(10), "TICKET ID": " - "}),
    ]
    raised = [{"return_order": "RT03", "type": "DELIVERY DISPUTE RETURNS", "reason": "delivered 6 days ago, not received",
               "amount": 1000.0, "result": "created T-1"},
              {"return_order": "RT14", "type": "NOT DELIVERED RETURNS", "reason": "in transit <75> days", "amount": 12.5,
               "result": "created"},
              {"return_order": "RT09", "type": "custom issue", "reason": "x", "amount": 2.5, "result": "dry-run"},
              {"return_order": "RT10", "type": "NOT DELIVERED RETURNS", "reason": "y", "amount": 3.5,
               "result": "skipped: already claimed"}]
    replies = [{"result": "sent", "reopen": True}, {"result": "dry-run", "reopen": False}, {"result": "failed", "reopen": True}]
    ajio_spf_case("ajio_spf", today, rows, (6, 365, 60, 90), "full", False, raised, replies,
                  {"pickup": {"PICKED UP": 12, "NOT PICKED UP": 3, "NO TRACKING": 1}, "master_drive": Drive()})

    many = [row(f"M{i:02d}", **{"Credit Note Acceptance date": ago(1), "Return Created Date": ago(60 + i % 5)})
            for i in range(14)]
    many += [row(f"P{i:02d}", **{"OMSGURU STATUS": "Return Received POD", "TICKET ID": f"T{i}", "STATUS": "In Progress"})
             for i in range(17)]
    many += rows[:13] + [row(f"D{i:02d}", **{"Return Delivered Date": ago(3 + i)}) for i in range(14)]
    lots = [{"return_order": f"D{i:02d}", "type": "DELIVERY DISPUTE RETURNS", "reason": f"delivered {i} days ago & more",
             "amount": 100.5 + i, "result": "dry-run"} for i in range(12)]
    ajio_spf_case("ajio_spf_many", today, many, (3, 200, 45, 120), "disputes", True, lots, [],
                  {"pickup_error": "tracking site <timeout> " + "x" * 200,
                   "errors": ["OMSGuru: read timed out & gave up " + "y" * 200, "Courier pickup check: <none>"]},
                  {"DISPUTE_MAX_DAYS": "200"})
    ajio_spf_case("ajio_spf_master", today, rows[:12], (6, 365, 60, 90), "master", True, [], [], {})


def deadstock_case(name: str, today: date, inventories: list[list[tuple]], lines: list[dict], env: dict | None = None) -> None:
    """One whole deadstock run: OMSGuru's warehouses' inventory exports (SKU, Qty), the order lines of the sale days;
    the model's note fails (it is not compared), the report is printed."""
    import ultron.workings.core.clients as clients
    from ultron.core import llm
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.deadstock import pipeline as p

    class Today(date):
        @classmethod
        def today(cls):
            return today
    p.date = Today

    class Oms:
        def __init__(self):
            self.wh = None

        def warehouses(self):
            return [f"WH{i}" for i in range(len(inventories))]

        def set_warehouse(self, wh):
            self.wh = int(wh[2:])

        def export_inventory(self, wait_minutes=0):
            out = io.StringIO()
            w = csv.writer(out)
            w.writerow(["Item SkuCode", "Qty", "Location"])
            w.writerows([[sku, qty, "A1"] for sku, qty in inventories[self.wh]])
            return out.getvalue().encode()
    clients.omsguru = Oms
    p.order_lines = lambda client, days: (lines, {})
    llm.chat = lambda *a, **k: (_ for _ in ()).throw(RuntimeError("no model in the golden run"))
    telegram.send_report = lambda out, name, dry=False: None
    for k in ("DEAD_SALE_DAYS", "DEAD_MIN_STOCK", "DEAD_SLOW_DAYS"):
        os.environ.pop(k, None)
    os.environ.update(env or {})
    try:
        p.run(Namespace(no_telegram=True))
    finally:
        for k in ("DEAD_SALE_DAYS", "DEAD_MIN_STOCK", "DEAD_SLOW_DAYS"):
            os.environ.pop(k, None)
    save(rust_shadow.rec(), name)


def deadstock() -> None:
    """Dead and slow stock: two warehouses summed, cancelled lines left out, below the minimum, sizes in their order,
    a style with no size, styles with equal units, a SKU at exactly the slow limit; nothing dead or slow; many SKUs."""
    today = date(2026, 12, 1)
    inv = [[("KURTA-AB-1-L", 6), ("KURTA-AB-1-M", 9), ("KURTA-AB-1-S", "4.7"), ("DRESS-RED", 12), ("TOP-7-XXL", 40),
            ("SET-9-FS", 4), (" coord-ae-1-n10-34 ", 10), ("", 5), ("NEG-1-M", -3)],
           [("KURTA-AB-1-L", 2), ("KURTA-AB-1-S", 3), ("SLOW-1-M", 18), ("SLOW-1-L", 18), ("EVEN-2-M", 30),
            ("PACE-3-36", 20), ("PACE-3-34", 20)]]
    lines = [{"status": "Shipped", "skus": [("TOP-7-XXL", 10), ("SLOW-1-M", 1)]},
             {"status": " cancelled ", "skus": [("DRESS-RED", 50), ("KURTA-AB-1-M", 9)]},
             {"status": "Delivered", "skus": [("SLOW-1-L", 2), ("EVEN-2-M", 15), ("PACE-3-36", 10)]},
             {"status": "Pending", "skus": [("COMBO-X", 4), ("PACE-3-34", 1)]}]
    deadstock_case("deadstock", today, inv, lines)
    deadstock_case("deadstock_none", today, [[("A-1-M", 2), ("B-1-L", 9)]], [{"status": "Shipped", "skus": [("B-1-L", 30)]}])
    big = [[(f"STYLE-{i:03d}-{s}", 5 + i % 7) for i in range(120) for s in ("S", "M", "L", "XL")]]
    big_lines = [{"status": "Shipped", "skus": [(f"STYLE-{i:03d}-M", 1) for i in range(0, 120, 3)]}]
    deadstock_case("deadstock_big", today, big, big_lines, {"DEAD_SALE_DAYS": "60", "DEAD_MIN_STOCK": "6",
                                                          "DEAD_SLOW_DAYS": "150"})


def sla_case(name: str, now: datetime, lines: list[dict], api: dict, names: dict[str, str]) -> None:
    """One whole SLA run: OMSGuru's order lines, the Myntra Seller API per account (rows, or an error), every
    channel name; the warning is printed, nothing sent."""
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.portals import myntra_api
    from ultron.workings.sla import pipeline as p

    class Now(datetime):
        @classmethod
        def now(cls, tz=None):
            return now
    p.datetime = Now
    clients.omsguru = lambda: object()
    p.order_lines = lambda client, days: ([dict(x) for x in lines], dict(names))
    myntra_api.channels = lambda: {k: v for k, (v, _) in api.items()}

    class Api:
        def __init__(self, account):
            self.account = account

        @classmethod
        def for_account(cls, account, oms=None):
            return cls(account)

        def open_lines(self, start, end, statuses=()):
            got = api[self.account][1]
            if isinstance(got, Exception):
                raise got
            return [dict(x) for x in got]
    myntra_api.MyntraApi = Api
    telegram.send_report = lambda out, name, dry=False: None
    try:
        p.run(Namespace(no_telegram=True))
    finally:
        p.datetime = datetime
    save(rust_shadow.rec(), name)


def sla() -> None:
    """SLA: overdue and due later today on several channels (ties by name), shipped and tomorrow's lines left out,
    a line with no SLA, Myntra MAIN from the Seller API (WP only, quantity missing), DBCC's call failing (OMSGuru kept);
    nothing at risk; 300 lines that do not fit a message."""
    now = datetime(2026, 12, 15, 12, 0)

    def line(ch, order, status, sla, awb="", qty=1):
        return {"channel": ch, "order": order, "awb": awb, "status": status, "sla": sla, "qty": qty,
                "skus": [(f"SKU-{order}", qty)], "day": date(2026, 12, 14), "value": 499.0}
    lines = [line("11", "FK-1", "New", datetime(2026, 12, 15, 9, 30), "awb9"),
             line("11", "FK-2", "Packed", datetime(2026, 12, 15, 18, 0)),
             line("12", "AJ-1", " pending ", datetime(2026, 12, 14, 23, 0)),
             line("12", "AJ-2", "Shipped", datetime(2026, 12, 14, 8, 0)),
             line("13", "AM-1", "Processing", datetime(2026, 12, 16, 9, 0)),
             line("13", "AM-2", "New", None),
             line("13", "AM-3", "New", datetime(2026, 12, 15, 23, 59, 59)),
             line("45111", "MY-OLD", "New", datetime(2026, 12, 15, 10, 0)),
             line("47460", "DB-1", "New", datetime(2026, 12, 15, 11, 0)),
             line("99", "X & <1>", "New", datetime(2026, 12, 15, 12, 0))]
    api = {"MAIN": ("45111", [
        {"sellerOrderId": "MY-1", "packByTime": datetime(2026, 12, 15, 8, 0), "createdOn": datetime(2026, 12, 13, 7, 0),
         "quantity": None, "sku": "KURTA-1-M", "lineFinalAmount": 899.5, "status_code": "WP"},
        {"sellerOrderId": "MY-2", "packByTime": datetime(2026, 12, 15, 21, 0), "createdOn": None,
         "quantity": 2, "sku": None, "lineFinalAmount": 0, "status_code": "WP"},
        {"sellerOrderId": "MY-3", "packByTime": datetime(2026, 12, 15, 8, 0), "createdOn": datetime(2026, 12, 13, 7, 0),
         "quantity": 1, "sku": "TOP-1-S", "lineFinalAmount": 1, "status_code": "PK"}]),
        "DBCC": ("47460", RuntimeError("token expired for the account"))}
    names = {"11": "Flipkart Bindal", "12": "Ajio Bindal", "13": "Amazon Bindal", "45111": "Myntra PPMP",
             "47460": "Myntra DressBerry CC"}
    sla_case("sla", now, lines, api, names)
    sla_case("sla_none", now, [line("11", "FK-9", "Shipped", datetime(2026, 12, 15, 9, 0))], {}, names)
    big = [line(str(11 + i % 3), f"ORD-{i:04d}", "New", datetime(2026, 12, 15, i % 24, i % 60)) for i in range(300)]
    sla_case("sla_big", now, big, {"MAIN": ("45111", [])}, names)


def evening_case(name: str, now: datetime, lines: list[dict], names: dict[str, str], runs: dict,
                 note: str | Exception = "", settings: dict | None = None) -> None:
    """One whole evening summary: OMSGuru's order lines and channel names, GitHub's runs per workflow (a list, or an
    error), the model's answer (or an error); the summary is printed, nothing sent."""
    import ultron.core.llm as llm
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.evening import pipeline as p

    class Now(datetime):
        @classmethod
        def now(cls, tz=None):
            return now

    def gh_runs(wf, count=10):
        got = runs.get(wf, [])
        if isinstance(got, Exception):
            raise got
        return [dict(r) for r in got]

    def chat(messages, max_tokens=0):
        if isinstance(note, Exception):
            raise note
        return {"choices": [{"message": {"content": note}}]}
    saved = (p.datetime, p.github.runs, llm.chat, clients.omsguru, p.order_lines, telegram.send)
    p.datetime, p.github.runs, llm.chat = Now, gh_runs, chat
    clients.omsguru = lambda: object()
    p.order_lines = lambda client, days: ([dict(x) for x in lines if x["day"] in days], dict(names))
    telegram.send = lambda *a, **k: None
    for k, v in (settings or {}).items():
        os.environ[k] = v
    try:
        p.run(Namespace(no_telegram=True))
    finally:
        p.datetime, p.github.runs, llm.chat, clients.omsguru, p.order_lines, telegram.send = saved
        for k in settings or {}:
            os.environ.pop(k, None)
    save(rust_shadow.rec(), name)


def evening() -> None:
    """Evening summary: a busy day (lines after the cut and on other days left out of the table, cancels of each
    wording, a rise past 9.95x, a channel down to 0, a blank channel, a long name, HTML characters; overdue, later
    today, tomorrow's, shipped and no-SLA lines; runs in IST, a run from yesterday, one still running, failed, skipped
    and cancelled runs, a run with no link, a workflow GitHub does not know, a run whose time is broken, more than 5
    failed links); a quiet night with the model failing; a short SLA_ORDER_DAYS after midnight, the model empty."""
    now = datetime(2026, 12, 15, 20, 5, 30, 250000)
    today, before = date(2026, 12, 15), date(2026, 12, 8)

    def line(ch, order, day, hm, qty=1, status="Shipped", sla=None):
        h, m = hm
        return {"channel": ch, "order": order, "day": day, "ordered": datetime.combine(day, datetime.min.time()).replace(
            hour=h, minute=m), "qty": qty, "status": status, "sla": sla, "awb": "", "skus": [(f"SKU-{order}", qty)],
            "value": 499.0, "packed": None}
    lines = [
        line("11", "FK-1", today, (9, 0), 40), line("11", "FK-2", before, (9, 0), 30),
        line("11", "FK-3", today, (20, 6), 50), line("11", "FK-4", before, (20, 5), 7),
        line("12", "AJ-1", today, (10, 0), 195), line("12", "AJ-2", before, (11, 0), 20),
        line("12", "AJ-3", today, (12, 0), 3, " cancelled "),
        line("13", "AM-1", today, (13, 0), 5, "Cancelled before shipping"),
        line("13", "AM-2", before, (13, 0), 9, "Removed Before Shipping"),
        line("45111", "MY-1", today, (8, 0), 2), line("45111", "MY-2", before, (8, 0), 25),
        line("47460", "DB-1", before, (15, 0), 12),
        line("", "NC-1", today, (16, 0), 1),
        line("99", "LONG-1", today, (17, 0), 8),
        line("98", "AMP-1", today, (18, 0), 6),
        line("11", "FK-OLD", date(2026, 12, 13), (9, 0), 4, "New", datetime(2026, 12, 14, 18, 0)),
        line("12", "AJ-OD", date(2026, 12, 14), (9, 0), 1, " pending ", datetime(2026, 12, 15, 9, 30)),
        line("13", "AM-LT", today, (9, 30), 1, "Processing", datetime(2026, 12, 15, 23, 0)),
        line("13", "AM-NOW", today, (9, 40), 1, "Packed", datetime(2026, 12, 15, 20, 5, 30, 250000)),
        line("11", "FK-TM", today, (10, 30), 1, "New", datetime(2026, 12, 16, 9, 0)),
        line("11", "FK-NO", today, (10, 40), 1, "New"),
        line("12", "AJ-SH", today, (10, 50), 1, "Shipped", datetime(2026, 12, 15, 8, 0)),
    ]
    names = {"11": "BINDAL EXPORTS LIMITED - Flipkart", "12": "Ajio Api", "13": "Amazon", "45111": "Myntra PPMP",
             "47460": "Myntra DressBerry CC", "99": "BINDAL EXIM - Snapdeal Marketplace Store",
             "98": "Shop <A&B>"}

    def run(started, status="completed", conclusion="success", url="https://github.com/x/actions/runs/1"):
        return {"id": 1, "workflow": "w", "status": status, "conclusion": conclusion, "event": "workflow_dispatch",
                "started": started, "started_local": "", "minutes": 1, "commit": "abc1234", "url": url, "attempt": 1}
    runs = {
        "morning.yml": [run("2026-12-15T04:30:00Z"), run("2026-12-14T18:29:59Z", conclusion="failure")],
        "stock.yml": [run("2026-12-14T18:30:00Z", conclusion="failure", url="https://github.com/x/actions/runs/2"),
                      run("2026-12-15T05:00:00Z", conclusion="skipped"), run("2026-12-15T06:00:00Z", conclusion="cancelled")],
        "sla.yml": [run("2026-12-15T06:30:00Z", status="in_progress", conclusion=None)],
        "sale.yml": [run("2026-12-15T07:00:00Z", conclusion=None, url=None), run(None)],
        "vms.yml": RuntimeError("HTTP 404: workflow not found"),
        "ajio-tat.yml": [run("2026-12-15T07:30:00Z"), run("not a time")],
        "inv-push.yml": [run(f"2026-12-15T{h:02d}:00:00Z", conclusion="failure" if h % 2 else "success",
                             url=f"https://github.com/x/actions/runs/{100 + h}") for h in range(0, 15, 3)],
        "ticket-followup.yml": [run("2026-12-15T14:00:00+05:30", conclusion="timed_out",
                                    url="https://github.com/x/actions/runs/7")],
        "agent-watch.yml": [run("2026-12-15T10:00:00.123456Z")],
    }
    note = ("**Flipkart** fell & Ajio rose sharply.\n\n- Check the <Myntra PPMP> listing\n# Watch\nInventory push "
            "failed twice: look at it `tomorrow`.")
    evening_case("evening", now, lines, names, runs, note)
    evening_case("evening_quiet", datetime(2026, 12, 16, 20, 0), [], names, {}, RuntimeError("model down"))
    late = datetime(2026, 12, 16, 0, 10)
    quiet_lines = [line("11", "FK-5", date(2026, 12, 16), (0, 5), 2), line("11", "FK-6", date(2026, 12, 9), (0, 9), 2),
                   line("12", "AJ-5", date(2026, 12, 9), (0, 30), 4),
                   line("13", "AM-9", date(2026, 12, 14), (9, 0), 1, "New", datetime(2026, 12, 15, 12, 0))]
    evening_case("evening_midnight", late, quiet_lines, names, {"weekly.yml": [run("2026-12-15T18:35:00Z", conclusion="failure")]},
                 "", {"SLA_ORDER_DAYS": "3"})


def ticket_followup_case(name: str, today: date, now: datetime, myntra: dict, ajio, details: dict, old: list[dict] | None,
                         hand: list[dict] | None, comment_errors: dict[str, str], settings: dict | None = None,
                         dry: bool = False, no_upload: bool = False) -> None:
    """One whole ticket follow-up run: Myntra's SPF tickets per account (a list; an error; ("save", list) when saving
    the login fails after the read), AJIO's ticket list (or an error), each AJIO ticket's detail (a dict, None, or an
    error) and the comments that fail; the last master's ALL rows and the owner's sheet as Drive holds them (written
    by the run's own writer, read back as the run reads them). Nothing posted, Drive not changed."""
    import shutil
    import ultron.workings.core.clients as clients
    import ultron.workings.portals.myntra as mp
    import ultron.workings.return_analysis.sources as sources
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.ticket_followup import pipeline as p

    class Today(date):
        @classmethod
        def today(cls):
            return today

    class Now(datetime):
        @classmethod
        def now(cls, tz=None):
            return now
    tmp = Path(tempfile.mkdtemp(prefix="golden_tickets_"))
    if old is not None:
        p._write(tmp / p.MASTER, [("ALL", p.COLS, old)])
    if hand is not None:
        p._write(tmp / p.SHEET, [("Sheet1", p.SHEET_COLS, hand)])

    class Folder:
        def download(self, name, dest):
            if not (tmp / name).exists():
                return None
            shutil.copy(tmp / name, dest)
            return Path(dest)

        def put(self, path, mime):
            return None

    class Portal:
        def __init__(self, account):
            self.account = account

        def spf_tickets(self):
            got = myntra[self.account]
            if isinstance(got, Exception):
                raise got
            return [dict(t) for t in (got[1] if isinstance(got, tuple) else got)]

        def cookies(self):
            return []

    def save_login(env, cookies, account="MAIN"):
        if isinstance(myntra[account], tuple):
            raise RuntimeError("worker refused the session")
        return True

    class Ajio:
        seller_id = "SELLER9"

        def ticket_list(self, start, end):
            return [dict(t) for t in ajio]

        def ticket_detail(self, tid):
            got = details.get(tid)
            if isinstance(got, Exception):
                raise got
            return None if got is None else dict(got)

        def comment(self, tid, text):
            if tid in comment_errors:
                raise RuntimeError(comment_errors[tid])

    def make_ajio():
        if isinstance(ajio, Exception):
            raise ajio
        return Ajio()
    saved = (p.date, p.datetime, p.agent_folder, sources.myntra_portal, mp.save_to_worker, clients.ajio, telegram.send)
    p.date, p.datetime, p.agent_folder = Today, Now, Folder
    sources.myntra_portal, mp.save_to_worker, clients.ajio = Portal, save_login, make_ajio
    telegram.send = lambda *a, **k: None
    for k, v in (settings or {}).items():
        os.environ[k] = v
    cwd = os.getcwd()
    os.chdir(tmp)
    try:
        p.run(Namespace(dry_run=dry, no_upload=no_upload, no_telegram=True))
    finally:
        os.chdir(cwd)
        p.date, p.datetime, p.agent_folder, sources.myntra_portal, mp.save_to_worker, clients.ajio, telegram.send = saved
        for k in settings or {}:
            os.environ.pop(k, None)
        shutil.rmtree(tmp, ignore_errors=True)
    save(rust_shadow.rec(), name)


def ticket_followup() -> None:
    """Ticket follow-up: Myntra per account (a time in UTC before 5:30 AM, a closed status, no time, a number id, an
    account that fails, one whose login save fails after the read, none); AJIO (SPF in any case, a pickup ticket, open
    and closed GENERAL tickets, a long subject, no date) with each detail answer (due, our comment recent, resolved
    since, unreadable, not read, a comment that fails, past the cap, too old); the last master (a ticket kept with its
    LAST FOLLOW-UP, a failed account's rows kept, blanks read back); the owner's sheet (a known ticket, open and done
    hand rows, no id, no date); a test run with AJIO down and nothing on Drive; a dry run past the default cap."""
    from ultron.workings.ticket_followup.pipeline import BY_THIS
    today, now = date(2026, 12, 15), datetime(2026, 12, 15, 13, 0)
    my = {
        "MAIN": [{"ticketId": "M-1", "issueCategory": "Short payment", "orderId": "OM1", "status": "OPEN",
                  "createdOn": "2026-12-14T19:00:00.000Z", "lastModifiedOn": "2026-12-15T02:00:00.000Z"},
                 {"ticketId": "M-2", "issueCategory": "Lost", "orderId": None, "status": "REJECT",
                  "createdOn": "2026-11-01T10:00:00.000Z", "lastModifiedOn": "2026-11-20T10:00:00.000Z"},
                 {"ticketId": 9031, "issueCategory": None, "orderId": 77, "status": None, "createdOn": None,
                  "lastModifiedOn": "garbage time"}],
        "DBCC": RuntimeError("session expired\nlog in again"),
        "FMCC": [],
        "EXIM": ("save", [{"ticketId": "E-1", "issueCategory": "Damaged", "orderId": "OE1", "status": "OPEN",
                           "createdOn": "2026-12-10T08:00:00.000Z", "lastModifiedOn": None}]),
    }

    def aj(tid, kind="GENERAL", sub="Payment", subject="Payment not received", status="OPEN",
           created="2026-12-12T09:00:00", updated="2026-12-13T09:00:00", order="AO1"):
        return {"ticketId": tid, "ticketType": kind, "subCategory": sub, "subject": subject, "orderId": order,
                "status": status, "createdDate": created, "lastUpdatedOn": updated}
    ajio = [aj("S-1", kind=" spf ", sub="Short Pickup"), aj("P-1", sub="Pickup Not Done / Shipment Not Scanning"),
            aj("A-1"), aj("A-2", created="2026-12-10T09:00:00"), aj("A-3"), aj("A-4"), aj("A-5"),
            aj("A-6", created="2026-08-01T09:00:00"), aj("A-7", subject=None), aj("A-8", status="Closed"),
            aj("A-9", created="2026-12-15T10:00:00", subject="x" * 300), aj("A-10", created=None, kind=None),
            aj("A-11"), aj("A-12"), aj("A-13"), aj("K-1")]
    det = {
        "A-1": {"status": "OPEN", "createdDate": "2026-12-12T09:00:00", "comments": [
            {"authorType": "CUSTOMER_CARE", "authorId": "cc1", "createdAt": "2026-12-15T09:00:00Z"}]},
        "A-2": {"status": "OPEN", "createdDate": "2026-12-10T09:00:00", "comments": [
            {"authorType": "seller", "authorId": "x", "createdAt": "2026-12-15T07:00:00.000Z"}]},
        "A-3": {"status": "Resolved", "createdDate": "2026-12-12T09:00:00", "comments": []},
        "A-4": RuntimeError("HTTP 502 from AJIO\n<html>"),
        "A-5": None,
        "A-7": {"status": "OPEN", "createdDate": "2026-12-12T09:00:00", "comments": [
            {"authorType": "AGENT", "authorId": "SELLER9", "createdAt": "2026-12-14T15:00:00+05:30"}]},
        "A-9": {"status": "OPEN", "createdDate": "2026-12-15T10:00:00", "comments": None},
        "A-11": {"status": "OPEN", "createdDate": "2026-12-12T09:00:00"},
        "A-12": {"status": "OPEN", "createdDate": "not a time", "comments": []},
        "A-13": {"status": "OPEN", "createdDate": "2026-12-12T09:00:00", "comments": []},
        "K-1": {"status": "OPEN", "createdDate": "2026-12-12T09:00:00", "comments": []},
    }

    def row(portal, account, tid, raised, status="OPEN", is_open="YES", by=None, last=None, checked="2026-12-14",
            kind="GENERAL", age=5):
        by = by or BY_THIS
        return {"PORTAL": portal, "ACCOUNT": account, "TYPE": kind, "TICKET ID": tid, "PARTICULAR": "Old: ticket",
                "ORDER ID": "OLD1", "RAISED ON": raised, "LAST UPDATE": raised, "AGE DAYS": age, "STATUS": status,
                "OPEN": is_open, "FOLLOWED UP BY": by, "LAST FOLLOW-UP": last, "CHECKED ON": checked}
    old = [row("AJIO", "", "A-1", "2026-12-12", last="2026-12-13"),
           row("AJIO", "", "OLD-1", "2026-11-20", last="2026-12-10"),
           row("AJIO", "", "OLD-2", "2026-10-01", status="RESOLVED", is_open="NO"),
           row("MYNTRA", "DBCC", "D-1", "2026-12-01", by="by hand (no reply call known)", kind="SPF"),
           row("MYNTRA", "DBCC", "D-2", None, status="CLOSED", is_open="NO", by="by hand (no reply call known)",
               kind="SPF", age=""),
           row("AJIO", "", "OLD-3", "2026-12-12", checked="2026-12-15")]
    hand = [{"DATE": "2026-12-01", "PORTAL": "AJIO", "PARTICULAR": "known", "TICKET ID": "A-2", "STATUS": "OPEN"},
            {"DATE": "2026-12-05", "PORTAL": "NYKAA", "PARTICULAR": "Payment short", "TICKET ID": "NY-1",
             "STATUS": "pending"},
            {"DATE": "2026-11-05", "PORTAL": "MEESHO", "PARTICULAR": "Lost parcel", "TICKET ID": "ME-1",
             "STATUS": " done "},
            {"DATE": None, "PORTAL": "AMAZON", "PARTICULAR": "call back", "TICKET ID": None, "STATUS": None},
            {"DATE": "2026-12-02", "PORTAL": "AJIO", "PARTICULAR": "closed one", "TICKET ID": "OLD-2", "STATUS": "x"}]
    ticket_followup_case("ticket_followup", today, now, my, ajio, det, old, hand, {"A-13": "HTTP 500\nbody"},
                         {"TICKET_OTHER_CAP": "5"})
    ticket_followup_case("ticket_followup_test", today, now, {"MAIN": my["MAIN"], "DBCC": [], "FMCC": [], "EXIM": []},
                         RuntimeError("AJIO login rejected (bad password)"), {}, None, None, {}, no_upload=True)
    many = [aj(f"G-{i:02d}", created=f"2026-12-{1 + i:02d}T09:00:00") for i in range(12)]
    many_det = {f"G-{i:02d}": {"status": "OPEN", "createdDate": f"2026-12-{1 + i:02d}T09:00:00", "comments": []}
                for i in range(12)}
    ticket_followup_case("ticket_followup_dry", today, now, {"MAIN": [], "DBCC": [], "FMCC": [], "EXIM": []},
                         many + [aj("OLDER", created="2026-06-01T09:00:00")], many_det, old[:1], None, {}, {"TICKET_OTHER_MAX_DAYS": "200"},
                         dry=True)


def weekly_case(name: str, today: date, lines: list[dict], names: dict[str, str], erp, note="") -> None:
    """One whole weekly review: OMSGuru's order lines and channel names, the ERP's report 62 rows (or an error),
    the model's answer (or an error); the review is printed, nothing sent."""
    import ultron.core.llm as llm
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.weekly import pipeline as p

    class Today(date):
        @classmethod
        def today(cls):
            return today

    class Erp:
        @classmethod
        def from_env(cls):
            return cls()

        def login(self):
            if isinstance(erp, Exception):
                raise erp

        def report(self, report_id, headers, where=None):
            return [dict(r) for r in erp]

    def chat(messages, max_tokens=0):
        if isinstance(note, Exception):
            raise note
        return {"choices": [{"message": {"content": note}}]}
    saved = (p.date, p.Erp, llm.chat, clients.omsguru, p.order_lines, telegram.send)
    p.date, p.Erp, llm.chat = Today, Erp, chat
    clients.omsguru = lambda: object()
    p.order_lines = lambda client, days: ([dict(x) for x in lines if x["day"] in days], dict(names))
    telegram.send = lambda *a, **k: None
    try:
        p.run(Namespace(no_telegram=True))
    finally:
        p.date, p.Erp, llm.chat, clients.omsguru, p.order_lines, telegram.send = saved
    save(rust_shadow.rec(), name)


def weekly() -> None:
    """Weekly review: channels this week and last (values with paise, a missing value, over a lakh, cancels of each
    wording, a channel only last week, a blank channel, a long name), lines outside the two weeks; more than 10 styles
    with ties, SKUs without a size, styles that fell (to nothing too) past the 10 shown; packers from ERP times (a
    blank and a missing name as "?", a date and a text that are no time, rows outside the weeks); a quiet week with the
    ERP and the model failing; a week of one channel worth exactly a lakh with no ERP rows and an empty answer."""
    today = date(2026, 12, 14)

    def line(ch, day, qty, value, status="Shipped", skus=None):
        return {"channel": ch, "day": day, "ordered": datetime.combine(day, datetime.min.time()), "qty": qty,
                "value": value, "status": status, "skus": skus if skus is not None else [(f"STY-{ch}-1-M", qty)],
                "order": "O", "awb": "", "sla": None}
    now, prev = date(2026, 12, 10), date(2026, 12, 3)
    lines = [
        line("11", now, 40, 25999.5), line("11", date(2026, 12, 13), 8, 4000.25), line("11", prev, 30, 18000.0),
        line("12", now, 25, 120500.75), line("12", prev, 25, 98000.0), line("12", now, 5, 2500.0, " cancelled "),
        line("13", date(2026, 12, 7), 17, None), line("13", prev, 9, 4500.0, "Removed before shipping"),
        line("45111", now, 12, 6000.0), line("45111", date(2026, 11, 30), 40, 20000.0),
        line("47460", prev, 15, 7500.0),
        line("", now, 2, 999.0),
        line("99", now, 6, 3200.0, skus=[("LONG-STYLE-NAME-2-XL", 4), ("COMBO", 2)]),
        line("11", today, 50, 9000.0), line("11", date(2026, 11, 29), 50, 9000.0),
        line("12", now, 3, 1500.0, "Cancelled before shipping", skus=[("KU-9-M", 3)]),
    ]
    for i in range(14):                      # styles: more than 10 this week (ties), more than 10 that fell
        lines.append(line("98", now, 1, 100.0 * i, skus=[(f"TOP-{i:02d}-S", 1 + i % 4), (f"TOP-{i:02d}-L", 1)]))
        lines.append(line("98", prev, 1, 50.0, skus=[(f"TOP-{i:02d}-M", 10 + i)]))
    lines.append(line("98", prev, 1, 50.0, skus=[("GONE-1-XXL", 11)]))
    names = {"11": "BINDAL EXPORTS LIMITED - Flipkart", "12": "Ajio Api", "13": "Amazon", "45111": "MYNTRA",
             "47460": "Myntra DressBerry CC", "99": "BINDAL EXIM - Snapdeal Marketplace Store", "98": "Shop <A&B>"}

    def erp_row(by, when):
        return {"Created By": by, "Created On": when, "Order No": "X"}
    erp = ([erp_row("RAMESH", datetime(2026, 12, 8, 10, i)) for i in range(9)]
           + [erp_row("SURESH", datetime(2026, 12, 12, 18, i)) for i in range(5)]
           + [erp_row("RAMESH", datetime(2026, 12, 1, 9, i)) for i in range(7)]
           + [erp_row("", datetime(2026, 12, 9, 9, 0)), erp_row(None, datetime(2026, 12, 9, 9, 1)),
              erp_row(None, datetime(2026, 12, 2, 9, 1)),
              erp_row("ANIL", datetime(2026, 12, 2, 9, 0)), erp_row("ANIL", date(2026, 12, 9)),
              erp_row("ANIL", "2026-12-09 10:00:00"), erp_row("RAMESH", datetime(2026, 12, 14, 9, 0)),
              erp_row("MAHESH & SONS", datetime(2026, 12, 13, 23, 59)),
              erp_row("MAHESH & SONS", datetime(2026, 12, 13, 22, 0)),
              erp_row("MAHESH & SONS", datetime(2026, 12, 13, 21, 0)),
              erp_row("MAHESH & SONS", datetime(2026, 12, 13, 20, 0))])
    note = "**Ajio** grew past a lakh.\n- Check TOP-03 stock & listing\n- Push <Flipkart>"
    weekly_case("weekly", today, lines, names, erp, note)
    weekly_case("weekly_quiet", today, [], names, RuntimeError("ERP login now asks for an OTP"), RuntimeError("down"))
    weekly_case("weekly_lakh", date(2026, 12, 21), [line("11", date(2026, 12, 15), 20, 60000.0),
                                                   line("11", date(2026, 12, 16), 10, 40000.0),
                                                   line("11", date(2026, 12, 10), 10, 99999.5)], names, [], "")


def mis_case(name: str, today: date, lines: list[dict], names: dict[str, str], rates: str | None, note="",
             day: str | None = None) -> None:
    """One whole monthly MIS: OMSGuru's order lines and channel names, MIS_RATES as the repo variable holds it, the
    model's answer (or an error); the MIS is printed, nothing sent."""
    import ultron.core.llm as llm
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.mis import pipeline as p

    class Today(date):
        @classmethod
        def today(cls):
            return today

    def chat(messages, max_tokens=0):
        if isinstance(note, Exception):
            raise note
        return {"choices": [{"message": {"content": note}}]}
    saved = (p.date, llm.chat, clients.omsguru, p.order_lines, telegram.send)
    p.date, llm.chat = Today, chat
    clients.omsguru = lambda: object()
    p.order_lines = lambda client, days: ([dict(x) for x in lines if x["day"] in days], dict(names))
    telegram.send = lambda *a, **k: None
    os.environ.pop("MIS_RATES", None)
    if rates is not None:
        os.environ["MIS_RATES"] = rates
    try:
        p.run(Namespace(day=day, no_telegram=True))
    finally:
        p.date, llm.chat, clients.omsguru, p.order_lines, telegram.send = saved
        os.environ.pop("MIS_RATES", None)
    save(rust_shadow.rec(), name)


def mis() -> None:
    """Monthly MIS: November against October (values with paise, over a lakh, cancels both months, a channel only in
    October, lines outside the months, a blank channel), MIS_RATES with a longer key winning, two keys of one length
    (the first wins), a rate as text, a missing rate, an empty one, shipping past the sale (a net below 0); a --day
    in March with MIS_RATES not JSON and the model down; a month with no lines and no MIS_RATES."""
    def line(ch, day, qty, value, status="Delivered"):
        return {"channel": ch, "day": day, "ordered": datetime.combine(day, datetime.min.time()), "qty": qty,
                "value": value, "status": status, "skus": [], "order": "O", "awb": "", "sla": None}
    nov, octo = date(2026, 11, 12), date(2026, 10, 20)
    lines = [
        line("11", nov, 400, 250999.5), line("11", date(2026, 11, 30), 20, 12000.25), line("11", octo, 380, 230000.0),
        line("11", nov, 30, 18000.0, " cancelled "),
        line("12", nov, 120, 95500.75), line("12", octo, 150, 110000.0), line("12", octo, 9, 5000.0, "Cancelled"),
        line("13", nov, 30, 1000.0), line("13", octo, 10, 900.0),
        line("45111", nov, 210, 130000.0), line("45111", nov, 12, 7000.0, "Removed before shipping"),
        line("47460", nov, 60, 39000.0), line("47460", octo, 70, 41000.0),
        line("98", nov, 15, 9100.0), line("98", octo, 4, 2000.0),
        line("97", octo, 8, 4000.0),
        line("", nov, 2, 999.0),
        line("99", nov, 5, None), line("99", nov, 1, 50.0),
        line("11", date(2026, 12, 1), 50, 30000.0), line("11", date(2026, 9, 30), 50, 30000.0),
    ]
    names = {"11": "BINDAL EXPORTS LIMITED - Flipkart", "12": "Ajio Api", "13": "Amazon", "45111": "MYNTRA",
             "47460": "Myntra DressBerry CC", "98": "Shop <A&B>", "97": "Meesho", "99": "Nykaa Fashion"}
    rates = ('{"Myntra": {"commission": 20, "shipping": 60}, "Myntra DBCC": {"commission": "25", "shipping": 70.5}, '
             '"Flipkart": {"commission": 22}, "Ajio": {}, "AMAZON": {"shipping": 45}, '
             '"Shop": {"commission": 10, "shipping": 5}, "shop": {"commission": 50, "shipping": 50}}')
    note = "## Plan\n1. Push **Flipkart** (Rs 2.63L)\n2. Fix Ajio & check stock"
    mis_case("mis", date(2026, 12, 2), lines, names, rates, note)
    march = [line("11", date(2026, 2, 28), 10, 5000.0), line("12", date(2026, 1, 31), 7, 3500.0),
             line("11", date(2026, 3, 1), 99, 99.0)]
    mis_case("mis_norates", date(2026, 12, 2), march, names, "{bad json", RuntimeError("model down"), day="2026-03-15")
    mis_case("mis_empty", date(2026, 1, 2), [], names, None, "")


def inv_push_case(name: str, channels: list[dict], errors: dict[str, str], skip: str = "", dry: bool = False) -> None:
    """One whole inventory push run on a fake OMSGuru: its channel list and the channels whose push fails."""
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.inv_push import pipeline as p

    class Oms:
        def channels(self):
            return [dict(c) for c in channels]

        def push_inventory(self, cid):
            if cid in errors:
                raise RuntimeError(errors[cid])
            return ""
    clients.omsguru = Oms
    telegram.send = lambda *a, **k: None
    os.environ.pop("INV_PUSH_SKIP", None)
    if skip:
        os.environ["INV_PUSH_SKIP"] = skip
    try:
        p.run(Namespace(retry_failed=False, dry_run=dry, no_telegram=True))
    except RuntimeError as exc:
        print("run stopped:", exc)
    finally:
        os.environ.pop("INV_PUSH_SKIP", None)
    save(rust_shadow.rec(), name)


def inv_push() -> None:
    """Inventory push: sync off and skipped channels left out, a channel with no name, two failures (one long, one
    with HTML characters); every push fine; a dry run; no channel left to push."""
    chans = [{"id": "45111", "name": "Myntra PPMP", "channel": "Myntra", "inventory_sync": True},
             {"id": "47460", "name": "", "channel": "Myntra", "inventory_sync": True},
             {"id": "11", "name": "Flipkart Bindal", "channel": "Flipkart", "inventory_sync": False},
             {"id": "12", "name": "Ajio <B&B>", "channel": "Ajio", "inventory_sync": True},
             {"id": "13", "name": "Amazon", "channel": "Amazon", "inventory_sync": True}]
    inv_push_case("inv_push", chans, {"12": "HTTP 500 <html>" + "x" * 300, "47460": "token & session expired"},
                  skip="13")
    inv_push_case("inv_push_ok", chans, {})
    inv_push_case("inv_push_dry", chans, {}, dry=True)
    inv_push_case("inv_push_none", chans, {}, skip="45111,47460,12,13")


class FailedTab:
    """OMSGuru's Channel Listings > Failed tab in memory, one queue of listing ids per warehouse, `size` rows a page.

    A retry takes the posted ids off the queue except `sticky` ones (they fail again and come back on top of page 1);
    `lag`: a retry leaves the queue only after the next page read (the pager outlives the queue); `arrive`: after
    that many retries these new failures join the queue; `on_404`: per 404 served, "clear" (OMSGuru finished the
    queue) or ids that newly failed (on top); `refuse_from`: from that retry on the answer is HTTP 500; `notice`: the
    retry's page ("ok", "both" with a site-wide alert, "none", "other"); `page_status`: {page: HTTP status, or a list
    used up one per read}; `odd`: what else is off on every page (count, method, command, rows, box, alert)."""

    def __init__(self, queues: dict, size: int = 3, sticky=(), lag: bool = False, arrive: dict | None = None,
                 on_404=(), refuse_from: int = 0, notice: str = "ok", page_status: dict | None = None, odd=()):
        self.queues = {w: list(q) for w, q in queues.items()}
        self.size, self.sticky, self.lag = size, set(sticky), lag
        self.arrive, self.on_404, self.refuse_from, self.notice = dict(arrive or {}), list(on_404), refuse_from, notice
        self.page_status, self.odd = {k: (list(v) if isinstance(v, list) else v) for k, v in (page_status or {}).items()}, set(odd)
        self.wh, self.pending, self.posts, self.timeout = None, [], 0, 60

    def warehouses(self):
        return {w: f"Warehouse {w}" for w in self.queues}

    def set_warehouse(self, w):
        self.wh = w

    def _settle(self):
        q = self.queues[self.wh]
        for i in self.pending:
            if i in q:
                q.remove(i)
        self.pending = []

    def _pages(self) -> int:
        return max(1, -(-len(self.queues[self.wh]) // self.size))

    def _html(self, page: int) -> str:
        from ultron.workings.inv_push.failed import ACTION, COMMAND, FIELD
        q = self.queues[self.wh]
        rows = q[(page - 1) * self.size:page * self.size]
        shown = "" if "count" in self.odd else f"<p>Showing {len(rows)} records out of {len(q):,} total</p>"
        alert = '<div class="alert alert-info">Planned maintenance on Sunday</div>' if "alert" in self.odd else ""
        method = "get" if "method" in self.odd else "POST"
        command = "Retry Selected" if "command" in self.odd else COMMAND
        name = "data[Listing][id][]" if "rows" in self.odd else FIELD
        boxes = "".join(f'<tr><td><input type="checkbox" class="channel_listings_cb_select" name="{name}" '
                        f'value="{i}"></td><td>SKU-{i}</td><td>May 2, 2026 1:00:00 PM: qty not synced</td></tr>'
                        for i in rows)
        if "box" in self.odd:
            boxes = '<tr><td><input type="checkbox" class="channel_listings_cb_select" id="all"></td></tr>' + boxes
        pager = "".join(f'<a href="/channel_listings/failed/page:{k}">{k}</a>'
                        for k in range(1, self._pages() + 1) if k != page)
        return (f"<html><body>{alert}<h3>Failed Listings</h3>{shown}"
                f'<form action="{ACTION}" method="{method}" id="ChannelListingsFailed">'
                '<input type="hidden" name="_method" value="POST">'
                '<input type="hidden" name="data[_Token][key]" value="tok-91c2">'
                f'<input type="hidden" name="data[Click][command]" value="{command}">'
                '<input type="submit" name="submit_btn">'
                f'<table>{boxes}</table></form><div class="paging">{pager}</div></body></html>')

    @staticmethod
    def _response(status: int, url: str, text: str = ""):
        import httpx
        return httpx.Response(status, text=text, request=httpx.Request("GET", url))

    def get(self, url, **kw):
        assert url.endswith("/channel_listings/failed"), url
        out = self._response(200, url, self._html(1))
        if self.lag:
            self._settle()
        return out

    def get_page(self, url):
        page = int(url.rsplit(":", 1)[1])
        status = self.page_status.get(page)
        if isinstance(status, list):
            status = status.pop(0) if status else None
        if status is None and page > self._pages():
            status = 404
        if status == 404 and self.on_404:
            action = self.on_404.pop(0)
            if action == "clear":
                self.queues[self.wh].clear()
            elif action:
                self.queues[self.wh][:0] = action
        if status:
            return self._response(status, url, "<html>Not found</html>" if status == 404 else "<html>Error</html>")
        out = self._response(200, url, self._html(page))
        if self.lag:
            self._settle()
        return out

    def post(self, url, data=None, **kw):
        from ultron.workings.inv_push.failed import FIELD
        self.posts += 1
        ids = data[FIELD]
        q = self.queues[self.wh]
        if self.refuse_from and self.posts >= self.refuse_from:
            return self._response(500, url, "<html><body><div class=\"alert\">Something went wrong</div></body></html>")
        gone = [i for i in ids if i not in self.sticky]
        for i in ids:
            if i in self.sticky and i in q:        # failed again: back on top of the queue
                q.remove(i)
                q.insert(0, i)
        if self.lag:
            self.pending += gone
        else:
            for i in gone:
                q.remove(i)
        q += self.arrive.pop(self.posts, [])
        ok = ('<div id="flashMessage" class="message">Selected listings Marked to retry inventory push '
              'successfully.</div>')
        msg = {"ok": ok, "none": "", "both": '<div class="alert alert-info">Planned maintenance on Sunday</div>' + ok,
               "other": '<div class="alert alert-danger">Session about to expire</div>'}[self.notice]
        return self._response(200, url, f"<html><body>{msg}</body></html>")


def inv_retry_case(name: str, tab: FailedTab, dry: bool = False) -> None:
    """One whole failed listing retry (`run.py inv-push --retry-failed`) on a fake Failed tab."""
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow
    from ultron.workings.inv_push import pipeline as p

    class Session:
        def get(self, url, **kw):
            return tab.get_page(url)

        def post(self, url, **kw):
            return tab.post(url, **kw)
    tab.s = Session()
    clients.omsguru = lambda: tab
    try:
        p.run(Namespace(retry_failed=True, dry_run=dry, no_telegram=True))
    except Exception as exc:  # noqa: BLE001 - the golden keeps the stop
        print("run stopped:", type(exc).__name__, exc)
    save(rust_shadow.rec(), name)


def inv_retry() -> None:
    """Failed listing retry: two warehouses (one empty); retried rows that fail again and fill page 1; rows that
    leave the queue only after the next read (the walk skips the rows that moved up) and new failures; the pager
    outliving the queue (404: the queue done, new failures on page 1, one page left, the pages walked again, lost);
    a dry run over 1,000+ rows; every stop (no warehouse, no count, a GET form, a changed command, a non-digit id,
    rows unreadable, a box with no value, an unconfirmed retry, a site-wide notice only, a refused retry after some
    were accepted, HTTP 500 on a page)."""
    ids = [str(9100 + i) for i in range(11)]
    inv_retry_case("inv_retry", FailedTab({"1": ids, "2": []}, size=3, sticky={"9101", "9105"}, notice="both"))
    inv_retry_case("inv_retry_lag", FailedTab({"1": ids[:8]}, size=3, lag=True, arrive={2: ["9300", "9301"]}))
    inv_retry_case("inv_retry_done", FailedTab({"1": ids[:6]}, size=3, sticky=set(ids[:3]), on_404=["clear"]))
    inv_retry_case("inv_retry_new", FailedTab({"1": ids[:5]}, size=3, sticky=set(ids[:3]), on_404=[["9300"]]))
    inv_retry_case("inv_retry_last", FailedTab({"1": ids[:5], "4": ids[5:]}, size=3, sticky=set(ids[:3])))
    inv_retry_case("inv_retry_rewalk", FailedTab({"1": ids[:9]}, size=3, sticky=set(ids[:6]), page_status={3: [404]}))
    inv_retry_case("inv_retry_lost", FailedTab({"1": ids[:7]}, size=3, sticky=set(ids[:7]), page_status={3: 404}))
    inv_retry_case("inv_retry_dry", FailedTab({"1": [str(100000 + i) for i in range(1003)], "2": ids}, size=250),
                   dry=True)
    inv_retry_case("inv_retry_none", FailedTab({}))
    inv_retry_case("inv_retry_no_count", FailedTab({"1": ids}, odd={"count"}))
    inv_retry_case("inv_retry_get_form", FailedTab({"1": ids}, odd={"method"}))
    inv_retry_case("inv_retry_command", FailedTab({"1": ids}, odd={"command"}))
    inv_retry_case("inv_retry_not_digit", FailedTab({"1": ["9100", "91O1"] + ids[2:]}))
    inv_retry_case("inv_retry_unread", FailedTab({"1": ids}, odd={"rows"}))
    inv_retry_case("inv_retry_box", FailedTab({"1": ids[:5]}, size=3, sticky=set(ids[:3]), odd={"box"}))
    inv_retry_case("inv_retry_unconfirmed", FailedTab({"1": ids}, notice="none"))
    inv_retry_case("inv_retry_alert", FailedTab({"1": ids}, notice="other", odd={"alert"}))
    inv_retry_case("inv_retry_refused", FailedTab({"1": ids[:4], "2": ids[4:]}, size=3, refuse_from=3))
    inv_retry_case("inv_retry_http", FailedTab({"1": ids[:5]}, size=3, sticky=set(ids[:3]), page_status={2: 500}))

def csv_bytes(head: list[str], rows: list[list]) -> bytes:
    buf = io.StringIO()
    w = csv.writer(buf, lineterminator="\n")
    w.writerow(head)
    w.writerows(rows)
    return buf.getvalue().encode("utf-8")


LISTING_HEAD = ["Channel ID", "Channel Name", "Channel Listing SKU Code", "Channel Listing Id", "Product SkuCode",
                "Channel Listed Qty", "Channel Max Listed Qty", "Failure Reason", "Selling Price", "Sync Mode"]


def listings_case(name: str, now: datetime, channels: list[dict], inventories: dict, listing_rows: list[list],
                  failed_tab: list[dict], unmanaged: int, env: dict | None = None) -> None:
    """One whole listing health run on a fake OMSGuru: its channels, each warehouse's inventory export (rows of
    Item SkuCode, Qty), the mapped listings export (rows of LISTING_HEAD), the Failed tab and the UnManaged count."""
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.listings import pipeline as p

    class Oms:
        wh = None

        def channels(self):
            return [dict(c) for c in channels]

        def warehouses(self):
            return {w: f"Warehouse {w}" for w in inventories if w}

        def set_warehouse(self, w):
            self.wh = w

        def export_inventory(self, wait_minutes=12):
            return csv_bytes(["Item SkuCode", "Item Name", "Qty"], inventories[self.wh])

        def export_listings(self, wait_minutes=15):
            return csv_bytes(LISTING_HEAD, listing_rows)

        def failed_listings(self):
            return [dict(f) for f in failed_tab]

        def unmanaged_count(self):
            return unmanaged

    class Clock(datetime):
        @classmethod
        def now(cls, tz=None):
            return now
    clients.omsguru = Oms
    p.datetime = Clock
    telegram.send = lambda *a, **k: True
    telegram.send_document = lambda *a, **k: True
    old = {k: os.environ.get(k) for k in (env or {})}
    os.environ.update(env or {})
    try:
        p.run(Namespace(no_telegram=True))
    except Exception as exc:  # noqa: BLE001 - the golden keeps the stop
        print("run stopped:", type(exc).__name__, exc)
    finally:
        for k, v in old.items():
            os.environ.pop(k) if v is None else os.environ.__setitem__(k, v)
        p.datetime = datetime
    save(rust_shadow.rec(), name)


def listings() -> None:
    """Listing health: stock over two warehouses (a SKU in both, lower case and spaces, "1,200", "2.7", negative,
    NA and blank cells, an "NA" SKU); listings on sync-on and sync-off channels (prefixes to strip, a renamed channel,
    an id with spaces, no listing SKU code, neither code nor id, blank and rupee quantities, a fraction, capped at 0,
    no max), one channel + SKU listed three times out of order, failures recent and old, an abbreviated month, an
    hour past 12, an "N/A" failure, more than five reasons and a long one; the Failed tab and the UnManaged count;
    a report too long for one message (the Excel); an export with no listing; a clean run with no warehouse."""
    now = datetime(2026, 12, 15, 11, 30, 5)
    chans = [{"id": "45111", "name": "Myntra PPMP", "channel": "Myntra", "inventory_sync": True},
             {"id": "47460", "name": "", "channel": "Myntra", "inventory_sync": True},
             {"id": "11", "name": "Flipkart", "channel": "Flipkart", "inventory_sync": False},
             {"id": "12", "name": "Ajio", "channel": "Ajio", "inventory_sync": True}]
    inv = {"1": [["KURTA-AB-1-M", "Kurta", "4"], [" kurta-ab-1-l ", "Kurta", "1,200"], ["DRESS-RED", "Dress", "2.7"],
                 ["SET-9-FS", "Set", "-3"], ["TOP-7-XXL", "Top", "NA"], ["", "No SKU", "5"], ["nan", "x", "7"],
                 [" NA ", "x", "2"], ["COORD-1", "Coord", "₹ 6"]],
           "2": [["KURTA-AB-1-M", "Kurta", "3"], ["DRESS-BLUE", "Dress", "0"], ["SAREE-9", "Saree", "abc"],
                 ["DUPATTA-2", "Dupatta", "9"], ["SUIT-5", "Suit", "12"], ["COORD-2", "Coord", "6"]]}
    t = "December 14, 2026 10:05:00 PM"
    rows = [
        ["45111", "BINDAL EXPORTS LIMITED - Myntra PPMP", "PPMP-KURTA-M", "L1", "kurta-ab-1-m", "0", "", "", "999", "Auto"],
        [" 45111 ", "Myntra PPMP", "", "L2", "KURTA-AB-1-L", "1300", "-1", f"{t}: qty above stock", "999", "Auto"],
        ["47460", "Myntra DressBerry CC", "DB-DRESS", "L3", "DRESS-RED", "", "0", "", "", ""],
        ["47460", "Myntra DressBerry CC", "", "", "SET-9-FS", "₹ 4", "", "December 8, 2026 11:30:05 AM: Price missing",
         "", ""],
        ["47460", "Myntra DressBerry CC", "DB-COORD-A", "L5", "COORD-1", "0", "5", "N/A", "", ""],
        ["12", "BINDAL EXIM - Ajio", "AJ-COORD-B", "L6", "COORD-1", "2.5", "", "December 8, 2026 11:30:04 AM: too old",
         "", ""],
        ["12", "Ajio", "AJ-COORD-C", "L7", "COORD-1", "0", "", "Dec 14, 2026 1:00:00 PM: short month", "", ""],
        ["12", "Ajio", "AJ-SUIT", "L8", "SUIT-5", "0", "", "December 14, 2026 13:00:00 PM: hour past 12", "", ""],
        ["11", "Flipkart", "FK-SUIT", "L9", "SUIT-5", "0", "", f"{t}: not synced", "", ""],
        ["45111", "Myntra PPMP", "PPMP-DUP", "L10", "DUPATTA-2", "0", "", f"{t}:Channel token expired", "", ""],
        ["12", "Ajio", "AJ-COORD-D", "L11", "COORD-1", "0", "0", "December 15, 2026 9:00:00 AM:  Channel token expired",
         "", ""],
        ["45111", "Myntra PPMP", "PPMP-SAREE", "L12", "SAREE-9", "3", "", "December 15, 2026 1:15:00 AM: " + "x" * 90,
         "", ""],
        ["45111", "Myntra PPMP", "PPMP-TOP", "L13", "TOP-7-XXL", "1", "", "December 13, 2026 2:00:00 AM: style <b>",
         "", ""],
        ["45111", "Myntra PPMP", "PPMP-NEW", "L14", "NEW-1", "0", "", "December 12, 2026 2:00:00 PM: SKU not found",
         "", ""],
        ["12", "Ajio", "AJ-DRESS", "L15", "DRESS-BLUE", "1", "", "December 11, 2026 2:00:00 PM: Inactive listing", "", ""],
        ["47460", "Myntra DressBerry CC", "DB-SUIT", "L16", "SUIT-5", "0", "", "", "", ""],
        ["12", "Ajio", "AJ-COORD2", "L18", "COORD-2", "0", "", "", "", ""],
        ["12", "Ajio", "AJ-COORD-E", "L19", "coord-1", "0", "", "", "", ""],
        ["12", "Ajio", "AJ-COORD-F", "L20", "COORD-1 ", "0", "", "", "", ""],
    ]
    failed = [{"channel": "BINDAL EXPORTS LIMITED - Myntra PPMP", "listing": "L2", "listing_sku": "PPMP-K",
               "sku": "KURTA-AB-1-L", "qty": "1300", "failure": f"{t}: qty above stock & <more>"},
              {"channel": "Ajio Api", "listing": "L6", "listing_sku": "AJ", "sku": "COORD-1", "qty": "2",
               "failure": "Price missing " + "y" * 100}]
    listings_case("listings", now, chans, inv, rows, failed, 1234)
    big_inv = {"1": [[f"STYLE-{i:03d}-{s}", "x", str(i % 4)] for i in range(150) for s in ("S", "M")]}
    big_rows = [["45111", "Myntra PPMP", f"P-{i}-{s}", f"L{i}{s}", f"STYLE-{i:03d}-{s}", str((i * 7) % 5), "", "", "", ""]
                for i in range(150) for s in ("S", "M")]
    listings_case("listings_big", now, chans, big_inv, big_rows, [], 0, env={"LISTING_FAIL_DAYS": "3"})
    listings_case("listings_empty", now, chans, {"1": inv["1"]}, [], [], 0)
    listings_case("listings_clean", now, chans, {None: [["SUIT-5", "x", "2"]]},
                  [["45111", "Myntra PPMP", "P-S", "L1", "SUIT-5", "2", "", "", "", ""]], [], 0)


def labels_case(name: str, now: datetime, prints: list[dict], lines: list[dict], names: dict[str, str],
                env: dict | None = None) -> None:
    """One whole label check on a fake ERP (report 62's lines) and OMSGuru (its order lines and channel names)."""
    import ultron.workings.core.clients as clients
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.labels import pipeline as p

    class Erp:
        @classmethod
        def from_env(cls):
            return cls()

        def login(self):
            pass

        def report(self, report_id, headers, where=None):
            assert report_id == p.DISPATCH_REPORT
            return [{h: r.get(h) for h in headers.values()} for r in prints]

    class Clock(datetime):
        @classmethod
        def now(cls, tz=None):
            return now
    clients.omsguru = lambda: object()
    saved = p.Erp, p.order_lines
    p.Erp, p.datetime = Erp, Clock
    p.order_lines = lambda client, days: ([dict(x) for x in lines if x["day"] in days], dict(names))
    telegram.send = lambda *a, **k: True
    telegram.send_document = lambda *a, **k: True
    old = {k: os.environ.get(k) for k in (env or {})}
    os.environ.update(env or {})
    try:
        p.run(Namespace(no_telegram=True))
    except Exception as exc:  # noqa: BLE001 - the golden keeps the stop
        print("run stopped:", type(exc).__name__, exc)
    finally:
        for k, v in old.items():
            os.environ.pop(k) if v is None else os.environ.__setitem__(k, v)
        p.Erp, p.order_lines = saved
        p.datetime = datetime
    save(rust_shadow.rec(), name)


def labels() -> None:
    """Label check: an AWB printed twice (the earlier print kept), lower case and spaces, a numeric Order ID, no
    Order ID, no Created On, no packer, a packer name past 14 characters and one with HTML characters, prints before
    yesterday; OMSGuru lines cancelled three ways, not ready to ship (spaces and capitals), ready to ship with and
    without a print, older than LABEL_RTS_DAYS, without an AWB, an AWB on two lines (the last one counts), a channel
    named through the config and one OMSGuru does not name; a clean day; a list too long for one message; other
    settings at 12:05 AM."""
    def pr(awb, on, by="Ramesh"):
        return {"Voucher No.": "V1", "Voucher Date": on, "Order ID": awb, "Created By": by, "Created On": on,
                "SKU Code": "SKU", "Order Portal Name": "MYNTRA", "Barcode": "B"}

    def ln(awb, status, channel, day, hour=10):
        return {"day": day, "ordered": datetime(day.year, day.month, day.day, hour, 15), "channel": channel,
                "order": f"O-{awb}", "qty": 1, "status": status, "awb": awb, "skus": [], "value": 0.0, "sla": None,
                "packed": None}
    now = datetime(2026, 12, 15, 18, 0, 7)
    d = lambda n: date(2026, 12, 15 - n)  # noqa: E731
    names = {"45111": "BINDAL EXPORTS LIMITED - Myntra PPMP", "12": "Ajio Api", "13": "Amazon SmartConnect WI"}
    prints = [
        pr("MYSP0001", datetime(2026, 12, 14, 9, 30), "Ramesh"),
        pr(" mysp0001 ", datetime(2026, 12, 14, 8, 15), "Suresh Kumar Patel Jr"),
        pr("MYSP0002", datetime(2026, 12, 15, 11, 0), None),
        pr("FMPP0003", datetime(2026, 12, 15, 12, 0), "A&B <packer>"),
        pr(7001234, datetime(2026, 12, 15, 12, 5), "Ramesh"),
        pr(None, datetime(2026, 12, 15, 12, 6), "Ramesh"),
        pr("AJ0005", None, "Ramesh"),
        pr("AJ0006", datetime(2026, 12, 13, 17, 0), "Old Print"),
        pr("AJ0007", datetime(2026, 12, 15, 13, 0), "Suresh Kumar Patel Jr"),
        pr("AJ0008", datetime(2026, 12, 14, 0, 0), "Mahesh"),
        pr("AJ0009", datetime(2026, 12, 15, 14, 0), "Mahesh"),
    ]
    lines = [
        ln("MYSP0001", "Cancel Init", "45111", d(1)),
        ln("MYSP0002", " cancelled ", "45111", d(2)),
        ln("FMPP0003", " Packed ", "13", d(0)),
        ln("7001234", "NEW", "99", d(0)),
        ln("AJ0006", "Ready to ship", "12", d(2)),
        ln("AJ0007", "Ready to ship", "12", d(1)),
        ln("AJ0007", "CANCELLED BEFORE SHIPPING", "12", d(1), 11),
        ln("AJ0008", "Shipped", "12", d(3)),
        ln("AJ0010", "Ready To Ship", "12", d(3)),
        ln("AJ0011", "ready to ship ", "45111", d(0)),
        ln("AJ0012", "Ready to ship", "13", d(4)),
        ln("", "Ready to ship", "13", d(0)),
        ln("AJ0013", "processing", "99", d(1)),
        ln("AJ0009", "Pending", "45111", d(0)),
        ln("AJ0014", "Ready to ship", "99", d(13)),
    ]
    labels_case("labels", now, prints, lines, names)
    labels_case("labels_clean", now, [pr("AJ0006", datetime(2026, 12, 15, 9, 0))],
                [ln("AJ0006", "Shipped", "12", d(1))], names)
    big = [ln(f"AWB{i:05d}", "Ready to ship", ("12", "13", "45111")[i % 3], d(i % 3)) for i in range(260)]
    labels_case("labels_big", now, [pr("AWB00000", datetime(2026, 12, 15, 9, 0), "Ramesh")], big, names)
    labels_case("labels_settings", datetime(2026, 12, 15, 0, 5), prints, lines, names,
                env={"LABEL_RTS_DAYS": "1", "LABEL_ERP_DAYS": "2", "LABEL_ORDER_DAYS": "3"})


def ajio_ads_case(name: str, today: date, items: list[dict]) -> None:
    """One whole AJIO ads run: the SRM statement items (SRM field names); Drive, the dashboard and Telegram faked."""
    import ultron.workings.core.clients as clients
    from ultron.workings.ajio_ads import pipeline as p
    from ultron.workings.core import dashboard, rust_shadow, telegram

    class Today(date):
        @classmethod
        def today(cls):
            return today
    p.date = Today

    class Folder:
        def __init__(self, *a, **k):
            pass

        def subfolder(self, *a, **k):
            return self

        def children(self):
            return {}

        def put(self, *a, **k):
            return None
    p.DriveFolder = Folder

    class Srm:
        def statement(self, start, end):
            return [dict(x) for x in items]
    clients.srm = Srm
    dashboard.publish = lambda *a, **k: None
    telegram.send = lambda *a, **k: None
    telegram.send_document = lambda *a, **k: None
    old = {k: os.environ.get(k) for k in ("AJIO_ADS_FOLDER_ID", "STATEMENT_FROM", "AJIO_ADS_DIR")}
    os.environ["AJIO_ADS_FOLDER_ID"] = "golden"
    os.environ.pop("STATEMENT_FROM", None)
    try:
        p.run(Namespace(if_missing=False, no_upload=True, no_telegram=True))
    finally:
        for k, v in old.items():
            os.environ.pop(k, None)
            if v is not None:
                os.environ[k] = v
    save(rust_shadow.rec(), name)


def ajio_ads() -> None:
    """AJIO ads / TOT gap: G4 lines over several months (cents, an empty amount), TOT Mkt charges read from the
    narration's Roman month (with and without a space, a quote), a month with no charge, a charge for a month with
    no G4 (not shown), a charge over the G4 (ratio above 1), two vendors; a year of months with big amounts."""
    def item(dt, day, amount, text="", vendor="V100"):
        return {"DOC_TYPE": dt, "DOC_DATE": day, "amount": amount, "ITEM_TEXT": text, "VENDOR": vendor,
                "DOC_NO": "D1"}
    items = [item("G4", "05.01.2026", -125000.55), item("G4", "20.01.2026", -74999.45),
             item("G4", "11.02.2026", -98765.43), item("G4", "28.02.2026", None),
             item("G4", "03.03.2026", -5000), item("G4", "15.04.2026", -100.1, vendor="V200"),
             item("KR", "10.02.2026", 6000.01, "TOT Mkt Contrn_ I 26-NJ"),
             item("KR", "12.03.2026", 2962.97, "TOT Mkt Contrn_II26-NJ"),
             item("KR", "09.04.2026", 7500, "TOT Mkt Contrn_ III '26-NJ"),
             item("KR", "09.06.2026", 118.0, "TOT Mkt Contrn_ V 26-NJ"),
             item("RV", "09.06.2026", -42.0, "Payment cleared")]
    ajio_ads_case("ajio_ads", date(2026, 12, 3), items)
    roman = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII"]
    big = []
    for m in range(1, 13):
        big += [item("G4", f"{d:02d}.{m:02d}2025".replace("2025", ".2025"), -(1234567.89 * m + d * 1000.33))
                for d in (1, 9, 27)]
        big.append(item("KR", f"07.{m:02d}.2025", round(0.03 * 3700000 * m + m * 0.07, 2),
                        f"TOT Mkt Contrn_ {roman[m - 1]} 25-NJ"))
    ajio_ads_case("ajio_ads_year", date(2026, 1, 3), big)


AWB_TEXTS = [
    "", "   ", "RTO", "ShipmentRtoConfirmed", "RtoInitiated", "Marked RTO", "Return to Origin", "Returned to seller",
    "RVP Delivered", "Pickup Cancelled By Etailer", "Order cancelled as per the seller's instructions",
    "Cancelled by Ajio", "RPCancel", "RVPCancelledQCFail", "Shipment Lost", "Damaged in transit", "destroyed",
    "Pickup Unsuccessful", "Unsuccessful pickup - customer not available", "NotPicked", "QC Fail", "QCFail",
    "Customer failed the quality check", "Undelivered", "Not Delivered - door lock", "Delivery attempt failed",
    "Customer refused", "rejected by consignee", "NSL", "Out for Pickup", "OutForPickup", "Agent assigned",
    "Out for Delivery", "OFD", "OutForDelivery", "Reaching you today", "Near You", "with delivery agent",
    "Delivered", "Delivery done", "Shipment Delivered", "DLVD", "will be delivered by 29 August",
    "Expected delivery on 12 Dec", "In Transit", "IN_TRANSIT", "Dispatched", "Received at Surat hub",
    "returnReceived", "Reached destination", "Left facility", "Bagged", "Connected to Mumbai", "Shipped",
    "Arrived at hub", "Departed", "InScan", "Misrouted", "Detained at hub", "Held at customs", "Picked up",
    "PickDone", "Pickup done", "Collected", "Pending", "Manifested", "Data Received", "Shipment Created",
    "Order Confirmed", "Ready for pickup", "Pickup requested", "Awaiting pickup", "Rescheduled", "Reattempt",
    "Soft Data uploaded", "Contact Customer Service", "pickup scheduled", "shipment-rto", "Return pickup from customer",
    "back to origin", "cancelled at customer's request", "customer not responding", "pincode not serviceable",
    "address incorrect", "Cancelled by Shadowfax", "cancelled by Zara Store", "cancelled by system auto",
    "phone switched off", "premises closed", "closed as per client", "self collect", "Cancelled by etailer",
    "Ündelivered", "R1234567", "by the rider", "as per merchant", "refused by customer",
]


def awb() -> None:
    """The AWB tracker's rules (awb_tracker/models.py classify, detect_flow, finalize; attribution.py attribute) on
    made-up courier wording (rust: awb.rs): fixtures/golden/shadow/awb.json."""
    from ultron.workings.awb_tracker.attribution import attribute
    from ultron.workings.awb_tracker.models import TrackEvent, TrackResult, apply_flow, classify, detect_flow
    texts = AWB_TEXTS
    out = {"classify": [[t, classify(t)] for t in texts],
           "classify_two": [[a, b, classify(a, b)] for a, b in zip(texts, texts[7:] + texts[:7])],
           "flow": [[a, t, detect_flow(a, t)] for a, t in zip(["", "R1234567", "r123", "AB123"] * 30, texts)],
           "apply": [[st, fl, apply_flow(st, fl)] for st in ("PENDING", "DELIVERED", "CANCELLED", "OUT_FOR_PICKUP",
                                                              "RTO", "IN_TRANSIT") for fl in ("FORWARD", "RETURN")],
           "results": []}
    fields = ("awb", "partner", "ok", "status", "status_raw", "status_detail", "current_location", "last_update",
              "delivered_on", "reference_no", "flow", "cancelled_by", "cancel_reason")
    for i in range(len(texts)):
        ev = [TrackEvent(f"2026-12-{1 + (i + k) % 9:02d}T{(7 * k) % 24:02d}:00:00", texts[(i + 3 * k) % len(texts)],
                         ["Surat", "", "Mumbai Hub", "Return center"][k % 4], texts[(i * 5 + k) % len(texts)])
              for k in range(i % 5)]
        before = {"awb": ["AB100", "R9876543", "123456789012", ""][i % 4] + str(i), "partner": "Delhivery",
                  "ok": i % 6 != 0, "status": "UNKNOWN" if i % 7 else "CANCELLED",
                  "status_raw": texts[i] if i % 3 == 0 else "", "status_detail": texts[-i] if i % 4 == 1 else "",
                  "current_location": "", "last_update": "", "delivered_on": "", "reference_no": "",
                  "flow": "FORWARD" if i % 11 == 5 else "", "cancelled_by": "", "cancel_reason": "",
                  "events": [[e.timestamp, e.status, e.location, e.remark] for e in ev]}
        r = TrackResult(**{k: before[k] for k in fields}, events=[TrackEvent(*e) for e in before["events"]])
        r.finalize()
        out["results"].append({"before": before, "after": {k: getattr(r, k) for k in fields},
                               "order": [[e.timestamp, e.status, e.location, e.remark] for e in r.events]})
    party = []
    for i, t in enumerate(texts):
        r = TrackResult(awb="A", partner="P", ok=True, status=["CANCELLED", "RTO", "UNDELIVERED", "PICKUP_FAILED",
                                                               "DELIVERED"][i % 5],
                        status_raw=t, status_detail=texts[(i * 7) % len(texts)],
                        events=[TrackEvent("2026-12-01T10:00:00", texts[(i + 1) % len(texts)], "",
                                           texts[(i + 2) % len(texts)])])
        party.append({"status": r.status, "status_raw": r.status_raw, "status_detail": r.status_detail,
                      "events": [[e.timestamp, e.status, e.location, e.remark] for e in r.events],
                      "party": list(attribute(r))})
    out["attribute"] = party
    (OUT / "awb.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


def vms_book(month_sheet: str = "NOV-26", groups=("TLPL", "MMRJ", "BOAT")) -> Path:
    """A made-up 'MYNTRA ORDER ID WISE VMS.xlsx' with one hand-made month sheet (no EXIM yet)."""
    import calendar
    from openpyxl import Workbook
    from ultron.workings.vms.workbook import sheet_month
    year, month = sheet_month(month_sheet)
    wb = Workbook()
    ws = wb.active
    ws.title = month_sheet
    ws["A1"] = date(year, month, 1)
    ws.cell(3, 1, "DATE")
    for g, code in enumerate([*groups, "TOTAL"]):
        col = 2 + 3 * g
        ws.cell(2, col, code)
        for k, head in enumerate(("ORDER COUNT", "VMS COUNT", "%")):
            ws.cell(3, col + k, head)
    days = calendar.monthrange(year, month)[1]
    for i in range(days):
        ws.cell(4 + i, 1, date(year, month, i + 1))
        for g in range(len(groups)):
            if i < 20:
                ws.cell(4 + i, 2 + 3 * g, 10 + i + g)
                ws.cell(4 + i, 3 + 3 * g, 8 + i)
    ws.cell(4 + days, 1, "TOTAL")
    wb.create_sheet("CODE")
    path = Path(tempfile.mkdtemp(prefix="vms_")) / "MYNTRA ORDER ID WISE VMS.xlsx"
    wb.save(path)
    return path


def vms_case(name: str, today: date, orders: list[tuple], scanned: set[str], listed, labels: dict[str, str],
             parcels: list[dict] | Exception, book: Path, args: dict | None = None) -> None:
    """One whole Myntra VMS run on a made-up workbook: OMSGuru's channel list (or an error) and Myntra orders
    (order, channel, awb, SLA text), the AWBs read from shipping labels, VMS's scanned AWBs, the ERP's packed lines
    (or an error); the Telegram texts are printed, nothing sent."""
    import polars as pl
    import ultron.workings.core.clients as clients
    from ultron.workings.core import dashboard, rust_shadow
    from ultron.workings.vms import erp_vms, pipeline as p
    from ultron.workings.vms.myntra import ROW_COLS

    class Oms:
        def channels(self):
            if isinstance(listed, Exception):
                raise listed
            return [dict(c) for c in listed]
    clients.omsguru = Oms

    def rows(client, start, end, chans, max_pages=80):
        data = [[o, c, "SHIPPED", "X", a, sla] for o, c, a, sla in orders]
        df = pl.DataFrame(data, schema={c: pl.Utf8 for c in ROW_COLS}, orient="row")
        return df.with_columns(pl.col("SLA").str.to_datetime("%B %d, %Y %I:%M:%S %p", strict=False).dt.date()
                               .alias("SLA Date"))

    def awbs(client, todo, workers=4):
        return {o: labels[o] for o in todo if labels.get(o)}, [f"{o}: no label" for o in todo if not labels.get(o)]

    class Vms:
        def __init__(self, username, password, timeout=60):
            self.username, self.password = "u", "p"

        def login(self):
            pass

        def scanned_awbs(self, start, end):
            return set(scanned)

    class Erp:
        @classmethod
        def from_env(cls):
            return cls()

        def login(self):
            pass

        def packed(self, portal, since):
            if isinstance(parcels, Exception):
                raise parcels
            return [dict(x) for x in parcels]
    for m in (p, erp_vms):
        m.list_rows, m.myntra_awbs, m.VmsClient = rows, awbs, Vms
        fixed_today(m, today)
    erp_vms.Erp = Erp
    dashboard.publish = lambda *a, **k: None
    os.environ["VMS_XLSX_PATH"] = str(book)
    os.environ.pop("VMS_DRIVE_FILE_ID", None)
    os.environ.pop("MYNTRA_CHANNELS", None)
    opts = {"days": 1, "from_date": None, "to_date": None, "only_no_vms": False, "snapshot": None,
            "erp_only": False, "no_erp": False, "no_drive": True, "no_telegram": True, **(args or {})}
    try:
        p.run(Namespace(**opts))
    except RuntimeError as exc:
        print("run stopped:", exc)
    finally:
        for m in (p, erp_vms):
            m.date = date
    save(rust_shadow.rec(), name)


def sms_catchup_case(name: str, argv: list[str], rows: list[list[str]], after: list[list[str]] | None,
                     links: dict[str, tuple], answers: dict[str, object], webapp: bool = True) -> None:
    """One run of scripts/phone/rework_sms.py with the SMS sheet (`rows`, then `after` when read again), each POD
    link's answer (status, bytes) or the error its download raises, and the web app's answer per SMS time (text, or
    an httpx error raised) faked; the clock fixed at 15 Dec 2026 1:05 PM."""
    import importlib.util

    import httpx
    from ultron.core import http as real_http
    from ultron.workings.core import rust_shadow, telegram
    spec = importlib.util.spec_from_file_location("rework_sms", RUST.parent / "scripts" / "phone" / "rework_sms.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)

    class Now(datetime):
        @classmethod
        def now(cls, tz=None):
            return datetime(2026, 12, 15, 13, 5, 7, 250000)

    class Answer:
        def __init__(self, status, content=b"", text=""):
            self.status_code, self.content, self.text = status, content, text

    class Http:
        FAILED = real_http.FAILED

        @staticmethod
        def get(url, **kw):
            got = links[url]
            if isinstance(got, BaseException):
                raise got
            return Answer(*got)

        @staticmethod
        def post(url, data, **kw):
            got = answers.get(data["time"], "ok")
            if isinstance(got, BaseException):
                raise got
            return Answer(200, text=got)

    class Page:
        def __init__(self, text):
            self.text = text

        def get_textpage(self):
            return self

        def get_text_range(self):
            return self.text

        def close(self):
            pass

    class Doc:
        """PDFium in memory: a PDF's pages are its lines after the header; "BROKEN" does not load."""
        def __init__(self, data):
            if b"BROKEN" in data:
                raise ValueError("Failed to load document (PDFium: Data format error). The file is damaged or is "
                                 "not a PDF at all.")
            self.pages = [Page(t) for t in data.decode().splitlines()[1:]]

        def __len__(self):
            return len(self.pages)

        def __getitem__(self, i):
            return self.pages[i]

        def close(self):
            pass

    reads = [rows, after]
    m.sms_rows = lambda: [list(r) for r in reads.pop(0)]
    m.http = Http
    fake_pdfium = type(sys)("pypdfium2")
    fake_pdfium.PdfDocument = Doc
    old_pdfium, sys.modules["pypdfium2"] = sys.modules.get("pypdfium2"), fake_pdfium
    old_clock, rust_shadow.datetime = rust_shadow.datetime, Now
    old_argv, sys.argv = sys.argv, ["rework_sms.py", *argv]
    telegram.send = lambda *a, **k: True
    for k, v in (("SMS_WEBAPP_URL", "https://script.example/exec"), ("SMS_WEBAPP_KEY", "k")):
        if webapp:
            os.environ[k] = v
        else:
            os.environ.pop(k, None)
    m.load_dotenv = lambda: None
    try:
        print(f"{name}: exit {m.main()}")
    except Exception as exc:  # noqa: BLE001 - a run that stops is a case too
        print(f"{name}: stopped ({type(exc).__name__})")
    finally:
        sys.argv, rust_shadow.datetime = old_argv, old_clock
        if old_pdfium is not None:
            sys.modules["pypdfium2"] = old_pdfium
        else:
            sys.modules.pop("pypdfium2", None)
        os.environ.pop("SMS_WEBAPP_URL", None)
        os.environ.pop("SMS_WEBAPP_KEY", None)
    del httpx
    save(rust_shadow.rec(), name)


def sms_catchup() -> None:
    """Returns SMS catch-up: the pending rows of the last 2 days (no note, an error, a POD missed for a passing reason
    but not an expired link), courier senders in any case, the SMS with nothing to file left out (\\bcode\\b, not
    barcode), short rows, equal times kept in sheet order; each download kind (PDF, HTML sheet after white space, an
    HTTP error, not a PDF, a PDF PDFium cannot read, an error with no text, a link with trailing `.,)`), the web app's
    answers (ok with white space, an error page, a long text, an httpx error), the notes read again (an error cut at
    100); more than 20 still failing; a run of every SMS since a day; the web app not set; nothing pending; a row the
    second read cannot take apart (the run stops)."""
    import httpx
    pdf = b"%PDF-1.4\nAWB 1490812345678\nAWB SF123456789\n"
    html = b"  \r\n<!DOCTYPE HTML><Html><body>POD SF99</body></Html>"
    rows = [
        ["1", "VM-SFXPOD", "Your OTP 4821 for return pickup", "2026-12-14 09:10:00", "SIM1", ""],
        ["2", "AD-DLHVRY", "POD https://dl.example/p/1.pdf for AWB 149", "2026-12-14 08:00:00", "SIM2",
         "error: timeout"],
        ["3", "VM-XpBees", "Return delivered, POD https://xb.example/h/7", "2026-12-14 08:00:00", "SIM1",
         "  POD not downloaded (timeout)  "],
        ["4", "VM-EKART", "POD https://ek.example/old", "2026-12-14 07:00:00", "SIM1", "POD not downloaded (HTTP 410)"],
        ["5", "VM-SFXIND", "Proof: https://sfx.example/p/9).", "2026-12-14 11:00:00", "SIM2", "POD not downloaded"],
        ["6", "JD-EKARTL", "Delivery code 77 https://ek.example/t", "2026-12-14 12:00:00", "SIM1",
         "POD not downloaded (link is not a PDF)"],
        ["7", "JD-EKARTL", "Delivery code 78 https://ek.example/u,", "2026-12-14 12:30:00", "SIM1",
         "POD not downloaded (Connection reset)"],
        ["8", "VM-SFXPOD", "picked up today by rider", "2026-12-14 13:00:00", "SIM1", ""],
        ["9", "VM-SFXPOD", "Your barcode 556 is ready", "2026-12-14 13:10:00", "SIM1", ""],
        ["10", "VM-SFXPOD", "OTP 1111", "2026-12-12 23:59:59", "SIM1", ""],
        ["11", "JM-HDFCBK", "OTP 2222 for card", "2026-12-14 14:00:00", "SIM1", ""],
        ["12", "VM-SFXPOD", "OTP 3333", "2026-12-14 15:00:00"],
        ["13", "VM-SFXPOD", "OTP 4444", "2026-12-14 15:00:00", "SIM2"],
        ["14", "VM-DLHVRY", "POD https://dl.example/p/broken", "2026-12-13 00:00:00", "SIM1", "error: 502"],
        ["15", "VM-DLHVRY", "POD https://dl.example/p/blank", "2026-12-14 16:00:00", "SIM1", "filed: 1 AWB"],
        ["16", "VM-DLHVRY", "POD https://dl.example/p/none", "2026-12-14 16:30:00", "SIM1", "\terror\n"],
        ["17", "VM-SFXPOD", "CODE 9", "2026-12-14 17:00:00", "SIM1", "POD not downloaded ()"],
    ]
    links = {"https://dl.example/p/1.pdf": (200, pdf), "https://xb.example/h/7": (200, html),
             "https://ek.example/old": (410, b""), "https://sfx.example/p/9": (500, b"<html>oops</html>"),
             "https://ek.example/t": (200, b"Tracking: delivered"),
             "https://ek.example/u": httpx.ConnectTimeout(""),
             "https://dl.example/p/broken": (200, b"%PDF-1.7 BROKEN"),
             "https://dl.example/p/none": (404, b"<html>gone</html>"),
             "https://dl.example/p/blank": (200, pdf)}
    answers = {"2026-12-14 09:10:00": "ok", "2026-12-14 08:00:00": "ok\n", "2026-12-14 11:00:00": "  ok ",
               "2026-12-14 12:00:00": "<!DOCTYPE html><html><head><title>Error</title></head><body>Script "
                                      "function not found: doPost</body></html>",
               "2026-12-14 12:30:00": httpx.ReadTimeout("read timed out"), "2026-12-14 15:00:00": "ok",
               "2026-12-13 00:00:00": " Bad key ", "2026-12-14 16:30:00": "ok",
               "2026-12-14 17:00:00": "duplicate"}
    after = [list(r) for r in rows]
    after[1][5] = "error: " + "Drive quota exceeded for RETURN PODS " * 5
    after[2][5] = "filed: 1 AWB"
    after[9][5] = "error: old"             # not worked again: never listed
    after[12] = after[12] + ["error <AWB> & SIM"]
    after.append(["18", "VM-SFXPOD", "OTP 4821 new", "2026-12-15 09:00:00", "SIM1", "error: new"])
    sms_catchup_case("sms_catchup", ["--pending", "--days", "2", "--no-telegram"], rows, after, links, answers)
    many = [[str(i), "VM-SFXPOD", f"OTP {1000 + i}", f"2026-12-15 {i // 60:02d}:{i % 60:02d}:00", "SIM1", ""]
            for i in range(23)]
    sms_catchup_case("sms_catchup_many", ["--pending"], many, many, {},
                     {r[3]: f"error {i}" for i, r in enumerate(many)})
    sms_catchup_case("sms_catchup_all", ["--since", "2026-12-14", "--no-telegram"], rows, None, links, answers)
    sms_catchup_case("sms_catchup_unset", ["--pending"], rows, None, links, answers, webapp=False)
    sms_catchup_case("sms_catchup_none", ["--pending", "--days", "1"], [rows[3], rows[7], rows[8], rows[14]], None,
                     links, answers)
    short = [list(r) for r in rows[:2]] + [["19", "VM-SFXPOD"]]
    sms_catchup_case("sms_catchup_short", ["--pending", "--days", "3"], rows[:2], short, links, answers)


def _xlsx_bytes(sheets: dict[str, list[list]]) -> bytes:
    """An xlsx (openpyxl) of {sheet: rows}, as a portal would send it."""
    from openpyxl import Workbook
    wb = Workbook()
    wb.remove(wb.active)
    for title, rows in sheets.items():
        ws = wb.create_sheet(title)
        for r in rows:
            ws.append(r)
    buf = io.BytesIO()
    wb.save(buf)
    return buf.getvalue()


def portal_reports_case(name: str, today: date, argv: dict, myntra: dict, ajio: dict, srm_rows, flipkart: dict,
                        oms_names: dict, oms_lines, drive: dict | None = None) -> None:
    """One whole portal reports run (pipeline.run) with every portal faked: Myntra's answers by (account, kind), AJIO's
    by kind, the SRM statement's lines, Flipkart's by report (or (report, first, last) for a part), OMSGuru's channel
    names and order lines; an answer that is an exception is raised. Drive PORTAL REPORTS is in memory (`drive`: names
    already there); the day is fixed."""
    from ultron.portals import omsguru_orders
    from ultron.workings.core import clients, rust_shadow, telegram
    from ultron.workings.core import portal_reports as pr
    from ultron.workings.myntra_spf import payments as mpay
    from ultron.workings.portal_monthly import pipeline as p
    from ultron.workings.portals import myntra as mp
    from ultron.workings.portals import srm
    from ultron.workings.return_analysis import sources

    def answer(got):
        if isinstance(got, BaseException):
            raise got
        return got

    class Day(date):
        @classmethod
        def today(cls):
            return today

    class Portal:
        def __init__(self, account):
            self.account = account

        def ensure(self, report_id, first, last):
            return {"id": f"{self.account}-{report_id}", "reportId": report_id}

        def jobs(self, n):
            return []

        def schedule(self, first, last, report_id):
            return {"id": f"{self.account}-{report_id}-new", "reportId": report_id}

        def collect_or_regenerate(self, job, wait):
            kind = "sale" if job["reportId"] == mp.REPORT_ID else "return"
            return answer(myntra[(self.account, kind)])

        def cookies(self):
            return []

    def account_payments(portal, first, last, path):
        path.write_bytes(answer(myntra[(portal.account, "payment")]))
        return {"payouts": 1}

    class Ajio:
        def order_report(self, first, last):
            return answer(ajio["sale"])

        def rtv_report(self, first, last):
            return answer(ajio["return"])

    class Srm:
        def statement(self, first, last):
            return answer(srm_rows)

    class Flipkart:
        def report(self, report, first, last, wait, made_from=None):
            return answer(flipkart.get((report, first, last), flipkart.get(report)))

    class Folder:
        def children(self):
            return {n: {"id": n} for n in (drive or {}).get("names", [])}

        def put(self, src, mime=""):
            return "id"

    fakes = [(p, "date", Day), (sources, "myntra_portal", Portal), (mp, "save_to_worker", lambda *a, **k: True),
             (mpay, "account_payments", account_payments), (clients, "ajio", Ajio), (clients, "srm", Srm),
             (clients, "flipkart", Flipkart), (sources, "flipkart_client", Flipkart),
             (srm, "payment_rows", lambda items: list(items)), (clients, "omsguru", lambda warehouse=False: object()),
             (omsguru_orders, "channel_names", lambda client: dict(oms_names)),
             (omsguru_orders, "order_lines_range", lambda client, first, last, wanted: answer(oms_lines)),
             (pr, "month_folder", lambda portal, month, create=False: Folder()),
             (pr, "_trash", lambda folder, file_id, n: None), (telegram, "send", lambda *a, **k: True)]
    real = [(obj, attr, getattr(obj, attr)) for obj, attr, _ in fakes]
    for obj, attr, fake in fakes:
        setattr(obj, attr, fake)
    args = Namespace(**{"month": "", "from_month": "", "to_month": "", "portals": "", "kinds": "", "fresh": False,
                        "no_upload": False, "no_telegram": True, **argv})
    try:
        print(f"{name}: exit {p.run(args)}")
    except Exception as exc:  # noqa: BLE001 - a run that stops is a case too
        print(f"{name}: stopped ({exc})")
    finally:
        for obj, attr, value in real:       # the later cases see the real modules
            setattr(obj, attr, value)
        p.FRESH_FROM = None
    save(rust_shadow.rec(), name)


def portal_reports() -> None:
    """Portal reports: the 2nd's run (every portal: a Myntra file with no or an upper-case suffix, a header-only
    payment file, errors of two lines, with no text and starting with a line break; AJIO's Help sheet and a blank row;
    no SRM line; Flipkart's Orders stopping short, asked again in 3 parts and still short (PARTIAL), the Sales Report
    refused and the archive asked; OMSGuru with no Flipkart channel); the 15th's fresh test run (--portals and --kinds
    with spaces and capitals, Orders whole, a PARTIAL file already in Drive); a 3-month Myntra back-fill (no data,
    HTML characters in an error); a back-fill into a month not over (the run stops); a month given (Orders without
    order_date, an empty Sales Report and its archive); Flipkart failing everywhere (a part failing after 2 asks)."""
    csv3 = b"order id,created on,sku\n1,2026-11-03,A\n2,2026-11-09,B\n\n3,2026-11-30,C\n"
    head_only = b"payout id,amount\n"
    oct_ = [["order_item_id", "order_date", "sku"]]

    def orders(*days):
        return _xlsx_bytes({"Orders": oct_ + [[f"OI{i}", d, f"S{i}"] for i, d in enumerate(days)],
                            "Help": [["about"], ["the report"]]})
    nov = date(2026, 11, 1)
    month_file = orders("2026-11-01 10:00:00", " 2026-11-05T09:00:00", "2026-11-20", "2026-11-28 23:59:59",
                        "not a date", None)
    flipkart = {"Orders": ("Orders_Report.xlsx", month_file),
                ("Orders", nov, date(2026, 11, 11)): ("p1.xlsx", orders("2026-11-01 10:00:00", "2026-11-05 09:00:00")),
                ("Orders", date(2026, 11, 12), date(2026, 11, 22)): ("p2.xlsx", orders("2026-11-20 08:00:00",
                                                                                     "2026-11-21 08:00:00")),
                ("Orders", date(2026, 11, 23), date(2026, 11, 30)): ("p3.xlsx", orders(
                    "2026-11-28 23:59:59", "2026-11-29 07:00:00", "2026-12-01 01:00:00")),
                "Settled Transactions": ("Settled.XLSX", _xlsx_bytes({"Orders": [["id"], ["T1"], ["T2"]]})),
                "Sales Report": RuntimeError("HTTP 500 from Flipkart\n<html>error</html>"),
                "Sales Report Archived": ("sales_archived", _xlsx_bytes({"Sales Report": [["id"], ["X1"]]}))}
    myntra = {("MAIN", "sale"): ("Seller_Orders_Report_4.csv", csv3), ("MAIN", "payment"): csv3,
              ("DBCC", "sale"): ("report", csv3), ("DBCC", "payment"): head_only,
              ("FMCC", "sale"): RuntimeError("Report 4 failed on the portal\nsecond line"),
              ("FMCC", "payment"): RuntimeError(""),
              ("EXIM", "sale"): ("x.CSV", csv3), ("EXIM", "payment"): ValueError("\nstarts with a line break")}
    ajio = {"sale": _xlsx_bytes({"Help": [["h"], ["x"], ["y"], ["z"]], "Orders": [["a", "b"], ["1", "2"], ["3", None]]}),
            "return": _xlsx_bytes({"RTV": [["a", "b"], [None, ""]]})}
    oms_names = {"101": "Bindal - Ajio Api", "102": "Bindal - AJIO", "103": "Bindal - Flipkart - Old", "104": "Myntra"}
    oms_lines = [{"day": "2026-11-02", "channel": "101", "order": "O1", "skus": [("sku1", 1)], "qty": 1,
                  "status": " Delivered ", "value": 499.0}]
    portal_reports_case("portal_reports", date(2026, 12, 2), {}, myntra, ajio, [], flipkart, oms_names, oms_lines,
                        drive={"names": ["AJIO ORDER REPORT NOV-26.xlsx"]})

    whole = dict(flipkart)
    whole["Orders"] = ("Orders.xlsx", orders("2026-11-01 00:00:01", "2026-11-30T21:00:00", "2026-11-15"))
    pay_row = {k: f"{k.lower()} 1" for k in ("DT", "REFERENCE", "VENDORCODE", "DOCDATE", "DOCNO", "PONO", "FISCALYEAR",
                                              "AMOUNT", "DUEDATE", "CLEARINGDOC", "CLEARINGDOCUMENTDATE", "TEXT", "TYPE",
                                              "INVOICE REFERENCE NUMBER")}
    portal_reports_case("portal_reports_fresh", date(2026, 12, 15),
                        {"fresh": True, "no_upload": True, "portals": " flipkart , Ajio,,", "kinds": "sale, PAYMENT"},
                        myntra, ajio, [pay_row], whole, oms_names, oms_lines,
                        drive={"names": ["FLIPKART ORDER REPORT NOV-26 PARTIAL.xlsx"]})

    back = {}
    for acc in ("MAIN", "DBCC", "FMCC", "EXIM"):
        back[(acc, "sale")] = ("Seller_Orders_Report.csv", csv3)
        back[(acc, "return")] = ("Seller_Returns_Report.csv", csv3 if acc != "DBCC" else head_only)
    back[("FMCC", "return")] = RuntimeError("job <12> failed & was not made again")
    portal_reports_case("portal_reports_backfill", date(2026, 12, 2),
                        {"from_month": "2026-09", "to_month": "2026-11", "portals": "myntra", "kinds": "sale,return"},
                        back, ajio, [], flipkart, oms_names, oms_lines)
    portal_reports_case("portal_reports_not_over", date(2026, 12, 2),
                        {"from_month": "2026-11", "to_month": "2026-12", "portals": "AJIO", "kinds": "sale"},
                        myntra, ajio, [], flipkart, oms_names, oms_lines)

    oct_flip = {"Orders": ("Orders.xlsx", _xlsx_bytes({"Orders": [["order_item_id", "sku"], ["1", "A"]]})),
                "Sales Report": ("Sales.xlsx", _xlsx_bytes({"Sales Report": [["id"]]})),
                "Sales Report Archived": ("Sales_Archived.xlsx", _xlsx_bytes({"Sales Report": [["id"], ["Z9"]]}))}
    portal_reports_case("portal_reports_month", date(2026, 12, 2),
                        {"month": "2026-10", "portals": "FLIPKART", "kinds": "sale,sales", "no_upload": True},
                        myntra, ajio, [], oct_flip, oms_names, oms_lines)

    dec = date(2026, 12, 1)
    failing = {"Orders": ("Orders.xlsx", orders("2026-12-01 10:00:00", "2026-12-20 10:00:00")),
               ("Orders", dec, date(2026, 12, 11)): ("p1.xlsx", orders("2026-12-01 10:00:00")),
               ("Orders", date(2026, 12, 12), date(2026, 12, 22)): RuntimeError("Flipkart refused the range"),
               "Settled Transactions": RuntimeError("HTTP 502"),
               "Sales Report": ("Sales.xlsx", _xlsx_bytes({"Sales Report": [["id"]]})),
               "Sales Report Archived": RuntimeError("Sales Report Archived: no such report")}
    portal_reports_case("portal_reports_flipkart_fail", date(2027, 1, 2), {"portals": "FLIPKART"}, myntra, ajio, [],
                        failing, {"104": "Bindal - Flipkart"}, RuntimeError("OMSGuru order list: HTTP 500"))


def vms() -> None:
    """Myntra VMS: four accounts plus a new one OMSGuru lists (MYNTRA NEWCO -> NEWCO), one with MAIN's login (not
    new); Shadowfax orders whose Myntra AWB comes from the label (one label unreadable), orders on gap days of the
    month sheet, an order with no AWB; the ERP's parcels (several SKU lines, one packed twice, one OMSGuru does not
    know, a line with no date); the channel list failing and the ERP failing; ERP vs VMS only; no Myntra order at all (the SLA part fails, the ERP
    part still goes out)."""
    today = date(2026, 12, 15)

    def sla(day: int, month: str = "December") -> str:
        return f"{month} {day:02d}, 2026 03:00:00 PM"
    listed = [{"id": "45111", "channel": "Myntra PPMP", "account": "main@x"},
              {"id": "47460", "channel": "Myntra MMRJ", "account": "mmrj@x"},
              {"id": "70001", "channel": "MYNTRA NEWCO & SONS", "account": "new@x"},
              {"id": "70002", "channel": "Myntra PPMP 2", "account": "MAIN@x"},
              {"id": "11", "channel": "Flipkart", "account": "fk@x"}]
    orders = []
    chans = ["45111", "47460", "49234", "64106", "70001", "70002"]
    for i in range(80):
        ch = chans[i % len(chans)]
        awb = f"MYSP{100000 + i}" if i % 4 else f"SF{9000 + i}"
        if i % 17 == 3:
            awb = ""
        day = [15, 14, 13, 2, 1][i % 5]
        orders.append((f"O{i:03d}", ch, awb, sla(day) if i % 23 else sla(30, "November")))
    labels = {f"O{i:03d}": f"MYXP{200000 + i}" for i in range(80) if i % 8 != 4}
    scanned = {f"MYSP{100000 + i}" for i in range(80) if i % 3} | {f"MYXP{200000 + i}" for i in range(0, 80, 2)} \
        | {"SF9008"}
    when = lambda d, h=10: datetime(2026, 12, d, h, 0)
    parcels = [{"Order ID": f"mysp{100000 + i}", "Voucher Date": when(14 + i % 2, 9 + i % 5), "Created By": f"pk{i % 3}",
                "Voucher No.": f"V{i}", "SKU Code": f"SKU-{i % 4}"} for i in range(40)]
    parcels += [{"Order ID": "MYSP100001", "Voucher Date": when(15, 8), "Created By": "pk9", "Voucher No.": "V99",
                 "SKU Code": "SKU-X"},
                {"Order ID": "MYZZ999999", "Voucher Date": when(15), "Created By": "pk1", "Voucher No.": "V100",
                 "SKU Code": "SKU-Z"},
                {"Order ID": "MYZZ999998", "Voucher Date": "15-12-2026", "Created By": "pk1", "Voucher No.": "V101",
                 "SKU Code": "SKU-Z"},
                {"Order ID": "", "Voucher Date": when(15), "Created By": "pk1", "Voucher No.": "V102", "SKU Code": ""}]
    vms_case("vms", today, orders, scanned, listed, labels, parcels, vms_book())
    vms_case("vms_nolist", today, orders, scanned, RuntimeError("OMSGuru down"), labels,
             RuntimeError("ERP login failed"), vms_book(), {"days": 2})
    vms_case("vms_erp_only", today, orders, scanned, listed, labels, parcels, vms_book(), {"erp_only": True})
    vms_case("vms_no_orders", today, [], scanned, listed, labels, parcels, vms_book(), {"no_erp": False})


MASTER_SKUS = [
    "", "   ", "FYR1-TOP-FK-A33-M", "MUR2-KU-3-L", "FSH2-1-M", "fyr1-dress-2", "E-18-PINK-M", "I-14-ROYAL-BLUE-M", "FSH-ZI-1-K21-K21-L", "SER-KURTI-A-167-S-S", "SER-4-4-L", "SER-4-1-L",
    "M-SER-DRESS-12-XL", "M-FSH-TOP-3-M", "FSH-E-36", "FSH-PANT-B-1-32", "PANT-B-1-30", "E-18 (NEW)-XS", "e_18_new_xs",
    "DB  CC – 7 — 2XL", "FS-1-M", "FS-KU-2-M", "SY-1-L", "SY-TOP-9-L", "NEW-DB-DRESS-3-S", "MUR-PARENT-SKU",
    "MUR-KU-4-SMALL", "MUR-KU-4-X-LARGE", "MUR-KU-4-EXTRA-SMALL", "MUR-KU-4-XX-LARGE", "AAY-KU-9-FREESIZE",
    "AAY-KU-9-FREE-SIZE", "AAY-KU-9-FREE SIZE", "KU9XL", "FSH-KU-A9XL", "FSH-KU-9XL", "HN-123-S", "HN-123-4-S",
    "LEA-OOS-1-M", "BSD-RED-M", "BSD-RED-RED-M", "RED-M", "*$FSH-TOP-1-M$*", "FSH-TOP-1-M.", "/FSH-TOP-1-M|",
    "FSH-TOP-1-M-PARENT", "FSH-TOP-1-M-SKU", "FSH-TOP-1-PARENT", "FSH-TOP-1-P", "FSH-FSH-TOP-1-M", "MTR-1-1-M",
    "ＦＳＨ－ＴＯＰ－１－Ｍ", "fsh top 1 m", "GTZ-JUMP-CC-1-N7-L", "NYK-DRESS-OFF-WHITE-M", "ANN-1-2-3-M", "MF-X-M",
    "LIEA-SET-4-3XL", "FWD-CROP-2-10XL", "SERN-K-1-60", "SERN-PANT-1-61", "SERN-PANT-1-60", "M-M-M-M", "MR",
    "123-456-M", "12.0", "SKU-1-M", "SHOPSY-SY-1-M", "DBCC-OUT-1-M", "FSHCC-TOP-1-XS", "LA-1-XS-L", "FAH-STOCK-M",
    "M-DB-1", "MU-KURTA-SET-S", "NEW-DB", "FSH-NAVY-M", "FSH-NAVY-BLUE-TOP-1-WHITE-XL", "Ser-Dress-12-Xl",
]
MASTER_TITLES = [
    "", "Fashfun Clothing Women Kurta", "SEREIN women top", "Routes by All About You Dress", "all about you top",
    "Here&Now Shirt", "Twenty Dresses by Nykaa Fashion Gown", "DressBerry x FWD crop", "Glitchez jeans", "Plain kurta",
    "Masalli Fashion - kurti", "  murcia   set", "LEIA dress", "Ann Springs top", "BAESD tee", "metronaut shirt",
]
MASTER_CHANNELS = ["Myntra PPMP", "AJIO Bindal", "amazon in", "Flipkart X", "Meesho", "Nykaa", "Snapdeal", "Shopsy",
                   "Limeroad", ""]


def master_sku() -> None:
    """The master sheet's SKU rules (master_sheet/legacy.py: normalize_text, parse_and_clean,
    parse_variant_before_parent, parent_family_base, raw_family, without_colour, ajio_style_code, canonical_brand,
    title_brand, prefix_brand, title_or_prefix_brand, input_portal; pipeline.py plain_style) on made-up seller SKUs
    (rust: master_sku.rs): fixtures/golden/shadow/master_sku.json."""
    from ultron.workings.master_sheet import legacy as L
    from ultron.workings.master_sheet.pipeline import plain_style

    def parsed(p):
        return None if p is None else [p.normalized, p.my_sku, p.size, list(p.removed_prefixes)]
    out = {"channels": MASTER_CHANNELS, "skus": [{"sku": s, "normalized": L.normalize_text(s), "parsed": parsed(L.parse_and_clean(s)),
                     "variant": parsed(L.parse_variant_before_parent(s)), "parent": L.parent_family_base(s),
                     "family": L.raw_family(s), "colourless": L.without_colour(L.normalize_text(s)),
                     "plain": plain_style(L.normalize_text(s)),
                     "brands": [L.prefix_brand(s, c) for c in MASTER_CHANNELS]} for s in MASTER_SKUS],
           "texts": [[v, L.text(v)] for v in (None, 12.0, 12.5, 7, "  a b  ", True)],
           "ajio": [[j, c, L.ajio_style_code(j, c)] for j in ("700637745001", "70063774", "70063774500A", " 700637745 ")
                    for c in ("Pink", "Royal Blue", "", " ")],
           "canonical": [[b, L.canonical_brand(b)] for b in ("fashfun", "FashFun  Clothing", " SEREIN ", "Unknown Co",
                                                             "here&now", "", "Twenty Dresses by Nykaa Fashion")],
           "titles": [[t, L.title_brand(t)] for t in MASTER_TITLES],
           "portals": [[c, L.input_portal(c)] for c in MASTER_CHANNELS],
           "title_or_prefix": [[t, s, c, list(L.title_or_prefix_brand(t, s, c))]
                               for t in MASTER_TITLES[:8] for s in MASTER_SKUS[2:40:3] for c in MASTER_CHANNELS[:3]]}
    (OUT / "master_sku.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


def ajio_master_rules() -> None:
    """The AJIO master engine's row rules (ajio_spf/master_engine.py: text, parse_date, same_sku, is_received,
    as_number, same_value, delivered_to_us, computed_values) on made-up return lines (rust: ajio_master.rs):
    fixtures/golden/shadow/ajio_master.json."""
    from ultron.workings.ajio_spf import master_engine as E
    today = date(2026, 12, 15)
    dates = [None, "", "2026-12-12", "2026-12-14", "2026-10-01", "2026-09-10", "2025-11-01", "2027-01-01",
             "Tue Dec 01 10:00:00 IST 2026", "Mon Dec 01 10:00:00 IST 2026", "December 05 2026 03:04:05 PM",
             "Dec 05 2026 03:04:05 am", "05-12-2026", "5/12/2026", "05.12.2026", "12/31/2026", "not a date", "  2026-11-30 "]
    values = [None, "", " ", "0", "-580.0", "580", 580, 580.0, 0, 1e-16, "abc", "BINDAL EXPORTS  LIMITED",
              "bindal exportslimited", True, "1e3", 1000, "8901234567890123", 8901234567890124.0, " 12 "]
    rows = []
    carriers = ["", "Return Delivered", "In Transit", "Pickup Cancelled by customer", "RETURN DELIVERED "]
    statuses = ["", "RETURN_DELIVERED", "return_processed", "CREDIT_NOTE_CREATED", "RETURN_IN_TRANSIT"]
    pickups = ["", "Not Picked Up", "picked", "PICKUP FAILED "]
    oms = ["", "Return Received", "received at wh", "Pending", None]
    manual = ["", "return received ", "RECD", None]
    for i in range(240):
        row = {"Return Created Date": dates[i % len(dates)],
               "Return Delivered Date": dates[(i * 7 + 3) % len(dates)] if i % 3 == 0 else None,
               "Delivery Challan Date": dates[(i * 5 + 1) % len(dates)] if i % 2 else "",
               "3PL Delivery Status": carriers[i % len(carriers)],
               "Return Status": statuses[(i // 2) % len(statuses)],
               "COURIER PICKUP": pickups[(i // 3) % len(pickups)],
               "OMSGURU STATUS": oms[(i // 5) % len(oms)],
               "MANUAL RETURN STATUS": manual[(i // 7) % len(manual)],
               "G4 PAYMENT": ["", "1200", 0, None, "-5"][i % 5],
               "IC REVERSE": ["", 0, "300", None][(i // 4) % 4],
               "Credit Note Acceptance date": [None, "", "2026-11-01"][(i // 11) % 3]}
        rows.append({"row": row, "out": E.computed_values(row.get, today)})
    out = {"today": today.isoformat(), "rows": rows,
           "texts": [[v, E.text(v)] for v in values],
           "dates": [[d, (lambda x: x.isoformat() if x else None)(E.parse_date(d))] for d in dates],
           "numbers": [[v, E.as_number(v)] for v in values],
           "same": [[a, b, d, E.same_value(a, b, d)] for a in values[::2] for b in values[1::2]
                    for d in (False, True)] + [[a, b, True, E.same_value(a, b, True)] for a in dates for b in dates[::3]],
           "received": [[v, E.is_received(v)] for v in ("RECD", "rec d", "1-NOT RECD", "Red", "return received", "", None,
                                                       "RETURN RECEIVED")],
           "same_sku": [[a, b, E.same_sku(a, b)] for a in ("LEA-COORD-1-M", "COORD-1-M", "", "XCOORD-1-M")
                        for b in ("COORD-1-M", "", "LEA-COORD-1-M", "1-M")]}
    (OUT / "ajio_master.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


def master_rows() -> None:
    """The master sheet's row rules (master_sheet/pipeline.py: drop_approved_prefixes, fill_from_omsguru, same_style,
    new_prefixes, same_design, remarks_of; legacy.py channel_label) on made-up MASTER DATA rows (rust:
    master_rows.rs): fixtures/golden/shadow/master_rows.json."""
    import copy
    from ultron.workings.master_sheet import legacy as L
    from ultron.workings.master_sheet import pipeline as P
    cols = list(L.MASTER_COLUMNS)

    def row(seller="", lid="", channel="", product="", my="", size="", final="", final_my="", design=""):
        r = [None] * len(cols)
        for name, v in (("Channel Listing SKU Code", seller), ("Channel Listing Id", lid), ("Channel Name", channel),
                        ("Product SkuCode (Reference Only)", product), ("MY SKU", my), ("SIZE SKU", size),
                        ("FINAL SKU", final), ("FINAL MY SKU", final_my), ("DESIGN-NO", design)):
            r[cols.index(name)] = v
        return r
    rows = [
        row("FYR1-TOP-FK-A33-M", "LST1", "Flipkart", "TOP-FK-A33-M", "FYR1-TOP-FK-A33", "FYR1-TOP-FK-A33-M", "", "", "D1"),
        row("FYR1-2-M", 101, "Myntra", "", "FYR1-2", "FYR1-2-M", "FYR1-2-M", "FYR1-2"),
        row("MUR2--X", 102, "myntra ppmp", "", "MUR2--X", "", "fsh2-KU-1-L", "fsh2-KU-1"),
        row("B0ASIN1", "B0ASIN1", "Amazon", "KU-1-L", "", "", "", ""),
        row("B0ASIN2", "B0ASIN2", "amazon smartconnect wi", "OUT OF STOCK", "", "", "", ""),
        row("B0ASIN3", "B0ASIN3", "Amazon", "ZZ-9-L", "", "", "", ""),
        row("KU-1-L", 103, "AJIO", "KU-1-L", "KU-1", "KU-1-L", "KU-1-L", "KU-1", "D9"),
        row("BT-NEW-M", 104, "AJIO", "BT-1-M", "BT-NEW", "BT-NEW-M", "BT-NEW-M", "BT-1", ""),
        row("BT-1-S", 105, "Myntra", "BT-1-S", "BT-1", "BT-1-S", "BT-1-S", "BT-1", "D2"),
        row("KU-1-XS-L", 106, "Myntra", "KU-1-XS-L", "KU-1-XS", "KU-1-XS-L", "", "", ""),
        row("JUMP-CC-1-N7-L", 107, "Nykaa Fashion", "", "JUMP-CC-1-N7", "JUMP-CC-1-N7-L", "", "", ""),
        row("JUMPSUIT-CC-1-N7-M", 108, "Nykaa", "", "JUMPSUIT-CC-1-N7", "JUMPSUIT-CC-1-N7-M", "", "JUMPSUIT-CC-1-N7", "D3"),
        row("PANT-B-1-S-30", 109, "Meesho", "", "PANT-B-1-S", "PANT-B-1-S-30", "", "", ""),
        row("PANT-B-1-30", 110, "Meesho", "", "PANT-B-1", "PANT-B-1-30", "", "", ""),
        row("LF-1-M", 111, "Snapdeal", "", "LF-1", "LF-1-M", "", "FS-1", ""),
        row("FS-1-L", 112, "Snapdeal", "", "FS-1", "FS-1-L", "FS-1-L", "FS-1", "D4"),
        row("FS-1-S", 113, "Snapdeal", "", "FS-1", "FS-1-S", "FS-1-S", "FS-1", "D5"),
        row("XYZ-TOP-1-M", 114, "Limeroad", "", "XYZ-TOP-1", "XYZ-TOP-1-M", "", "", ""),
        row("XYZ-KU-1-M", 115, "Limeroad", "", "XYZ-KU-1", "XYZ-KU-1-M", "", "", ""),
        row("TOP-1-M", 116, "Limeroad", "", "TOP-1", "TOP-1-M", "", "TOP-1", "D6"),
        row("XYZ-9-M", 117, "Limeroad", "", "XYZ-9", "XYZ-9-M", "", "", ""),
        row("QQ-TOP-1-M", 118, "Flipkart", "", "QQ-TOP-1", "QQ-TOP-1-M", "", "", ""),
        row("QQ-KU-1-M", 119, "Flipkart", "", "QQ-KU-1", "QQ-KU-1-M", "", "", ""),
        row("TOP-1-L", 120, "Flipkart", "DELIST-TOP-1-L", "TOP-1", "TOP-1-L", "TOP-1-L", "TOP-1", ""),
        row("NEWS-1-M", 121, "AJIO API", "", "", "", "", "", ""),
        row("AA-1-M", 0, "AJIO", "", "AA-1", "AA-1-M", "", "", " "),
        row("AA-1-L", "122", "ajio", "delisted", "AA-1", "AA-1-L", "", "", ""),
    ]
    oms = [(None, "TOP-1-M", 116, "limeroad", ""), (None, "fs-1-l", "999", "Snapdeal", ""), (None, "", 105, "MYNTRA", ""),
           (None, "", 117, "Myntra DBCC", ""), (None, "", 110, "Meesho", "")]
    unmanaged = [(None, "", "B0ASIN1", "Amazon", ""), (None, "AA-1-M", "", "AJIO", "")]
    disabled = frozenset({"MYNTRA DBCC"})
    combined = [["FLIPKART", "f.xls", "", "LST1", "", "", "", "", "", "", "", "Inactive"],
                ["AMAZON", "a.txt", "", "B0ASIN2", "", "", "", "", "", "", "", "Blocked"],
                ["AMAZON", "a.txt", "", "B0ASIN3", "", "", "", "", "", "", "", "Active"],
                ["AMAZON", "b.txt", "", "B0ASIN3", "", "", "", "", "", "", "", "inactive"],
                ["MYNTRA", "m.csv", "", "102", "", "", "", "", "", "", "", "deactive"]]

    class Finals:
        by_family = {"KU-1-XS": "x"}
    out = {"columns": cols, "rows": rows, "oms": [list(o) for o in oms], "unmanaged": [list(o) for o in unmanaged],
           "disabled": sorted(disabled), "combined": combined, "by_family": sorted(Finals.by_family)}
    r = copy.deepcopy(rows)
    out["drop"] = [P.drop_approved_prefixes(r), r]
    r = copy.deepcopy(rows)
    out["fill"] = [P.fill_from_omsguru(r), r]
    r = copy.deepcopy(rows)
    out["style"] = [P.same_style(r, Finals), r]
    out["prefixes"] = [[k, n, s] for k, (n, s) in P.new_prefixes(rows).items()]
    r = copy.deepcopy(rows)
    out["design"] = [*P.same_design(r), r]
    out["remarks"] = P.remarks_of(rows, oms, combined, disabled, unmanaged)
    out["remarks_open"] = P.remarks_of(rows, oms, combined)
    out["labels"] = [[c, L.channel_label(c)] for c in ("myntra fashfun murcia cc", " Amazon DF ", "ajio", "SomeNew Shop", None, 7)]
    (OUT / "master_rows.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


MAP_MYNTRA = [  # seller sku code, sku id, style id, sku code, van, size, brand
    ["LEA-KU-1-M", "1001", "S1", "SKUC1", "KU-1", "M", "leia"],
    ["", "1002", "S2", "SKUC2", "TOP-3", "L", " SEREIN "],
    ["PARENT", "1003", "S3", "SKUC3", "", "", "fashfun"],
    ["DRESS-1-M", "1004", "S4", "SKUC4", "", "M", "Murcia"],
    ["DRESS-1-L", "1004", "S4", "SKUC5", "", "L", "Murcia"],
    ["", "1006", "S6", "SKUC6", "KU-9", "32", "Fashfun Clothing"],
    ["FSH-TOP-5-M", "1007", "S7", "SKUC7", "", "M", "fashfun"],
    ["TOP-5-M", "1008", "S8", "SKUC8", "", "M", "Serein"],
    ["  ", "1009", "S9", "SKUC9", "XS", "XS", ""],
]
MAP_AMAZON = [  # seller-sku, item-name, listing-id, asin1, product-id
    ["B0X1", "FashFun Women Top (TOP-5-M) (red)", "L1", "B0X1", ""],
    ["MUR-DRESS-2-S", "Murcia Women Dress", "L2", "B0X2", "P2"],
    ["B0X3", "No code here", "L3", "B0X3", ""],
    ["SER-PANT-K-1-K3-L", "Serein Pant", "L4", "B0X4", ""],
    ["B0X5", "Plain shirt (PANT-K-1-K3-L)", "L5", "B0X5", ""],
]
MAP_NYKAA = [["NYK1", "FSH-TOP-7-M"], ["NYK2", "SER-KU-2-XL"], ["NYK3", "XYZ"], [" NYK4 ", " TOP-3-L "]]
MAP_INPUTS = [  # channel sku, listing id, channel, product reference
    ["FSH-ZI-1-K21-L", "5001", "Myntra", "ZI-1-K21-L"], ["TOP-3-L-PARENT", "", "Myntra", ""],
    ["1002", "x", "Myntra", "TOP-3-L"], ["1004", "", "MYNTRA PPMP", ""], ["1003", "", "myntra", ""],
    ["123", "456", "Myntra", ""], ["999999", "", "Amazon", "KU-1-M"], ["KU-1-PARENT", "", "Amazon", ""],
    ["PANT-K-1-PARENT", "", "Amazon", ""], ["PANT-K-1-K3-L", "", "Amazon", ""], ["OOS", "", "Flipkart", ""],
    ["B0X1", "L1", "Amazon", ""], ["NYK2", "", "Nykaa Fashion", ""], ["ABC", "", "Unknown Shop", ""],
    ["TOP-5-M", "", "Amazon", ""], ["L5", "", "Amazon Smart", ""], ["1006", "", "Myntra", "KU-9-32"],
    ["KU-1-M", "", "Myntra", "KU-1-L"], ["", "", "Myntra", ""], ["NYK4", "", "NYKAA", ""], ["1008", "", "Myntra", ""],
    ["1007", "", "Myntra", ""], ["SER-KU-2-XL", "", "Nykaa", ""], ["KU-2-XL", "", "Nykaa", ""], ["B0X3", "", "Amazon", ""],
    ["DRESS-2-S", "", "Amazon DF", ""], ["MUR-DRESS-2-S", "", "Amazon", ""], ["LIA-SHIRT-4-M", "", "Myntra", ""],
]


def master_map() -> None:
    """The master sheet tool's mapping (master_sheet/legacy.py: the Myntra, Amazon and Nykaa loaders' rows,
    make_record, build_brand_indexes' rows, build_index, map_input, postprocess_results, map_result_brands) on
    made-up portal files and input rows (rust: master_map.rs): fixtures/golden/shadow/master_map.json."""
    import csv
    import tempfile
    from ultron.workings.master_sheet import legacy as L
    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp)
        with (d / "myntra_listing.csv").open("w", newline="", encoding="utf-8") as h:
            w = csv.writer(h)
            w.writerow(["seller sku code", "sku id", "style id", "sku code", "van", "size", "brand"])
            w.writerows(MAP_MYNTRA)
        with (d / "Amazon_All_Listings.txt").open("w", newline="", encoding="utf-8") as h:
            w = csv.writer(h, delimiter="\t")
            w.writerow(["seller-sku", "item-name", "listing-id", "asin1", "product-id"])
            w.writerows(MAP_AMAZON)
        with (d / "nykaa_inventory.csv").open("w", newline="", encoding="utf-8") as h:
            w = csv.writer(h)
            w.writerow(["Nykaa SKU Code", "Vendor SKU Code"])
            w.writerows(MAP_NYKAA)
        records = L.load_portal_records(d)
        exact, family, sources = L.build_brand_indexes(d)
        usable, every = L.build_index(records)
        inputs = [(i + 2, *r) for i, r in enumerate(MAP_INPUTS)]
        results, stats, recoveries, conflicts = L.map_input(inputs, records, usable, every)
        mapped = [dict(vars(r)) for r in results]
        final_stats, final_recoveries = L.postprocess_results(results)
        brand_stats = L.map_result_brands(results, d)
    out = {"myntra": MAP_MYNTRA, "amazon": MAP_AMAZON, "nykaa": MAP_NYKAA, "inputs": MAP_INPUTS,
           "records": [{"portal": r.portal, "file": r.source_file, "row": r.source_row, "source": r.candidate_source,
                        "raw": r.candidate_raw, "my": r.my_sku, "size": r.size_sku, "status": r.status,
                        "keys": [list(k) for k in r.keys]} for r in records],
           "exact": sorted([p, k, b, n] for (p, k), c in exact.items() for b, n in c.items()),
           "family": sorted([p, k, b, n] for (p, k), c in family.items() for b, n in c.items()),
           "sources": sorted([p, k, b, sorted(v)] for (p, k, b), v in sources.items()),
           "map_stats": dict(sorted(stats.items())), "recoveries": dict(sorted(recoveries.items())),
           "conflicts": [r.original_row for r in conflicts],
           "final_stats": dict(sorted(final_stats.items())), "final_recoveries": dict(sorted(final_recoveries.items())),
           "brand_stats": dict(sorted(brand_stats.items())),
           "mapped": mapped, "results": [dict(vars(r)) for r in results]}
    (OUT / "master_map.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


MS_GOOGLE = {
    "status": {"KU-1": "ACTIVE", "TOP-3": "INACTIVE", "PANT-2": "PERMANENT INACTIVE", "OLD-1": "ACTIVE"},
    "size": {"KU-1": "S,M,L,XL", "PANT-2": "XL"},
    "similar": (["NEW STYLE", "NEW SKU", "MASTER STYLE", "MASTER SKU"],
                [["KU-1", "KU-1-M", "KU-1", "KU-1-M"], ["TOP-RED-3", "TOP-RED-3-M", "TOP-3", "TOP-3-M"],
                 ["KU-2", "KU-2-S", "KU-2", "KU-2-S"]]),
    "fabric": {"KU-1": "F-11", "TOP-3": "F-30"},
}
MS_COSTS = {"KU-1": 250.0, "TOP-3": 199.5, "OLD-1": 120.0}


def _workbook_cells(path) -> list:
    """A written workbook's cells as the Rust shadow reads them back (master_sheet.rs read_back)."""
    from datetime import date, datetime
    from python_calamine import CalamineWorkbook
    base = datetime(1899, 12, 30)
    out = []
    with CalamineWorkbook.from_path(str(path)) as wb:
        for name in wb.sheet_names:
            grid = []
            for row in wb.get_sheet_by_name(name).to_python(skip_empty_area=False):
                cells = []
                for v in row:
                    if isinstance(v, datetime):
                        v = (v - base).total_seconds() / 86400
                    elif isinstance(v, date):
                        v = (datetime(v.year, v.month, v.day) - base).total_seconds() / 86400
                    elif isinstance(v, bool):
                        pass
                    elif isinstance(v, int):
                        v = float(v)
                    elif v == "":
                        v = None
                    cells.append(v)
                while cells and cells[-1] is None:
                    cells.pop()
                grid.append(cells)
            while grid and not grid[-1]:
                grid.pop()
            out.append([name, grid])
    return out


def master_sheet() -> None:
    """The whole MasterSheet run (master_sheet/pipeline.py run without the downloads, message and upload: the workbook
    read, the Google Sheet's tabs put in, supporting files, update, STATUS/COST/SIZE, the workbook written) on the
    made-up fixture rust/fixtures/master_sheet.json (tools/master_sheet_fixtures.py, written out to a temp folder):
    fixtures/golden/shadow/master_sheet.json, the bundle the run's hook records, its paths under "{fixture}"."""
    import tempfile
    from collections import Counter
    from ultron.workings.core import rust_shadow
    from ultron.workings.master_sheet import cost_sheet, pipeline as P, status_sheet
    from ultron.workings.master_sheet import legacy as L
    sys.path.insert(0, str(RUST / "tools"))
    from master_sheet_fixtures import materialize
    google = status_sheet.Sheet(MS_GOOGLE["fabric"], MS_GOOGLE["status"], [], MS_GOOGLE["similar"], 0, MS_GOOGLE["size"])
    disabled = {"MYNTRA FMCC"}
    unmanaged = [(0, "OLD-2-M", "7777", "Myntra", "OLD-2-M")]
    with tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryDirectory() as fixture:
        work = Path(tmp)
        (work / "supporting").mkdir()
        materialize(Path(fixture))
        src, inputs = Path(fixture) / "MasterSheet.xlsx", Path(fixture) / "input"
        existing = P.master_rows(src)
        order, _unknown = P.column_order(src)
        sheets = P.own_sheets(src)
        sheets, own_codes = status_sheet.fabric_sheet(status_sheet.master_sku_sheet(sheets, google.similar), google.fabric)
        P.supporting_files(sheets, work / "supporting", [])
        result = P.update(existing, inputs, work / "supporting", disabled, unmanaged)
        result["statuses"] = status_sheet.statuses_of(result["rows"], google.status)
        result["costs"] = cost_sheet.costs_of(result["rows"], MS_COSTS)
        result["sizes"], size_from = status_sheet.sizes_of(result["rows"], google.size, sheets)
        counts = result["counts"]
        style = L.MASTER_COLUMNS.index("FINAL MY SKU")
        no_cost = {L.text(r[style]) for r, c, s in zip(result["rows"], result["costs"], result["statuses"], strict=True)
                   if c is None and s == "ACTIVE"}
        counts.update(costed=sum(c is not None for c in result["costs"]), no_cost=sorted(no_cost - {""}))
        counts.update(status=Counter(result["statuses"]), fabric=len(google.fabric), own_codes=own_codes,
                      similar=len(google.similar[1]), size_from=size_from)
        out = work / "MasterSheet.xlsx"
        P.write(out, result, sheets, order)
        cells = _workbook_cells(out)
    e = rust_shadow.encode
    bundle = {"version": 1, "bot": "master-sheet", "base": "{fixture}/MasterSheet.xlsx", "src": "{fixture}/MasterSheet.xlsx",
              "sheets_path": "{fixture}/MasterSheet.xlsx", "inputs": "{fixture}/input",
              "status": e(rust_shadow.pairs(google.status)), "size": e(rust_shadow.pairs(google.size)),
              "similar_head": P._cells([google.similar[0]])[0], "similar_rows": P._cells(google.similar[1]),
              "fabric": e(rust_shadow.pairs(google.fabric)), "costs": e(rust_shadow.pairs(MS_COSTS)),
              "disabled": e(disabled), "unmanaged": e(unmanaged), "rows": P._cells(result["rows"]),
              "remarks": result["remarks"], "statuses": result["statuses"], "cost_list": result["costs"],
              "sizes": result["sizes"], "counts": e(counts), "order": order, "out_cells": cells}
    (OUT / "master_sheet.json").write_text(json.dumps(bundle, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


def _stable_xlsx(path: Path) -> bytes:
    """A written workbook's bytes with the zip times and document dates fixed (openpyxl stamps both with now), kept
    uncompressed so the bytes do not hang on the zlib build either."""
    import re
    import zipfile
    src = zipfile.ZipFile(path)
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        for item in src.infolist():
            body = src.read(item.filename)
            if item.filename == "docProps/core.xml":
                body = re.sub(rb"(<dcterms:(created|modified)[^>]*>)[^<]*", rb"\g<1>2026-01-01T00:00:00Z", body)
            info = zipfile.ZipInfo(item.filename, (1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_STORED
            z.writestr(info, body)
    return out.getvalue()


def ajio_master_build() -> None:
    """The whole AJIO master build (ajio_spf/master_engine.py main, run as pipeline.build_master runs it, with its
    shadow hooks) on the made-up work folder rust/fixtures/ajio_engine.json (tools/ajio_engine_fixtures.py), its day
    fixed at 15 Dec 2026: fixtures/golden/shadow/ajio_master_build.json, the bundle the hooks record, its paths under
    "{fixture}" and the master and data file Python wrote kept in it (base64, under "out")."""
    import base64
    import contextlib
    import importlib
    import shutil
    from ultron.workings.ajio_spf import pipeline
    from ultron.workings.core import rust_shadow
    sys.path.insert(0, str(RUST / "tools"))
    from ajio_engine_fixtures import materialize
    day = date(2026, 12, 15)
    rec = rust_shadow.Recorder("ajio-master")
    with tempfile.TemporaryDirectory() as fixture, tempfile.TemporaryDirectory() as tmp:
        materialize(Path(fixture))
        work = Path(tmp) / "work"
        shutil.copytree(Path(fixture) / "in", work, copy_function=shutil.copy2)
        build = pipeline.master_shadow_before(rec, work, today=day)
        assert build is not None
        sys.modules.pop(pipeline.ENGINE, None)
        engine = importlib.import_module(pipeline.ENGINE)

        class Real(type):  # the engine asks isinstance(value, date): a fixed day must not change that answer
            def __instancecheck__(cls, value):
                return isinstance(value, date)

        class Day(date, metaclass=Real):
            @classmethod
            def today(cls):
                return day
        engine.date = Day
        buf, cwd, error = io.StringIO(), os.getcwd(), None
        os.chdir(work)
        try:
            with contextlib.redirect_stdout(buf):
                engine.main()
        except SystemExit as exc:
            error = f"SystemExit: {exc}"
        finally:
            os.chdir(cwd)
        pipeline.master_shadow_after(rec, build, work, buf.getvalue(), error)
        sys.modules.pop(pipeline.ENGINE, None)
        out = []
        for b in rec.data["builds"]:
            b["log"] = b["log"].replace(b["work"], "<work>")
            b["work"] = "<work>"
            b["in"] = "{fixture}/in"
            for key in ("master", "data"):
                if b[key]:
                    name = Path(b[key]).name
                    out.append({"path": f"out/{name}", "b64": base64.b64encode(_stable_xlsx(Path(b[key]))).decode()})
                    b[key] = "{fixture}/out/" + name
    bundle = {"version": 1, "bot": "ajio-master", "builds": rec.data["builds"], "out": out}
    (OUT / "ajio_master_build.json").write_text(json.dumps(bundle, ensure_ascii=False, indent=1) + "\n",
                                               encoding="utf-8")


# ------------------------------------------------------------------ return analysis

RA_REASONS = ["Size_Too_Large", "wrong size delivered", "Product is damaged", "Colour not as expected",
              "Quality not as expected", "Did not like the product", "Better price available", "Ordered by mistake",
              None, "Fit issue", "Image different from product", "Late delivery", "Something odd",
              "DOES_NOT_LOOK_GOOD_ON_ME", "=SUM(1)", "100%", "size is small", "Used product received", "blank"]
RA_STATES = ["MH", "Gujarat", " delhi ", "ORISSA", "KA", None, "Atlantis", "", "TN", "West Bengal"]


def ra_lines(portal: str, months: list[tuple[datetime, int]], accounts: list[str], seed: int, *, state: bool = True,
             brands: list | None = None):
    """Made-up canonical order lines (business_report RAW DATA columns the return analysis reads) of one portal."""
    import polars as pl
    sku_col = {"MYNTRA": "SELLER SKU CODE", "FLIPKART": "SKU", "AJIO": "SELLER SKU"}[portal]
    id_col = {"MYNTRA": "ORDER LINE ID", "FLIPKART": "ORDER ITEM ID", "AJIO": "CUST ORDER NO"}[portal]
    value = "FINAL AMOUNT" if portal == "MYNTRA" else "SALE VALUE"
    brands = brands or ["Fashfun", "FASHFUN CLOTHING", None, "A/B:Brand*?", "Summary",
                        "An Extremely Long Brand Name Over Thirty One", "fashfun "]
    cats = ["Kurta", "Dress", None, "Top", "Kurta", "Kurta"]
    statuses = ["Delivered", "Delivered", "Customer Return", "Delivered", "RTO", "Customer Return", "Cancelled",
                "Delivered", "Customer Return", "In Transit"]
    rows = []
    k = seed
    for month, count in months:
        for account in accounts:
            for _i in range(count):
                k += 1
                st = statuses[(k * 3) % len(statuses)]
                sku = f"ST{(k * 7) % 26:02d}-{['S', 'M', 'L', 'XL'][(k // 3) % 4]}"
                brand = brands[(k * 5) % len(brands)] if k % 3 else brands[0]
                qty = 2 if k % 9 == 4 else (None if k % 37 == 11 else (0 if k % 41 == 7 else 1))
                price = None if k % 11 == 5 else float(499 + (k % 13) * 50)
                row = {"ORDER MONTH": month, "FINAL STATUS": st, "QTY": qty, "ACCOUNT": account,
                       "FINAL SKU": None if k % 8 == 3 else sku, "MY SKU": None if k % 16 == 3 else sku.lower(),
                       "BRAND": brand, "CATEGORY": cats[(k * 5) % len(cats)],
                       "REASON": RA_REASONS[(k * 11) % len(RA_REASONS)] if st == "Customer Return" else
                       ("Cancelled by customer" if st == "Cancelled" else None),
                       sku_col: f"{sku}-SELLER", id_col: (100000 + k // 2) if portal == "FLIPKART" else f"{portal[:2]}{k // 2}",
                       value: price}
                if state:
                    row["STATE"] = RA_STATES[(k * 3 + k // 10) % len(RA_STATES)]
                rows.append(row)
    return pl.DataFrame(rows, infer_schema_length=None)


def ra_master():
    import polars as pl
    rows = []
    for i in range(26):
        for size in ("S", "M", "L", "XL"):
            sku = f"ST{i:02d}-{size}"
            rows.append({"FINAL SKU": sku, "DESIGN-NO": None if i % 7 == 6 else f"D-{i % 5}{'A' if size == 'L' else ''}",
                         "PORTAL LISTING DATE": [None, "2026-03-04 00:00:00", "05-06-2025", "07/08/2025", "2026-01-15",
                                                 "not a date"][i % 6],
                         "Channel Name": ["MYNTRA", "AJIO", "FLIPKART", "MYNTRA DBCC", "AJIO API", "MYNTRA PPMP",
                                          "MYNTRA FMCC", None][(i + len(size)) % 8]})
            rows.append({"FINAL SKU": sku, "DESIGN-NO": f"D-{i % 5}", "PORTAL LISTING DATE": "2025-12-01",
                         "Channel Name": "MYNTRA"})
    rows.append({"FINAL SKU": None, "DESIGN-NO": "D-X", "PORTAL LISTING DATE": "2025-01-01", "Channel Name": "AJIO"})
    rows.append({"FINAL SKU": "OTHER-1", "DESIGN-NO": None, "PORTAL LISTING DATE": None, "Channel Name": "AJIO"})
    return pl.DataFrame(rows)


class RaTree:
    """The Drive folder RETURN ANALYSIS in memory: subfolders by name, files put by name."""

    def __init__(self, files: dict | None = None, cost: Path | None = None):
        self.subs: dict[str, RaTree] = {}
        self.files = dict(files or {})
        self.cost = cost

    def subfolder(self, name, create=False):
        if name not in self.subs and (create or name == "Supporting"):
            self.subs[name] = RaTree(cost=self.cost)
        return self.subs.get(name)

    def cached(self, name, dest):
        return self.cost if name == "Cost Sheet.xlsx" else None

    def children(self):
        return {n: {"id": n} for n in self.files}

    def put(self, path, mime=""):
        self.files[Path(path).name] = Path(path).read_bytes()
        return Path(path).name


def flipkart_returns(dates: list) -> bytes:
    from ultron.workings.core.xlsx import write_sheets
    path = write_sheets(Path(tempfile.mkdtemp(prefix="fk_")) / "returns.xlsx",
                        [("Returns", ["return_id", "return_approval_date", "return_requested_date"],
                          [[f"R{i}", a, b] for i, (a, b) in enumerate(dates)])])
    return path.read_bytes()


def ra_case(name: str, day: date, args: dict, reps: dict, *, cost: bool = True, yearly: list | None = None,
            fetch: dict | None = None, requests: dict | None = None, books: set | None = None) -> None:
    """One return analysis run (pipeline.run) with Drive, the portals, the master and Telegram faked:
    fixtures/golden/shadow/<name>.json, the workbooks and templates Python wrote kept in it (base64, under "out");
    books: only these workbooks kept ("MYNTRA DBCC", "yearly ALL PORTAL"; None: all), the others' paths left out so
    the shadow skips them (keeps the golden small)."""
    import base64
    import contextlib
    import shutil
    from ultron.workings.business_report import pipeline as business
    from ultron.workings.core import dashboard, master_sheet, rust_shadow
    from ultron.workings.portals import myntra as mp
    from ultron.workings.return_analysis import pipeline, sources
    fixed_today(pipeline, day)
    tmp = Path(tempfile.mkdtemp(prefix="ra_"))
    master_file = tmp / "MasterSheet.xlsx"
    master_file.write_bytes(b"x")
    cost_file = None
    if cost:
        from ultron.workings.core.xlsx import write_sheets
        cost_file = write_sheets(tmp / "cost" / "Cost Sheet.xlsx", [("Sheet1", ["SKU", "FINAL COST"], [
            ["ST01", "250"], ["st02-m", "₹ 1,310.50"], ["ST03", ""], ["ST04-L", "x"], ["ST05", "120"], ["ST05", "999"],
            ["ST07-XL", "330"], [" st08 ", "410.25"]])])
    root = RaTree(cost=cost_file)
    if yearly is not None:
        root.subfolder("Yearly", create=True).subfolder(f"{day.year if day.month > 1 else day.year - 1}",
                                                       create=True).files = {n: b"" for n in yearly}
    os.environ["RETURN_DRIVE_FOLDER_ID"] = "folder"
    saved = {}
    patches = [
        (pipeline, "DriveFolder", lambda _id: root),
        (master_sheet, "download", lambda dest: master_file),
        (master_sheet, "read", lambda path, removed=True: ra_master()),
        (dashboard, "publish", lambda key, payload: saved.setdefault(key, payload)),
        (business, "portal_files", lambda portal, first, last, dest=None, kinds=None: []),
        (business, "category_map", lambda orders, master: {}),
        (pipeline, "archive_reports", lambda month, got, notes: set(got)),
    ]

    def builder(portal):
        def build(*_a, **_k):
            rep = reps.get(portal)
            if isinstance(rep, Exception):
                raise rep
            return (rep, None) if portal == "MYNTRA" else rep
        return build
    patches += [(business, "build_myntra", builder("MYNTRA")), (business, "build_flipkart", builder("FLIPKART")),
                (business, "build_ajio", builder("AJIO"))]
    fetch = fetch or {}

    def answer(key, value):
        if isinstance(value, Exception):
            raise value
        return value
    patches += [(sources, "fetch_myntra", lambda a, *_x: answer(a, fetch.get(a, ["o.csv", "r.csv"]))),
                (sources, "fetch_ajio", lambda *_x: answer("AJIO", fetch.get("AJIO", ["DropShipOrderReports.xlsx"])))]

    class Flipkart:
        def __init__(self):
            self.blobs = list(fetch.get("FLIPKART_RETURNS", []))

        def request_report(self, name, a, b, fresh=False):
            if requests and isinstance(requests.get("FLIPKART"), Exception):
                raise requests["FLIPKART"]
            return f"rid-{name[:3]}-{'fresh' if fresh else 'old'}"

        def report(self, name, a, b, wait):
            return (f"{name}.xlsx", self.blobs.pop(0) if name == "Returns" else b"sales")

        def _report(self, name, a, b, rid, wait, every):
            return (f"{name} {rid}.xlsx", self.blobs.pop(0))
    patches.append((sources, "flipkart_client", Flipkart))

    def request_myntra(account, sale, parts, fresh=False):
        got = (requests or {}).get(account)
        if isinstance(got, Exception):
            raise got
        return [f"{account} report {rid} {a}..{b}: job {account}-{rid} {'NEW' if fresh else 'DONE'}"
                for rid, (a, b) in [(mp.RETURNS_REPORT_ID, parts[0]), (mp.REPORT_ID, sale)]]
    patches.append((sources, "request_myntra", request_myntra))
    old = [(m, a, getattr(m, a)) for m, a, _ in patches]
    for m, a, v in patches:
        setattr(m, a, v)
    ns = Namespace(**{"month": "", "request": False, "fresh": False, "drive_input": False, "backfill_year": None,
                      "backfill_portals": "", "no_upload": False, "no_telegram": True, **args})
    error = None
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            pipeline.run(ns)
    except Exception as exc:  # noqa: BLE001 - a run that stops is a case too
        error = str(exc)
    finally:
        for m, a, v in old:
            setattr(m, a, v)
    data = rust_shadow.rec().data
    assert data.get("error") == error, (data.get("error"), error)
    out, seen = [], {}

    def keep(path, label=""):
        if not path:
            return path
        if books is not None and str(path).endswith(".xlsx") and label not in books:
            return None
        if path not in seen:
            src = Path(path)
            body = _stable_xlsx_deflated(src) if src.suffix == ".xlsx" else src.read_bytes()
            seen[path] = f"out/{len(seen)}/{src.name}"
            out.append({"path": seen[path], "b64": base64.b64encode(body).decode()})
        return "{fixture}/" + seen[path]
    for r in data.get("results", []):
        r["report"], r["template"] = keep(r["report"], r["portal"]), keep(r["template"])
    for r in (data.get("yearly") or {}).get("results", []):
        r["report"] = keep(r["report"], "yearly " + r["portal"])
    data["out"] = out
    (OUT / f"{name}.json").write_text(json.dumps(data, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                                     encoding="utf-8")
    shutil.rmtree(tmp, ignore_errors=True)


def _stable_xlsx_deflated(path: Path) -> bytes:
    """xlsxwriter's workbook with only the parts the shadow reads (the sheets, their names, shared strings and styles;
    no theme or document properties, which hold the time of writing), deflated."""
    import zipfile
    src = zipfile.ZipFile(path)
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for item in src.infolist():
            if not item.filename.startswith("xl/") or item.filename.startswith("xl/theme/"):
                continue
            body = src.read(item.filename)
            info = zipfile.ZipInfo(item.filename, (1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, body)
    return out.getvalue()


def returns() -> None:
    """Return analysis (workings/return_analysis): whole Python runs with Drive, the portals, the master, the
    canonical business builders and Telegram faked. returns: the 15th, every portal (FMCC's session ended, Flipkart's
    first returns report starting late), brands spelt three ways, a brand named like a sheet and one too long,
    unknown and coded states, every reason group, a reason that reads as a formula, blank SKUs, brands, categories,
    quantities and prices, a cost sheet, a year with saved months (one not known, one with no lines);
    returns_10th: the 10th from saved reports, a test run (a portal not final, units that differ from the business
    report, a builder that fails, no cost sheet, no states); returns_request / returns_request_10th: the 7 AM request
    (sessions ended and errors; all fine); returns_none: every portal fails; returns_year_bad / returns_first_year: a
    saved month's file named by hand (the yearly rebuild fails), a year with only the month just built (--month)."""
    import polars as pl
    from ultron.workings.business_report.workbook import Report
    from ultron.workings.portals import myntra as mp
    nov, octo, sep, aug, dec = (datetime(2026, m, 1) for m in (11, 10, 9, 8, 12))
    myn = ra_lines("MYNTRA", [(nov, 24), (octo, 7), (dec, 3)], ["MAIN", "DBCC", "FMCC"], 1)
    fk = ra_lines("FLIPKART", [(nov, 18), (octo, 5)], [""], 5, state=False)
    aj = ra_lines("AJIO", [(nov, 22), (octo, 6), (aug, 4)], [""], 9, brands=["FashFun", "Fashfun", "DressBerry"])
    reps = {"MYNTRA": Report(portal="MYNTRA", raw=myn, raw_cols=myn.columns, value="FINAL AMOUNT",
                             unknown={"tq": {dec}}, returns_waiting={dec}),
            "FLIPKART": Report(portal="FLIPKART", raw=fk, raw_cols=fk.columns, value="SALE VALUE",
                               unknown={"tq": {octo}}),
            "AJIO": Report(portal="AJIO", raw=aj, raw_cols=aj.columns, value="SALE VALUE")}
    late = [("2026-11-12 10:00:00", None)] * 3 + [("2026-11-20 09:00:00", "")] * 5
    good = ([("2026-11-02 10:00:00", None), (" 2026-11-03 11:00:00.250 ", None), ("2026-11-04", None),
             (None, "2026-11-05T08:30:00.5"), ("not a date", None), ("", "2026-11-06 07:00:00")]
            + [(f"2026-11-{d:02d} 12:00:00", None) for d in range(7, 31)] + [("2026-12-02 01:00:00", None)])
    ra_case("returns", date(2026, 12, 15), {}, reps,
            yearly=["MYNTRA MAIN OCT-26.csv", "MYNTRA DBCC SEP-26.csv", "FLIPKART OCT-26.csv", "AJIO AUG-26.csv",
                    "AJIO OCT-26.csv", "MYNTRA FMCC OCT-26.csv", "notes.txt", "AJIO NOV-26.csv"],
            fetch={"FMCC": mp.SessionExpired("cookie ended"),
                   "FLIPKART_RETURNS": [flipkart_returns(late), flipkart_returns(good)]},
            books={"MYNTRA DBCC", "AJIO", "ALL PORTAL", "yearly MYNTRA FMCC", "yearly ALL PORTAL"})
    # a saved month named by hand (the yearly rebuild fails, the month is out); a year of only this month (--month)
    ra_case("returns_year_bad", date(2026, 12, 15), {}, reps, books=set(),
            yearly=["AJIO OCT-26.csv", "AJIO NOV-26 (1).csv"], fetch={"FLIPKART_RETURNS": [flipkart_returns(good)]})
    ra_case("returns_first_year", date(2026, 12, 15), {"month": "2026-11"}, reps, books=set(),
            fetch={"FLIPKART_RETURNS": [flipkart_returns(good)]})
    # the 10th, saved reports, a test run
    myn2 = myn.with_columns(pl.when((pl.col("ACCOUNT") == "DBCC") & (pl.col("FINAL STATUS") == "Delivered"))
                            .then(pl.col("QTY").cast(pl.Float64) * 1.5).otherwise(pl.col("QTY").cast(pl.Float64))
                            .alias("QTY")).filter((pl.col("ACCOUNT") != "FMCC") | (pl.col("ORDER MONTH") != nov))
    reps2 = {"MYNTRA": Report(portal="MYNTRA", raw=myn2, raw_cols=myn2.columns, value="FINAL AMOUNT"),
             "FLIPKART": Report(portal="FLIPKART", raw=fk, raw_cols=fk.columns, value=None,
                                unknown={"tq": {nov}}, returns_waiting={nov}),
             "AJIO": RuntimeError("no AJIO order report in PORTAL REPORTS\nsecond line")}
    ra_case("returns_10th", date(2026, 12, 10), {"drive_input": True, "no_upload": True}, reps2, cost=False,
            books={"FLIPKART", "ALL PORTAL"})
    ra_case("returns_request", date(2026, 12, 15), {"request": True, "fresh": True, "month": "2026-10"}, {},
            requests={"DBCC": mp.SessionExpired("logged out"), "FMCC": RuntimeError("  "),
                      "FLIPKART": RuntimeError("Seller Hub answered 502 <html>" + "x" * 200)})
    ra_case("returns_request_10th", date(2026, 12, 10), {"request": True}, {})
    few = [("2026-11-01 10:00:00", None), ("2026-11-03 10:00:00", None)] + \
          [(f"2026-12-{d:02d} 10:00:00", None) for d in range(1, 14) for _ in range(5)]
    ra_case("returns_none", date(2026, 12, 15), {}, reps,
            fetch={"MAIN": mp.SessionExpired("gone"), "DBCC": RuntimeError("Myntra answered 500"),
                   "FMCC": mp.SessionExpired("gone"), "AJIO": RuntimeError(""),
                   "FLIPKART_RETURNS": [flipkart_returns(few), flipkart_returns(few)]})


CASES = {"failures": failures, "login-check": login_check, "stock": stock, "stock-update": stock_update, "ready-stock-orders": ready_stock, "erp-oms-return": erp,
         "reports": reports, "ajio-spf": ajio_spf,
         "deadstock": deadstock,
         "sla": sla,
         "inv-push": inv_push,
         "inv-retry": inv_retry,
         "listings": listings,
         "labels": labels,
         "evening": evening,
         "ticket-followup": ticket_followup,
         "weekly": weekly,
         "mis": mis,
         "sms-catchup": sms_catchup,
         "portal-reports": portal_reports,
         "ajio-ads": ajio_ads,
         "awb": awb,
         "vms": vms,
         "master-sku": master_sku,
         "ajio-master": ajio_master_rules,
         "master-rows": master_rows,
         "master-map": master_map,
         "master-sheet": master_sheet,
         "ajio-master-build": ajio_master_build,
         "returns": returns}


def main(names: list[str]) -> int:
    for name in names or list(CASES):
        CASES[name]()
        print(f"shadow golden: {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
