"""The made-up AJIO SPF work folder for the master build's shadow (ajio_engine.rs, golden_shadow.py "ajio-master-build"):
the master (RETURN DELIVERED, RETURN IN TRANSIT) in a look of its own, the bot's data file with an older INPUT LOG, and
input/ with two returns reports (one an exact copy), a stray workbook, OMS Guru and manual sheets, a GRN, the returns POD
register, a ticket export with its comments, the dispatch register, a Credit Note Report and a vendor ledger. All invented.

The repo keeps no xlsx (.gitignore), so the files are kept as rust/fixtures/ajio_engine.json (each file's bytes in
base64 and its modified time) and written out by `materialize` (Python) and ajio_engine.rs `write_fixture` (the Rust
test). Usage: uv run python rust/tools/ajio_engine_fixtures.py (writes the JSON).
"""
from __future__ import annotations

import base64
import io
import json
import re
import zipfile
from datetime import datetime, timezone
from pathlib import Path

from openpyxl import Workbook
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side

SPEC = Path(__file__).resolve().parent.parent / "fixtures" / "ajio_engine.json"

REPORT = ["RETURN ORDER NUMBER", "Return Created Date", "POB ID", "SELLER SKU", "FWD B2B INVOICE No",
          "FWD B2B Invoice Amt", "FWD AWB", "FWD Carrier Name", "Return AWB No", "Return Status",
          "3PL Delivery Status", "Return Delivered Date", "Delivery Challan Date", "Delivery Challan No",
          "Credit Note Value", "Credit Note Posting Status", "Credit Note Acceptance date", "Cust Order No",
          "FWD Seller Order ID", "Return QTY", "EAN"]
OURS = ["COURIER PICKUP", "RETURN MONTH", "AGE (DAYS)", "CLAIM STATUS", "CLAIM TYPE", "OMSGURU STATUS",
        "OMS RECEIVED DATE", "MANUAL RETURN STATUS", "FINAL RETURN STATUS", "TICKET ID", "STATUS", "SUBISSUETYPE",
        "SELLER LAST COMMENT", "lastCommentText", "G4 PAYMENT", "IC REVERSE", "IMPORTED ON", "REMARK"]
MASTER = REPORT + OURS


