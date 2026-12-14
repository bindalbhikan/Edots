"""The daily sale report's rules on made-up sources: its shadow bundle as the golden answer
(rust/fixtures/golden/sale.json).

`sale.pipeline.run` runs as on a back-fill of 28 Nov to 12 Dec 2026 on a made-up SALE REPORT.xlsx (a November sheet from
before Cocoblu had its own block, a December one with a Myntra account of its own and a few cells typed by hand), with
every outside service stubbed: OMSGuru's units, Flipkart FBF, Slikk (failing), two SJIT report files in a local folder
(the Myntra partner portal left out), the Daily OTP sheet's rows and the ERP's cancelled pieces. Nothing goes on the
network and the clock is fixed. The Rust test (crates/ultron-sales/tests/parity.rs) reruns the rules on the bundle and
must find no difference.
"""
from __future__ import annotations

import argparse
import functools
import json
import os
import tempfile
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

TODAY = date(2026, 12, 14)
FIRST, LAST = date(2026, 11, 28), date(2026, 12, 12)
NOV = ["AZ/FX/FBA", "MEESHO", "AJIO B2C", "FLIPKART", "FBF", "MYNTRA", "SJIT", "NYKAA", "SNAPDEAL", "TOTAL"]
DEC = ["AZ/FX/FBA", "COCOBLU", "MEESHO", "AJIO B2C", "FLIPKART", "FBF", "MYNTRA", "MYNTRA EXIM", "SJIT", "NYKAA",
       "TOTAL"]
# (day, block, metric) -> a value typed before the run
TYPED = {(date(2026, 12, 5), "MYNTRA", "RETURN"): 7, (date(2026, 12, 6), "FLIPKART", "RETURN"): 0,
         (date(2026, 12, 6), "MYNTRA", "CANCEL"): 4, (date(2026, 12, 7), "NYKAA", "RETURN"): "x",
         (date(2026, 12, 1), "MEESHO", "GROSS"): 99}


class FixedDate(date):
    @classmethod
    def today(cls):
        return TODAY


def sheet(wb, year: int, month: int, blocks: list[str]) -> None:
    import calendar
    ws = wb.create_sheet(f"{calendar.month_abbr[month].upper()}-{year % 100:02d}")
    ws["A1"] = datetime(year, month, 1)
    col = 2
    where = {}
    for block in blocks:
        ws.cell(2, col).value = block
        for k, metric in enumerate(("GROSS", "RETURN", "Cancel", "NET")):
            ws.cell(3, col + k).value = metric
            where[(block, metric.upper())] = col + k
        col += 4
    days = calendar.monthrange(year, month)[1]
    for i in range(days):
        d = date(year, month, i + 1)
        ws.cell(4 + i, 1).value = datetime(year, month, i + 1)
        for (day, block, metric), v in TYPED.items():
            if day == d and (block, metric) in where:
                ws.cell(4 + i, where[(block, metric)]).value = v
    ws.cell(4 + days, 1).value = "TOTAL"


def workbook(path: Path) -> None:
    from openpyxl import Workbook
    wb = Workbook()
    wb.remove(wb.active)
    sheet(wb, 2026, 11, NOV)
    sheet(wb, 2026, 12, DEC)
    wb.save(path)


def sjit_files(folder: Path) -> None:
    """Two Seller_Orders_Report downloads: an older one (data to 10 Dec 02:00, so whole to 9 Dec) and a newer one with
    capital headers (data to 12 Dec 21:00, whole to 12 Dec)."""
    head = "order line id,po_type,order status,created on,cancelled on,delivered on\n"
    (folder / "a.csv").write_text(head + "\n".join([
        "L1,SJIT,C,2026-11-28 10:00:00,,",
        "L2,FBM,F,2026-11-29 10:00:00,2026-11-30 09:00:00.123,",
        "L3,PPMP,C,2026-12-01 10:00:00,,",
        "L4,SJIT,F,2026-12-03 10:00:00,,",
        "L9,SJIT,C,2026-12-09 23:00:00,,2026-12-10 02:00:00",
        ",SJIT,C,2026-12-04 10:00:00,,",
        "L10,sjit,C,bad date,,",
    ]) + "\n", encoding="utf-8")
    head2 = "Order Line Id,PO_Type,Order Status,Created On,Cancelled On,Delivered On\n"
    (folder / "b.csv").write_text(head2 + "\n".join([
        "L1,SJIT,F,2026-11-28 10:00:00,2026-12-02 11:00:00,",
        "L5,FBM, F ,2026-12-11 10:00:00,2026-12-12 21:00:00,",
        "L6, Sjit ,C,2026-12-12 08:00:00,,",
        "L7,PPMP,C,2026-12-12 09:00:00,,",
    ]) + "\n", encoding="utf-8")


def oms_units():
    names = {"1": "Bindal - Amazon", "2": "Cocoblu Amazon", "3": "Meesho", "4": "AJIO", "5": "Flipkart",
             "6": "Myntra PPMP", "7": "Myntra Exim", "8": "Nykaa", "9": "Snapdeal", "10": "", "11": "Limeroad"}
    units = Counter()
    for k in range(15):
        d = FIRST + timedelta(days=k)
        for chid, q in (("1", 3), ("2", 1), ("3", 2), ("4", 1), ("5", 4), ("6", 5), ("8", 1), ("9", 2)):
            if (k + int(chid)) % 4:
                units[(d, chid)] += q + k % 3
    units[(date(2026, 12, 2), "7")] += 2
    units[(date(2026, 12, 3), "10")] += 1
    units[(date(2026, 12, 3), "99")] += 1
    units[(date(2026, 12, 4), "11")] += 1
    units[(date(2026, 12, 5), "5")] += 0
    return units, Counter(), names


