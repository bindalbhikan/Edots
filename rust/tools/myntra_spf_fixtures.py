"""The made-up Myntra SPF work folder for the whole Rust run's master build (crates/ultron-workings/src/myntra_spf,
tests/myntra_spf_engine.rs): a previous master written by the Python engine and then edited by hand (a formula cell
typed over, a formula linking another workbook), the bot's data file (TICKETS, INPUT LOG), and input/ with portal
returns, delivery and order reports of two accounts (one dropped at the top of input/, one an exact copy), the
portal's ticket file, a payment export, the ERP's GRN and dispatch exports, the courier POD sheet, a manual return
sheet, a legacy master and a stray file. All invented.

The Python engine is then run twice on it as the bot runs it (pipeline.run_engine: the first build with the TICKETS
rows read now, the second with OMSGuru's statuses too), and the master, the data file and the files left in input/
after each build are kept. The repo keeps no xlsx, so everything is base64 in rust/fixtures/myntra_spf_engine.json.
Usage (from the repo root): PYTHONPATH=src python rust/tools/myntra_spf_fixtures.py
"""
from __future__ import annotations

import base64
import csv
import io
import json
import os
import shutil
import tempfile
from contextlib import redirect_stdout
from datetime import date, datetime
from pathlib import Path

import openpyxl
import xlsxwriter

SPEC = Path(__file__).resolve().parent.parent / "fixtures" / "myntra_spf_engine.json"
TODAY = date.today()

TRANSIT_HEAD = ["seller_id", "warehouse_id", "model", "seller_order_id", "order_group_id", "order_line_id", "return_id",
                "return_created_date", "order_rto_date", "type", "status", "return_status", "forward_tracking_number",
                "forward_tracking_number_2", "return_tracking_number"]
DELIVERY_HEAD = ["seller_id", "warehouse_id", "seller_order_id", "order_line_id", "return_id", "return_created_date",
                 "rto_cancel_date", "deliver_to_seller_date", "type", "status", "forward_tracking_number_1",
                 "return_tracking_number"]
PAY_HEAD = ["paymentDate", "paymentMethod", "utrNumber", "paymentAmount", "yearMonth", "adviceId", "detailSource",
            "detailStatus", "Order_Type", "NOD_Comment", "order_line_id", "seller_order_id", "return_id",
            "Settled_Amount", "Logistics_Commission"]
ORDER_HEAD = ["order line id", "store order id", "total mrp", "discount", "final amount"]


def csv_bytes(head, rows) -> bytes:
    buf = io.StringIO()
    w = csv.writer(buf)
    w.writerow(head)
    w.writerows(rows)
    return buf.getvalue().encode("utf-8")


def xlsx_bytes(sheets: list[tuple[str, list[list]]]) -> bytes:
    buf = io.BytesIO()
    wb = xlsxwriter.Workbook(buf, {"in_memory": True})
    date_fmt = wb.add_format({"num_format": "dd-mm-yyyy hh:mm"})
    for name, rows in sheets:
        ws = wb.add_worksheet(name)
        for r, row in enumerate(rows):
            for c, v in enumerate(row):
                if isinstance(v, datetime):
                    ws.write_datetime(r, c, v, date_fmt)
                elif v is not None:
                    ws.write(r, c, v)
    wb.close()
    return buf.getvalue()


def d(days: int, hour: int = 0) -> str:
    """A day `days` before today as the portal writes it."""
    t = datetime.combine(TODAY, datetime.min.time()).replace(hour=hour)
    return (t - __import__("datetime").timedelta(days=days)).strftime("%Y-%m-%d %H:%M:%S")


def dd(days: int) -> datetime:
    return datetime.combine(TODAY, datetime.min.time()) - __import__("datetime").timedelta(days=days)


def first_inputs() -> dict[str, bytes]:
    """The inputs of the run that wrote the previous master."""
    transit = [
        ["19170", "101", "PPMP", "S1", "G1", "1001", "R1001", d(90), "", "Return", "Ret Created", "RC", "MYSP1001", "",
         "RT1001"],
        ["19170", "101", "PPMP", "S2", "G2", "1002", "R1002", d(40), "", "Return", "Ret Dispatched", "RD", "MYSP1002", "",
         "RT1002"],
        ["19170", "101", "PPMP", "S3", "G3", "1003", "", "", d(70), "RTO", "RTO Created", "", "MYSP1003", "", ""],
    ]
    return {
        "input/MAIN/Return In Transit/2026-08-01 to 2026-08-31.csv": csv_bytes(TRANSIT_HEAD, transit),
    }