def stable(data: bytes) -> bytes:
    """The workbook's bytes with the zip times and document dates fixed, so the JSON only changes with the data."""
    src = zipfile.ZipFile(io.BytesIO(data))
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for item in src.infolist():
            body = src.read(item.filename)
            if item.filename == "docProps/core.xml":
                body = re.sub(rb"(<dcterms:(created|modified)[^>]*>)[^<]*", rb"\g<1>2026-01-01T00:00:00Z", body)
            info = zipfile.ZipInfo(item.filename, (1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, body)
    return out.getvalue()


def saved(wb: Workbook) -> bytes:
    buf = io.BytesIO()
    wb.save(buf)
    return stable(buf.getvalue())


def sheet_book(sheets: list[tuple[str, list[list]]]) -> Workbook:
    wb = Workbook()
    wb.remove(wb.active)
    for name, rows in sheets:
        ws = wb.create_sheet(name)
        for row in rows:
            ws.append(row)
    return wb


def d(s: str) -> datetime:
    return datetime.strptime(s, "%Y-%m-%d")


def master_row(**kw) -> list:
    return [kw.get(h.replace(" ", "_").replace("(", "").replace(")", "").replace("-", "_"), None) for h in MASTER]


def report_rows(lines: list[dict]) -> list[list]:
    return [REPORT] + [[line.get(h) for h in REPORT] for line in lines]


def line(n: int, pob: str, sku: str, created: str, status: str = "RETURN_CREATED", carrier: str = "In Transit",
         delivered: str | None = None, challan: str | None = None, amount: str = "1200.0", awb: str | None = None,
         fwd: str | None = None, order: str | None = None, invoice: str | None = None, cn_status: str | None = None,
         cn_date: str | None = None, ro: str | None = None) -> dict:
    return {"RETURN ORDER NUMBER": ro or f"RO{n:04d}", "Return Created Date": created, "POB ID": pob, "SELLER SKU": sku,
            "FWD B2B INVOICE No": invoice or f"INV{n:04d}", "FWD B2B Invoice Amt": amount,
            "FWD AWB": fwd if fwd is not None else f"{5100000 + n}", "FWD Carrier Name": "Delhivery",
            "Return AWB No": awb or f"{7100000 + n}", "Return Status": status, "3PL Delivery Status": carrier,
            "Return Delivered Date": delivered, "Delivery Challan Date": challan, "Delivery Challan No": f"{9100 + n}",
            "Credit Note Value": "-" + amount, "Credit Note Posting Status": cn_status,
            "Credit Note Acceptance date": cn_date, "Cust Order No": order or f"FN{n:06d}",
            "FWD Seller Order ID": f"{3300 + n}", "Return QTY": "1", "EAN": "8901234567890123"}


def master_book() -> Workbook:
    """The master as the team has kept it: green report columns, yellow ours, a bordered and centred ticket header,
    widths, number formats, an Arial remark column, frozen at C2."""
    wb = Workbook()
    ws = wb.active
    ws.title = "RETURN DELIVERED"
    tr = wb.create_sheet("RETURN IN TRANSIT")
    green, yellow = PatternFill("solid", fgColor="C8F7C8"), PatternFill("solid", fgColor="FFFF00")
    thin = Side(style="thin", color="FF808080")
    days = ("Return Created Date", "Return Delivered Date", "Delivery Challan Date", "Credit Note Acceptance date",
            "OMS RECEIVED DATE", "IMPORTED ON")
    for sheet in (ws, tr):
        for c, h in enumerate(MASTER, start=1):
            cell = sheet.cell(1, c, h)
            cell.font = Font(name="Calibri", size=11, bold=True, color="FF1F1F1F")
            cell.fill = green if h in REPORT else yellow
            if h == "TICKET ID":
                cell.alignment = Alignment(horizontal="center", vertical="center", wrap_text=True)
                cell.border = Border(left=thin, right=thin, top=thin, bottom=thin)
        for c, h in enumerate(MASTER, start=1):
            letter = sheet.cell(1, c).column_letter
            if h in ("RETURN ORDER NUMBER", "SELLER SKU", "REMARK"):
                sheet.column_dimensions[letter].width = 24.5
            elif h in days:
                sheet.column_dimensions[letter].width = 13.0
            if h == "Credit Note Acceptance date":
                sheet.column_dimensions[letter].number_format = "dd-mmm-yy"
        sheet.freeze_panes = "C2"

    def put(sheet, rows):
        for r, row in enumerate(rows, start=2):
            for c, (h, v) in enumerate(zip(MASTER, row, strict=True), start=1):
                if v is None:
                    continue
                cell = sheet.cell(r, c, v)
                if h in days:
                    cell.number_format = "dd-mm-yyyy"
                elif h in ("FWD B2B Invoice Amt", "Credit Note Value", "G4 PAYMENT", "IC REVERSE"):
                    cell.number_format = "#,##0.00"
                elif h == "TICKET ID":
                    cell.number_format = "0"
                if h == "REMARK":
                    cell.font = Font(name="Arial", size=9, italic=True)

    def row(n, pob, sku, created, **kw):
        base = line(n, pob, sku, created, **{k: v for k, v in kw.items() if k in line.__code__.co_varnames})
        values = {h: base.get(h) for h in REPORT}
        for h in ("FWD B2B Invoice Amt", "Credit Note Value"):
            values[h] = float(values[h])
        for h in ("Return Created Date", "Return Delivered Date", "Delivery Challan Date", "Credit Note Acceptance date"):
            if values[h]:
                values[h] = d(values[h])
        for h in ("FWD AWB", "Return AWB No", "Delivery Challan No", "FWD Seller Order ID", "Return QTY", "EAN"):
            if values[h] not in (None, ""):
                values[h] = int(values[h])
        values.update({h: kw.get(h) for h in OURS if h in kw})
        return [values.get(h) for h in MASTER]

    delivered = [
        row(1, "POB1", "LEA-COORD-1-M", "2026-10-02", status="RETURN_DELIVERED", carrier="Return Delivered",
            delivered="2026-10-09", challan="2026-10-09", **{"OMSGURU STATUS": "Return Received",
                                                             "OMS RECEIVED DATE": d("2026-10-11")}),
        row(2, "POB1", "LEA-COORD-2-L", "2026-10-20", status="RETURN_DELIVERED", carrier="Return Delivered",
            delivered="2026-10-28", challan="2026-10-28", **{"TICKET ID": 880012, "STATUS": "OPEN",
                                                             "REMARK": "asked the hub twice"}),
        row(3, "POB2", "MUR-SHIRT-9-S", "2026-09-01", status="CREDIT_NOTE_CREATED", carrier="Return Delivered",
            delivered="2026-09-08", challan="2026-09-08", cn_status="POSTING_COMPLETED", cn_date="2026-09-20",
            **{"G4 PAYMENT": 1200.0, "MANUAL RETURN STATUS": "Return Received"}),
        row(4, "POB2", "MUR-SHIRT-9-M", "2026-11-03", status="RETURN_PROCESSED", carrier="Return Delivered",
            delivered="2026-11-10", challan="2026-11-10", amount="850.5"),
        # the same invoice + SKU twice: the older return loses, its typed ticket kept
        row(5, "POB1", "LEA-COORD-5-M", "2026-08-01", status="RETURN_DELIVERED", carrier="Return Delivered",
            delivered="2026-08-07", ro="RO0005A", **{"TICKET ID": 880055, "STATUS": "CLOSED"}),
        row(5, "POB1", "LEA-COORD-5-M", "2026-11-15", status="RETURN_DELIVERED", carrier="Return Delivered",
            delivered="2026-11-21", ro="RO0005B"),
    ]
    transit = [
        row(6, "POB1", "LEA-TEE-6-M", "2026-11-25", **{"COURIER PICKUP": "Not Picked Up"}),
        row(7, "POB2", "FSH-DRESS-7-XL", "2026-09-05", carrier="Pickup Cancelled by customer"),
        row(8, "POB2", "FSH-DRESS-8-S", "2026-08-20", **{"G4 PAYMENT": 999.0, "IC REVERSE": "#N/A"}),
        # one parcel, one SKU, two invoices: the AWB collapse keeps one
        row(9, "POB1", "LEA-TEE-9-L", "2026-12-01", awb="7200009", fwd="5200009"),
        row(10, "POB1", "LEA-TEE-9-L", "2026-12-02", awb="7200009", fwd="5200009", **{"REMARK": "same parcel"}),
    ]
    put(ws, delivered)
    put(tr, transit)
    return wb


def data_book() -> Workbook:
    wb = Workbook()
    log = wb.active
    log.title = "SPF BOT LOG"
    log.append(["RUN", "RAISED", "REPLIED", "TOTAL"])
    log.append([datetime(2026, 12, 13, 9, 0), 2, 1, "=B2+C2"])
    log.append([datetime(2026, 12, 14, 9, 0), 0, 3, "=B3+C3"])
    log.column_dimensions["A"].width = 18
    inp = wb.create_sheet("INPUT LOG")
    inp.append(["ACCOUNT", "FROM", "TO", "ROWS", "FILE FROM", "FILE TO", "FILE", "PROCESSED ON"])
    inp.append(["POB1", d("2026-08-01"), d("2026-08-30"), 12, d("2026-08-01"), d("2026-08-31"),
                "2026-08-01 to 2026-08-31.xlsx", d("2026-09-01")])
    inp.append(["POB2", d("2026-09-01"), d("2026-09-29"), 7, d("2026-09-01"), d("2026-09-30"),
                "2026-09-01 to 2026-09-30.xlsx", d("2026-10-01")])
    inp.append(["", d("2026-09-01"), d("2026-09-29"), 1, None, None, "dropped.xlsx", None])
    return wb


def files() -> list[dict]:
    """(path under in/, bytes, modified day) of every file."""
    out: list[tuple[str, bytes, str]] = []
    out.append(("AJIO MASTER.xlsx", saved(master_book()), "2026-12-14"))
    out.append(("AJIO SPF BOT DATA.xlsx", saved(data_book()), "2026-12-14"))
    # the November portal export: updates, a newer return, an older report line, new returns
    nov = [
        line(1, "POB1", "LEA-COORD-1-M", "2026-10-02", status="RETURN_PROCESSED", carrier="Return Delivered",
             delivered="2026-10-09", challan="2026-10-09"),
        line(2, "POB1", "LEA-COORD-2-L", "2026-10-20", status="RETURN_CREATED", carrier="In Transit"),
        line(4, "POB2", "MUR-SHIRT-9-M", "2026-11-03", status="CREDIT_NOTE_CREATED", carrier="Return Delivered",
             delivered="2026-11-10", challan="2026-11-10", amount="850.5"),
        line(11, "POB2", "MUR-SHIRT-11-S", "2026-11-12", status="RETURN_DELIVERED", carrier="Return Delivered",
             delivered="2026-11-30", challan="2026-11-30", amount="640.0"),
        line(12, "POB1", "LEA-COORD-12-XS", "2026-11-28", fwd=""),
        line(13, "POB2", "FSH-DRESS-13-M", "2026-11-05", status="RETURN_DELIVERED", carrier="Return Delivered",
             delivered="2026-11-09", order="FN000013"),
        line(14, "POB2", "FSH-DRESS-13-L", "2026-11-05", status="RETURN_DELIVERED", carrier="Return Delivered",
             delivered="2026-11-09", order="FN000013", invoice="INV0013"),
    ]
    out.append(("input/AJIO_DropShip_Rtv_Report_2026-11.xlsx", saved(sheet_book([("Sheet1", report_rows(nov))])),
                "2026-12-03"))
    dec = [
        line(9, "POB1", "LEA-TEE-9-L", "2026-12-01", awb="7200009", fwd="5200009", status="RETURN_DELIVERED",
             carrier="Return Delivered", delivered="2026-12-08"),
        line(15, "POB1", "LEA-TEE-15-M", "2026-12-04", amount="499.0"),
        line(16, "POB2", "MUR-SHIRT-16-M", "2026-12-06", status="RETURN_DELIVERED", carrier="Return Delivered",
             delivered="2026-12-12", challan="2026-12-12", amount="1100.0"),
    ]
    dec_bytes = saved(sheet_book([("Sheet1", report_rows(dec))]))
    out.append(("input/RTV Report/2026-12-01 to 2026-12-10.xlsx", dec_bytes, "2026-12-11"))
    out.append(("input/report copy.xlsx", dec_bytes, "2026-12-12"))
    out.append(("input/notes.xlsx", saved(sheet_book([("Sheet1", [["NOTE"], ["call the hub"]])])), "2026-12-12"))
    oms_head = ["DATE", "Return Log ID", "Order Number", "Invoice Number", "FWD Tracker", "Return Tracker",
                "Item SkuCode", "Order Status", "Received On"]
    oms = [oms_head,
           ["2026-10-11", "L1", "3304", "INV0004", "5100004", "7100004", "SHIRT-9-M", "Return Received", "2026-11-14"],
           ["2026-12-09", "L2", "3316", "INV0016", "5100016", "7100016", "SHIRT-16-M", "Pending", None],
           ["2026-11-30", "L3", "3311", "INV0011", "5100011", "7100011", "OTHER-SKU", "Partial Return Received",
            "2026-12-01"],
           ["2026-10-01", "L4", "3301", "INV0001", "", "", "COORD-1-M", "Return Received", None]]
    out.append(("AJIO RETURN SHEET OMS GURU.xlsx", saved(sheet_book([("Sheet1", oms)])), "2026-12-14"))
    out.append(("input/Manual Sheet/AJIO RETURN SHEET OMS GURU (copy).xlsx",
                saved(sheet_book([("Sheet1", [oms_head, oms[1],
                                              ["2026-12-10", "L5", "3315", "INV0015", "5100015", "7100015",
                                               "TEE-15-M", "Cancelled Return Received", "2026-12-10"]])])),
                "2026-12-14"))
    manual = [["DATE", "REF ID", "SKU", "QTY", "STATUS", "WRONG ID", "TICKET"],
              ["2026-11-15", "7100002", "LEA-COORD-2-L", 1, "RECD", None, None],
              ["2026-11-16", "INV0007", "FSH-DRESS-7-XL", 1, "1-NOT RECD", None, None],
              ["2026-11-18", "XYZ", "FSH-DRESS-7-XL", 1, "red", "5100007", None]]
    out.append(("AJIO RETURN SHEET MANUAL.xlsx", saved(sheet_book([("Sheet1", manual)])), "2026-12-14"))
    grn = [["Voucher Date", "Order Item Id", "Portal", "Order Tracking Id"],
           ["2026-11-20", "NAN-FN000013-1", "AJIO", "-"],
           ["2026-12-13", "", "NAN-FN000016-2", "7100016"],
           ["2026-12-01", "MYN-123", "MYNTRA", "9999999"]]
    out.append(("input/GRN Dec.xlsx", saved(sheet_book([("Sheet1", grn)])), "2026-12-14"))
    pods = [["AWB", "DATE", "AWB STATUS"], ["7100015", "2026-12-09", "DELIVERED"], ["7100006", "2026-11-01", "ACCEPTED"],
            ["7100012", "2026-12-02", "REFUSED"]]
    out.append(("input/RETURN PODS.xlsx", saved(sheet_book([("PODS", pods)])), "2026-12-14"))
    tickets = [["ticketId", "status", "subIssueType", "createdDate", "forwardInvoiceNumber", "skuId"],
               ["990001", "OPEN", "Return not received", "2026-12-05T10:30:00", "INV0002", "LEA-COORD-2-L"],
               ["990002", "RESOLVED", "Wrong return", "2026-11-28T08:00:00", "INV0011", "MUR-SHIRT-11-S"],
               ["990003", "OPEN", "TDS", "2026-12-01T08:00:00", "", ""]]
    comments = [["ticketId", "seq", "side", "authorName", "createdAt", "content"],
                ["990001", 1, "SELLER", "Bindal", "2026-12-05T10:31:00", "Parcel not received at the warehouse"],
                ["990001", 2, "AGENT", "Seller Support", "2026-12-07T12:00:00", "We are checking with the courier"],
                ["990002", 1, "SELLER", "Bindal", "2026-11-28T08:05:00", "Wrong item came back"]]
    out.append(("input/TICKET export.xlsx", saved(sheet_book([("Tickets", tickets), ("Comments", comments)])),
                "2026-12-14"))
    dispatch = [["Order Portal Name", "Order ID", "SKU Code", "Voucher Date", "Voucher No."],
                ["AJIO", "5100002", "COORD-2-L", "2026-09-30", "DV-1002"],
                ["AJIO DROPSHIP", "5100011", "SHIRT-77-S", "2026-10-30", "DV-1011"],
                ["MYNTRA", "5100004", "SHIRT-9-M", "2026-10-01", "DV-9"]]
    out.append(("input/DISPATCH register.xlsx", saved(sheet_book([("Sheet1", dispatch)])), "2026-12-14"))
    notes = [["INVOICE_NUMBER", "RECEIVING_DATE", "REMARKS"], ["INV0004", "2026-11-25", "POSTING_COMPLETED"],
             ["INV0016", "2026-12-13", "NEW"], ["INV0011", "2026-12-03", "POSTING_COMPLETED"]]
    out.append(("input/CreditNoteReports_dec.xlsx", saved(sheet_book([("Sheet1", notes)])), "2026-12-14"))
    ledger = [["DT", "AMOUNT", "DOCNO", "REFERENCE", "PONO", "CLEARINGDOCUMENTDATE"],
              ["G4", -1200, "D1", "INV0001", "", "2026-11-01"],
              ["G4", -640, "D2", "INV0011", "", ""],
              ["IC", 850.5, "D3", "", "9104", ""],
              ["G4", -2000, "D4", "INV0013", "", "2026-12-01"],
              ["G4", -999, "D5", "INV0008", "", ""],
              ["G4", -1200, "D1", "INV0001", "", "2026-11-01"]]
    out.append(("input/PAYMENT ledger.xlsx", saved(sheet_book([("Sheet1", ledger)])), "2026-12-14"))
    noon = lambda day: datetime.strptime(day, "%Y-%m-%d").replace(hour=12, tzinfo=timezone.utc).timestamp()  # noqa: E731
    return [{"path": "in/" + p, "b64": base64.b64encode(b).decode(), "mtime": noon(day)} for p, b, day in out]


def materialize(root: Path, spec: dict | None = None) -> None:
    """Write the fixture's files under `root`, each with its modified time."""
    import os
    spec = spec or json.loads(SPEC.read_text(encoding="utf-8"))
    for f in spec["files"]:
        path = root / f["path"]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(base64.b64decode(f["b64"]))
        if f.get("mtime") is not None:
            os.utime(path, (f["mtime"], f["mtime"]))


if __name__ == "__main__":
    SPEC.write_text(json.dumps({"files": files()}, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {SPEC}")