def otp_rows() -> list[list[str]]:
    return [
        ["DATE", "PORTAL", "COUNT", "OTP", "STATUS", "Name"],
        ["05-12-2026", "Myntra_Main_TLPL_FL", "3", "1234", "RETURN", "a"],
        ["06-12-2026", "Flipkart", "2", "", "RETURN", ""],
        ["06-12-2026", "Flipkart", "1", "", "return", ""],
        ["07-12-2026", "Myntra_Exim_EK", "1", "", "RETURN", ""],
        ["07-12-2026", "Ajio Bluedart", "", "", "RETURN", ""],
        ["07-12-2026", "Nykaa", "2", "", "RETURN", ""],
        ["08-12-2026", "Xyz_Courier", "1", "", "RETURN", ""],
        ["08-12-2026", "", "1", "", "RETURN", ""],
        ["08-12-2026", "Amazon", "4", "", "PICKUP", ""],
        ["09-12-2026", "Slikk", "1", "", "RETURN", ""],
        ["20-12-2026", "Myntra", "1", "", "RETURN", ""],
        ["bad", "Myntra", "1", "", "RETURN", ""],
        ["10-12-2026", "Meesho", "1"],
        ["30-11-2026", "Meesho", " 2 ", "", "RETURN", ""],
    ]


def erp_rows() -> list[dict]:
    def row(remark, portal="MYNTRA", firm="EXPT", qty=1, voucher=datetime(2026, 12, 7), kind="Cancel"):
        return {"Stock Type": kind, "Trans. Remarks": remark, "Order Portal Name": portal, "Order Firm Name": firm,
                "Qty (Pcs.)": qty, "Voucher Date": voucher, "Voucher No.": "00740/GRP"}
    return [
        row("CANCLE 06-12-2026 NEW BARCODE"),
        row("CANCEL 06.12.26", firm="EXIM", qty="2.0"),
        row("CANCEL 06-12-2026", portal="FLIPKART", firm="-"),
        row("CANCEL 06-12-2026", portal="FSH", firm="-"),
        row("CANCEL 06-12-2026", portal=None, firm=None),
        row("CANCEL", voucher=datetime(2026, 12, 7)),
        row("CANCEL 13-08-2026 AND 14-08-26", voucher=datetime(2026, 12, 1)),
        row(None, voucher=datetime(2026, 10, 1)),
        row("CANCEL 30-11-2026"),
        row("CANCEL 06-12-2026", kind="Fresh"),
        row("CANCEL 09-12-2026", portal="SNAPDEAL", firm="-"),
        row("CANCEL 10-12-2026", portal="AMAZON", firm="-", qty=3),
        row("cancel 10/12/2026", portal=" cocoblu ", firm="-", qty=1.0),
    ]


def run() -> dict:
    from ultron.workings.core import rust_shadow
    from ultron.workings.portals import myntra
    from ultron.workings.sale import pipeline as p
    from ultron.workings.sale import sjit

    saved_env = {k: os.environ.get(k) for k in ("RUST_SHADOW", "SJIT_LOCAL_DIR", "SJIT_DRIVE_FOLDER_ID")}
    undo = {name: getattr(p, name) for name in ("date", "units_by_channel", "fbf_source", "slikk_source",
                                                "myntra_portal", "keep_other_accounts_alive", "otp_rows",
                                                "erp_rows")}
    undo_clients, undo_publish, undo_through = p.clients.omsguru, p.dashboard.publish, sjit.data_through
    undo_out = rust_shadow.output_dir
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        book = out / "SALE REPORT.xlsx"
        workbook(book)
        (out / "sjit").mkdir()
        sjit_files(out / "sjit")
        os.environ.update({"RUST_SHADOW": "1", "SJIT_LOCAL_DIR": str(out / "sjit"), "SJIT_DRIVE_FOLDER_ID": "",
                           "SALE_XLSX_PATH": str(book)})
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        p.date = FixedDate
        p.units_by_channel = lambda client, days, max_pages=80: oms_units()
        p.clients.omsguru = lambda: object()
        p.fbf_source = lambda days: (Counter({d: (d.day % 3) for d in days}), Counter({days[-1]: 1}))

        def no_slikk(days):
            raise RuntimeError("no SMS code in the Phone OTP sheet")
        p.slikk_source = no_slikk
        p.myntra_portal = lambda alerts: None
        p.keep_other_accounts_alive = lambda alerts: None
        p.otp_rows = otp_rows
        p.erp_rows = erp_rows
        p.dashboard.publish = lambda *a, **k: None
        sjit.data_through = functools.partial(myntra.data_through, today=TODAY)
        try:
            args = argparse.Namespace(snapshot=None, today=False, sjit_request=False, from_date=f"{FIRST}",
                                      to_date=f"{LAST}", days=0, no_drive=True, no_telegram=True)
            import contextlib
            import io
            with contextlib.redirect_stdout(io.StringIO()):
                p.run(args)
            return json.loads((out / "shadow" / "sale" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            for name, value in undo.items():
                setattr(p, name, value)
            p.clients.omsguru, p.dashboard.publish, sjit.data_through = undo_clients, undo_publish, undo_through
            rust_shadow.output_dir = undo_out
            os.environ.pop("SALE_XLSX_PATH", None)
            for k, v in saved_env.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v


if __name__ == "__main__":
    print(json.dumps(run(), indent=1)[:3000])