def second_inputs() -> dict[str, bytes]:
    """input/ of the bot's run."""
    transit = [
        # still in transit (one now 100 days old: an in-transit claim)
        ["19170", "101", "PPMP", "S1", "G1", "1001", "R1001", d(100), "", "Return", "Ret Created", "RC", "MYSP1001", "",
         "RT1001"],
        # delivered rows of the in-transit report: a lookup only (model, seller order id)
        ["19170", "101", "PPMP", "S4", "G4", "1004", "R1004", d(20), "", "Return", "Delivered", "DL", "MYSP1004", "",
         "RT1004"],
        # an SJIT order, a return with no tracking, a return too old to keep
        ["19170", "202", "SJIT", "S5", "G5", "1005", "R1005", d(80), "", "Return", "Ret Created", "", "MYSP1005", "",
         "RT1005"],
        ["19170", "101", "PPMP", "S6", "G6", "1006", "R1006", d(30), "", "Return", "Lost", "", "MYSP1006", "", ""],
        ["19170", "101", "PPMP", "S7", "G7", "1007", "R1007", "2025-12-30 10:00:00", "", "Return", "Ret Created", "",
         "MYSP1007", "", "RT1007"],
        # an RTO with its RTO day, no return id; a big id kept as text
        ["19170", "101", "PPMP", "S8", "G8", "1008", "", "1970-01-01", d(65), "RTO_or_Cancel", "RTO Created", "",
         "MYSP1008", "", ""],
        ["19170", "101", "PPMP", "S9", "G9", "1009", "R1009", d(10), "", "Return", "Ret Created", "",
         "9007199254740993", "", "RT1009"],
    ]
    delivered = [
        ["19170", "101", "S4", "1004", "R1004", d(20), "", d(5, 14), "Return", "Ret Delivered", "MYSP1004", "RT1004"],
        # a warehouse of no model seen: an FBM order then
        ["19170", "303", "S10", "1010", "R1010", d(25), "", d(3, 9), "Return", "Ret Delivered", "MYSP1010", "RT1010"],
        # delivered back, received in the ERP (GRN by AWB) and by the manual sheet
        ["19170", "101", "S11", "1011", "R1011", d(30), "", d(12), "Return", "Ret Delivered", "MYSP1011", "RT1011"],
        ["19170", "101", "S12", "1012", "R1012", d(35), "", d(15), "Return", "Ret Delivered", "MYSP1012", "RT1012"],
        # the first run's in-transit return 1002 is delivered now; an RTO back with its cancel day
        ["19170", "101", "S2", "1002", "R1002", d(40), "", d(6, 11), "Return", "Ret Delivered", "MYSP1002", "RT1002"],
        ["19170", "101", "S3", "1003", "", "", d(70), d(8), "RTO", "RTO Delivered", "MYSP1003", ""],
        # paid by SPF, a settled sale, a dispatch voucher, a POD
        ["19170", "101", "S13", "1013", "R1013", d(50), "", d(30), "Return", "Ret Delivered", "MYSP1013", "RT1013"],
        ["19170", "101", "S14", "1014", "R1014", d(45), "", d(28), "Return", "Ret Delivered", "MYSP1014", "RT1014"],
        ["19170", "101", "S15", "1015", "R1015", d(44), "", d(27), "Return", "Ret Delivered", "MYSP1015", "RT1015"],
    ]
    dbcc = [
        ["32207", "401", "T1", "2001", "R2001", d(15), "", d(4), "Return", "Ret Delivered", "MYSC2001", "RT2001"],
        ["32207", "401", "T2", "2002", "R2002", d(12), "", d(2), "Return", "Ret Delivered", "MYSC2002", "RT2002"],
    ]
    dbcc_transit = [
        ["32207", "401", "PPMP", "T3", "H3", "2003", "R2003", d(61), "", "Return", "Ret Created", "", "MYSC2003", "",
         "RT2003"],
    ]
    tickets = [["ticketId", "orderLineId", "returnId", "issueCategory", "status", "createdOn", "validationReason"],
               [5001, 1004, "R1004", "RTS_ORDER_WAS_NEVER_DELIVERED", "OPEN", d(3) .replace(" ", "T") + "Z", None],
               [5002, 1013, "R1013", "RTS_ORDER_WAS_NEVER_DELIVERED", "ACCEPT", d(25).replace(" ", "T") + "Z", None],
               [5003, 1011, "R1011", "RTS_ORDER_WAS_NEVER_DELIVERED", "REJECT", d(9).replace(" ", "T") + "Z",
                "Item_not_picked_by_Myntra"]]
    pay = [
        ["2026-11-02", "NEFT", "UTR1", 1000, "2026-11", "", "blob", "ok", "Forward", "", "1014", "S14", "", "650.50", ""],
        ["2026-11-02", "NEFT", "UTR1", 1000, "2026-11", "", "blob", "ok", "Forward", "", "1014", "S14", "", "10.25", ""],
        ["2026-11-02", "NEFT", "UTR1", 1000, "2026-11", "", "blob", "ok", "Reverse", "", "1015", "S15", "R1015",
         "-500.00", "59"],
        ["2026-11-02", "NEFT", "UTR2", 2000, "2026-11", "", "blob", "ok", "NOD", "spf_rbnr", "1013", "S13", "", "420.75",
         ""],
        ["2026-11-03", "NEFT", "UTR3", 2000, "2026-11", "", "blob", "ok", "NOD", "SPF auto", "1013", "S13", "", "1.25",
         ""],
        ["2026-11-03", "NEFT", "UTR3", 2000, "2026-11", "", "blob", "ok", "NOD", "M27KAIN", "1012", "S12", "", "-5", ""],
        ["2026-11-03", "NEFT", "UTR3", 2000, "2026-11", "", "blob", "ok", "Forward", "", "1001", "S1", "", "300", ""],
    ]
    orders = [["1001", "'133584672483136189603", 1499, 942, 557], ["1004", "'2", 999, 0, "999.5"],
              ["1011", "'3", 500, 0, 500], ["1013", "'4", 800, 100, 700], ["1002", "'5", 600, 0, ""]]
    grn = [["Voucher No.", "Order Tracking Id", "Stock Type", "Order Item Id"],
           ["GRN1", "RT1011", "Good", "-"], ["GRN2", "-", "Good", "1335846-7248313-6189603-1"],
           ["GRN3", "BIN-OD1", "Good", "OD1-2"]]
    dispatch = [["Voucher No.", "Order ID", "Created By", "Order Portal Name", "Voucher Date"],
                ["DSP1", "MYSP1014", "packer", "Myntra", dd(60)], ["DSP2", "MYSP1014", "packer", "Myntra", dd(59)],
                ["DSP3", "-", "packer", "Myntra", dd(10)]]
    pod = [("RETURN", [["Tracking ID", "DATE", "TYPE"], ["RT1015", dd(20), "RETURN POD"], ["MYSP1003", dd(9), ""]]),
           ("PICKUP", [["Tracking ID", "DATE", "TYPE"], ["MYSP1015", dd(40), "PICKUP POD"],
                       ["MYSP1015", dd(42), "PICKUP POD"]])]
    manual = [["order_line_id", "return_id", "forward_tracking_number", "return_tracking_number", "RECD"],
              ["1012", "R1012", "", "", "YES"], ["9999", "", "", "", dd(3)]]
    legacy = [["order_line_id", "return_id", "OMSGURU STATUS", "MANUAL RETURN STATUS"],
              ["1006", "R1006", "Return Init", ""], ["1001", "R1001", "", "Pickup Not Done"]]
    report = "x_Seller_Returns_Report_19170_2026-11-01_2026-11-30.csv"
    return {
        f"input/{report}": csv_bytes(TRANSIT_HEAD, transit),
        "input/MAIN/Return In Transit/2026-11-01 to 2026-11-30.csv": csv_bytes(TRANSIT_HEAD, transit),
        "input/MAIN/y_Return_Delivery_Report_19170_2026-11-01_2026-11-30.csv": csv_bytes(DELIVERY_HEAD, delivered),
        "input/MAIN/SPF Tickets (portal).xlsx": xlsx_bytes([("tickets", tickets)]),
        "input/MAIN/myntra-payments-TOTAL-2026-07-01_to_2026-12-01-MAIN.csv": csv_bytes(PAY_HEAD, pay),
        "input/MAIN/Order Report/z_Seller_Orders_Report_19170_2026-10-01_2026-10-31.csv": csv_bytes(ORDER_HEAD, orders),
        "input/MAIN/notes.csv": csv_bytes(["what"], [["stray"]]),
        "input/DBCC/Return Delivered/2026-11-10 to 2026-11-30.csv": csv_bytes(DELIVERY_HEAD, dbcc),
        "input/DBCC/Return In Transit/2026-10-01 to 2026-10-31.csv": csv_bytes(TRANSIT_HEAD, dbcc_transit),
        "input/DBCC/Order Report/2026-01-01 to 2026-01-31.csv": csv_bytes(ORDER_HEAD, [["2001", "'9", 100, 0, 90]]),
        "input/GR GRN Report.xlsx": xlsx_bytes([("Sheet1", grn)]),
        "input/Dispatch.xlsx": xlsx_bytes([("Sheet1", dispatch)]),
        "input/MYNTRA RETURN PICKUP POD.xlsx": xlsx_bytes(pod),
        "input/MANUAL RETURN/manual.xlsx": xlsx_bytes([("Sheet1", manual)]),
        "input/LEGACY MASTER/old master.xlsx": xlsx_bytes([("MAIN", legacy)]),
    }


DETAILS = [
    {"ACCOUNT": "MAIN", "TICKET ID": "5003", "ORDER LINE ID": "1011", "STATUS": "REJECT", "REASON": "Item_not_picked",
     "COMPENSATION": None, "REPLIES": 0, "PICKUP CHECK": "NOT PICKED BY MYNTRA (MYSP1011: no pickup scan)"},
    {"ACCOUNT": "MAIN", "TICKET ID": "5002", "ORDER LINE ID": "1013", "STATUS": "ACCEPT", "COMPENSATION": 410.5,
     "NEEDS OUR REPLY": "", "REPLIES": 2},
    {"ACCOUNT": "MAIN", "TICKET ID": "5001", "ORDER LINE ID": "1004", "STATUS": "AWAITING_SELLER_RESPONSE",
     "NEEDS OUR REPLY": "YES", "REPLIES": 1, "LAST REPLY": "Please share the proof"},
    {"ACCOUNT": "DBCC", "TICKET ID": "6001", "ORDER LINE ID": "2002", "STATUS": "PAYMENT_COMPLETED",
     "COMPENSATION": "1,200", "REPLIES": 0},
]
OMS = [["1001", "R1001", "Return Init"], ["1006", "R1006", "Return Received OMSGuru"], ["2001", "R2001", "Delivered"]]


def files_under(root: Path) -> dict[str, bytes]:
    return {str(p.relative_to(root)).replace(os.sep, "/"): p.read_bytes() for p in sorted(root.rglob("*")) if p.is_file()}


def put(root: Path, files: dict[str, bytes], t0: float) -> dict[str, float]:
    times = {}
    for i, (rel, data) in enumerate(files.items()):
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
        times[rel] = t0 + 60 * i
        os.utime(p, (times[rel], times[rel]))
    return times


def main() -> None:
    from ultron.workings.myntra_spf import pipeline

    out: dict = {"today": TODAY.isoformat()}
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        put(work, first_inputs(), 1_780_000_000.0)
        with redirect_stdout(io.StringIO()):
            pipeline.run_engine(work, {}, {})
        shutil.rmtree(work / "input")
        # the master edited by hand: a CLAIM STATUS typed over, an OMSGURU STATUS linking another workbook
        wb = openpyxl.load_workbook(work / "MYNTRA SPF MASTER.xlsx")
        ws = wb["RETURN IN TRANSIT"] if "RETURN IN TRANSIT" in wb.sheetnames else wb["MAIN"]
        head = [c.value for c in ws[2]]
        ws.cell(3, head.index("CLAIM STATUS") + 1, "CHECKED BY HAND")
        ws.cell(4, head.index("OMSGURU STATUS") + 1, "=VLOOKUP(A4,[1]Orders!$E:$F,2,)")
        wb.save(work / "MYNTRA SPF MASTER.xlsx")
        start = {"MYNTRA SPF MASTER.xlsx": (work / "MYNTRA SPF MASTER.xlsx").read_bytes(),
                 "MYNTRA SPF BOT DATA.xlsx": (work / "MYNTRA SPF BOT DATA.xlsx").read_bytes()}
        times = put(work, second_inputs(), 1_790_000_000.0)
        out["start"] = {k: base64.b64encode(v).decode() for k, v in start.items()}
        out["inputs"] = {k: {"b64": base64.b64encode(v).decode(), "mtime": times[k]}
                         for k, v in second_inputs().items()}
        details = {"MAIN": [dict(x) for x in DETAILS if x["ACCOUNT"] == "MAIN"],
                   "DBCC": [dict(x) for x in DETAILS if x["ACCOUNT"] == "DBCC"]}
        out["details"] = DETAILS
        out["oms"] = OMS
        builds = []
        for oms in ({}, {(a, b): s for a, b, s in OMS}):
            with redirect_stdout(io.StringIO()):
                pipeline.run_engine(work, oms, details)
            builds.append({
                "master": base64.b64encode((work / "MYNTRA SPF MASTER.xlsx").read_bytes()).decode(),
                "data": base64.b64encode((work / "MYNTRA SPF BOT DATA.xlsx").read_bytes()).decode(),
                "left": sorted(files_under(work / "input")),
            })
        out["builds"] = builds
        # the SJIT / FBM master on the last build: once with no previous SJIT master, then on the first one
        from ultron.workings.myntra_spf import sjit_master
        head = ["core_item_id", "order_line_id", "type", "status", "return_created_date", "order_rto_date"]
        report = [["C1005", "1005", "Return", "Ret Created", d(80), ""], ["C9001", "9001", "RTO", "RTO Created",
                  "1970-01-01", d(70)], ["", "1001", "Return", "Ret Created", d(100), ""],
                  ["C1010", "1010", "Return", "Ret Delivered", d(25), ""]]
        name = "sjit/MAIN/x_SJIT_Customer_Returns_Report_19170_2026-08-01_2026-09-30.csv"
        (work / name).parent.mkdir(parents=True)
        (work / name).write_bytes(csv_bytes(head, report))
        sjit = {"MAIN": [{"ticketId": 7001, "orderLineId": "1005", "factCoreId": "C1005",
                          "issueCategory": "STN_GRN_AT_WAREHOUSE_NOT_SETTLED_NOR_RETURNED", "status": "REJECT",
                          "createdOn": d(5).replace(" ", "T") + "Z", "rejectReason": "Type3_TAT_within_180_days",
                          "compensationAmount": None},
                         {"ticketId": 7002, "orderLineId": "1010", "factCoreId": "C1010", "issueCategory": "X",
                          "status": "PAYMENT_COMPLETED", "createdOn": d(4).replace(" ", "T") + "Z",
                          "compensationAmount": 250.0, "utr": "UTR9"}],
                "DBCC": []}
        sjit_out = {"MAIN": {"reasons": {"C9001": "TOO YOUNG", "C1005": "CLAIM ON IT"},
                             "results": {"C9001": {"result": "DUE (claims off)", "stock": "SHIPPED",
                                                   "checked": "20-Dec-2026 10:05"}}}}
        out["sjit"] = {"report": [name, base64.b64encode(csv_bytes(head, report)).decode()], "tickets": sjit,
                       "out": sjit_out}
        sj_builds = []
        prev = None
        for why in ("", "POD sheet not read"):
            dest = work / f"sjit_{len(sj_builds)}" / sjit_master.SJIT_MASTER
            out_ = sjit_out if not why else {}
            stats = sjit_master.build(work / "MYNTRA SPF MASTER.xlsx", work, TODAY, sjit, out_, prev, dest, why)
            sj_builds.append({"why": why, "master": base64.b64encode(dest.read_bytes()).decode(),
                              "data": base64.b64encode(dest.with_name(sjit_master.SJIT_DATA).read_bytes()).decode(),
                              "stats": stats})
            prev = dest
        out["sjit"]["builds"] = sj_builds
    SPEC.write_text(json.dumps(out, indent=1) + "\n")
    print(f"written {SPEC} ({SPEC.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
