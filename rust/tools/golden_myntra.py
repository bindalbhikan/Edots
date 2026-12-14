"""Write the Python Myntra workings' own answers for the Rust shadow tests (rust/fixtures/golden/myntra/*.json).

    python rust/tools/golden_myntra.py          (from the repo root or rust/, with Ultron installed)

Each case runs the production Python working (its real `run`, with MYNTRA_SHADOW on) on made-up portal answers and
files: nothing goes on the network, nothing is sent. The bundle the run records is the golden file; the Rust test
(crates/ultron-myntra/tests/golden.rs) runs the Rust port on its inputs and must give the same answers. CI
(.github/workflows/rust.yml) runs this again and fails when a file changes: Python changed, so the port must follow.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
from argparse import Namespace
from pathlib import Path

RUST = Path(__file__).resolve().parents[1]
OUT = RUST / "fixtures" / "golden" / "myntra"
sys.path.insert(0, str(RUST.parent / "src"))


def capture(bot: str, call) -> dict:
    """Run `call()` with the shadow recorder on; the bundle it saved."""
    with tempfile.TemporaryDirectory() as tmp:
        old = {k: os.environ.get(k) for k in ("MYNTRA_SHADOW", "ULTRON_OUTPUT")}
        os.environ.update(MYNTRA_SHADOW="1", ULTRON_OUTPUT=tmp)
        try:
            call()
        finally:
            for k, v in old.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v
        path = Path(tmp) / "shadow" / bot / "bundle.json"
        return json.loads(path.read_text(encoding="utf-8"))


class Patch:
    """Set attributes for one case and put them back after."""

    def __init__(self):
        self.undo = []

    def __call__(self, obj, name, value):
        self.undo.append((obj, name, getattr(obj, name)))
        setattr(obj, name, value)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        for obj, name, value in reversed(self.undo):
            setattr(obj, name, value)


def quiet(*_a, **_k):
    return None


# ---------------------------------------------------------------------------------------------------- myntra-payment

def payment() -> list[dict]:
    from ultron.workings.core import clients, dashboard, telegram
    from ultron.workings.myntra_payment import pipeline as m

    payouts = {
        "MAIN": [
            {"paymentDate": "2026-11-03", "utrNumber": "UTR1", "paymentMethod": "PREPAID", "amount": 125000.5},
            {"paymentDate": "2026-11-03 10:15:00", "utrNumber": "UTR1", "paymentMethod": "prepaid", "amount": 125100.25},
            {"paymentDate": "2026-11-17", "utrNumber": "UTR2", "paymentMethod": "Postpaid", "amount": "48210.75"},
            {"paymentDate": "2026-11-30", "utrNumber": 99123, "paymentMethod": "NEFT_ADJ", "amount": -312.4},
            {"paymentDate": "2026-12-01", "utrNumber": "UTR4", "paymentMethod": "prepaid", "amount": 7},
            {"paymentDate": "2026-10-31", "utrNumber": "UTR5", "paymentMethod": "prepaid", "amount": 9},
            {"paymentDate": "2026-11-21", "utrNumber": None, "paymentMethod": None, "amount": None},
        ],
        "DBCC": [{"paymentDate": "2026-12-02", "utrNumber": "X", "paymentMethod": "prepaid", "amount": 1.0}],
        "FMCC": [
            {"paymentDate": "2026-11-11", "utrNumber": "F1", "paymentMethod": "prepaid", "amount": 0.1},
            {"paymentDate": "2026-11-12", "utrNumber": "F2", "paymentMethod": "prepaid", "amount": 0.2},
            {"paymentDate": "2026-11-13", "utrNumber": "F3", "paymentMethod": "postpaid", "amount": 1234567.895},
        ],
    }

    class Portal:
        def __init__(self, account):
            if account == "EXIM":
                raise RuntimeError("login ended <please sign in again> & retry " + "x" * 200)
            self.account = account

        def payment_history(self, _start, _end):
            return payouts[self.account]

    cases = []
    for today in ("2026-12-03", "2026-01-03"):
        with Patch() as p:
            p(clients, "myntra", Portal)
            p(clients, "myntra_done", quiet)
            p(telegram, "send", quiet)
            p(dashboard, "publish", quiet)
            cases.append(capture(m.BOT, lambda t=today: m.run(Namespace(today=t, no_telegram=False))))
    return cases


# -------------------------------------------------------------------------------------------------------- myntra-otp

def fixed_now(module, when: str):
    """A datetime class for `module` whose now() is `when` (the recorded clock must not change between runs)."""
    from datetime import datetime

    class Fixed(datetime):
        @classmethod
        def now(cls, tz=None):
            return cls.fromisoformat(when)
    return Fixed


def otp() -> list[dict]:
    from ultron.workings.core import clients, telegram
    from ultron.workings.myntra_otp import pipeline as m

    codes = {
        ("MAIN", "PICKUP"): [{"courier": "MYS", "otc": "0451"}, {"courier": "MYE", "otc": "7781"}],
        ("MAIN", "RETURN"): [{"courier": "MYE", "otc": None}, {"courier": "MYS", "otc": "3310"}],
        ("DBCC", "PICKUP"): [{"courier": "MYE", "otc": "2290"}, {"courier": "XB", "otc": "1111"}],
        ("DBCC", "RETURN"): [{"courier": "MYS", "otc": "0451"}],
        ("FMCC", "PICKUP"): [{"courier": "MYE", "otc": "5050"}],
        ("FMCC", "RETURN"): [],
    }

    class Portal:
        def __init__(self, account):
            if account == "EXIM":
                raise RuntimeError("session <expired> " + "y" * 120)
            self.account = account

        def otc(self, _warehouse, trip):
            return codes[(self.account, trip)]

    class Sheet:
        def __init__(self, rows, fail=False):
            self.rows, self.fail = rows, fail

        def get_all_values(self):
            return [list(r) for r in self.rows]

        def update(self, *_a, **_k):
            if self.fail:
                raise ConnectionError("sheet write timed out")

        def append_rows(self, *_a, **_k):
            if self.fail:
                raise ConnectionError("sheet write timed out")

    today = [
        ["DATE", "PORTAL", "COUNT", "OTP", "STATUS", "Name"],
        ["13-12-2026", "Myntra_Main_TLPL_FL", "4", "0451", "PICKUP", "Bhikan"],
        ["14-12-2026", "Myntra_Main_TLPL_EK", "", "9999", "PICKUP", "Bhikan"],
        ["14-12-2026", "Myntra_DBCC_MMRJ", "", "1234", "pickup", "Ravi", "EK"],
        ["14-12-2026", "Myntra_FF X MUR CC_BOAT_EK", "12", "4040", "PICKUP", "Team"],
        [" 14-12-2026 ", "Myntra_Main_TLPL_FL", "", "3310", "RETURN"],
    ]
    cases = []
    for when, retry, rows, fail, no_sheet in [
        ("2026-12-14 11:00:05", False, today, False, False),
        ("2026-12-14 11:40:00", True, today + [["14-12-2026", "Myntra_Main_TLPL_FL", "", "0451", "PICKUP"],
                                                ["14-12-2026", "Myntra_DBCC_MMRJ_EK", "", "2290", "PICKUP"],
                                                ["14-12-2026", "Myntra_DBCC_MMRJ_XB", "", "1111", "PICKUP"],
                                                ["14-12-2026", "Myntra_Main_TLPL_EK", "", "7781", "PICKUP"],
                                                ["14-12-2026", "Myntra_FF X MUR CC_BOAT_EK", "", "5050", "PICKUP"]],
         False, False),
        ("2026-12-14 11:40:00", True, today, True, False),
        ("2026-12-15 11:00:00", False, today, False, True),
    ]:
        with Patch() as p:
            p(clients, "myntra", Portal)
            p(telegram, "send", quiet)
            p(m, "datetime", fixed_now(m, when))
            p(m, "otp_sheet", lambda r=rows, f=fail: Sheet(r, f))
            args = Namespace(retry=retry, no_sheet=no_sheet, no_telegram=False)
            cases.append(capture(m.BOT, lambda a=args: m.run(a)))
    return cases

# -------------------------------------------------------------------------------------------------------- myntra-tat

def tat() -> list[dict]:
    import io
    import zipfile
    from datetime import datetime as dt

    from ultron.workings.core import clients, telegram
    from ultron.workings.myntra_tat import pipeline as m
    from ultron.workings.portals import myntra as mp
    from ultron.workings.portals import myntra_api
    from ultron.workings.return_analysis import sources

    head = "order line id,order tracking number,courier code,order status,seller order id,po_type,created on,packed on,fmpu date,cancelled on"
    main_rows = [
        # created inside 06..12 Dec; pickup on time, late, missing; packed late or never
        "1,awb1,ek,C,SO1,ppmp,2026-12-06 10:00:00.000,2026-12-07 09:00:00.000,2026-12-07 15:00:00.000,",
        "2,AWB2,EK,C,SO2,PPMP,2026-12-07 11:00:00.000,2026-12-08 18:00:00.000,2026-12-09 10:00:00.000,",
        "3,AWB3,EK,C,SO3,SJIT,2026-12-08 12:00:00,,,",
        "4,AWB4,DELHIVERY,C,SO4,PPMP,2026-12-09,2026-12-10 08:00:00.000,2026-12-10 20:00:00.000,",
        "5,AWB5,,C,SO5,PPMP,2026-12-12 23:59:59.000,,,",
        "6,AWB6,EK,F,SO6,PPMP,2026-12-10 10:00:00.000,,,2026-12-10 12:00:00.000",
        "7,,EK,C,SO7,PPMP,2026-12-10 10:00:00.000,,,",
        "8,AWB8,EK,C,SO8,PPMP,2026-12-05 10:00:00.000,,2026-12-06 10:00:00.000,",
        "9,AWB2,EK,C,SO9,PPMP,2026-12-07 11:00:00.000,,,",
        "10,AWB10,XPRESSBEES,C,SO10,PPMP,2026-12-11 10:00:00.000,2026-12-11 12:00:00.000,2026-12-12 09:00:00.000,",
        "11,AWB11,XPRESSBEES,C,SO11,PPMP,2026-12-11 10:00:00.000,,2026-12-11 09:00:00.000,",
        "12,AWB12,EK,C,SO12,PPMP,bad date,,,",
        "13,AWB13,EK,C,SO13,PPMP,2026-12-12 10:00:00.000,,,",
    ]
    # eight XB orders of DBCC, one on time: 12.5% rounds to 12 (half to even)
    dbcc_rows = [f"{20 + i},D{i},XB,C,DS{i},PPMP,2026-12-08 10:00:00.000,2026-12-08 11:00:00.000,"
                 f"2026-12-0{8 if i == 0 else 9} 09:00:00.000," for i in range(8)]
    dbcc_rows += ["40,D40,MYE,C,DS40,PPMP,2026-12-10 10:00:00.000,,2026-12-10 11:00:00.000,",
                  "41,D41,MYE,C,DS41,PPMP,2026-12-10 10:00:00.000,,2026-12-11 11:00:00.000,"]

    def csv(rows):
        return (head + "\n" + "\n".join(rows) + "\n").encode()

    def zipped(data):
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as z:
            z.writestr("Seller_Orders_Report.csv", data)
        return buf.getvalue()

    sla = {f"AWB{i}": dt(2026, 12, 6 + i % 7, 12) for i in range(1, 14)}
    sla.update({f"D{i}": dt(2026, 12, 8, 23) for i in range(8)})
    sla.update({"D40": dt(2026, 12, 10, 23), "AWB13": dt(2026, 12, 14, 12)})
    api = {"SO2": dt(2026, 12, 9, 12), "SO10": dt(2026, 12, 11, 23)}

    class Portal:
        def __init__(self, account, files, covered):
            self.account, self.files, self.covered = account, files, covered

        def reports(self, days, wait_minutes=0, ask=True):
            assert ask is False
            return self.files, set(days) - self.covered

        def cookies(self):
            return {}

    class Api:
        def __init__(self, account):
            self.account = account

        def lines_of(self, sos, skip_failed=False):
            if self.account == "DBCC":
                raise ConnectionError("seller api 503")
            return [{"sellerOrderId": s, "packByTime": api.get(s)} for s in sos if s != "SO13"]

    cases = []
    for when, accounts, fail in [("2026-12-14 08:30:00", ["MAIN", "DBCC", "FMCC"], True),
                                 ("2026-12-14 21:00:00", ["MAIN"], False)]:
        def portal(account, fail=fail):
            if account == "FMCC" and fail:
                raise RuntimeError("session <expired> " + "z" * 100)
            if account == "MAIN":
                return Portal(account, [("old.csv", csv(main_rows[:3])), ("new.csv", csv(main_rows))], set())
            return Portal(account, [("dbcc.zip", zipped(csv(dbcc_rows)))], {dt(2026, 12, 6).date()})

        with Patch() as p:
            p(m, "ACCOUNTS", accounts)
            p(m, "time", Namespace(sleep=quiet))
            p(sources, "myntra_portal", portal)
            p(mp, "save_to_worker", quiet)
            p(clients, "omsguru", lambda: None)
            p(m, "order_lines", lambda _c, _d: ([{"awb": a, "sla": t} for a, t in sla.items()]
                                                + [{"awb": "", "sla": None}], None))
            p(myntra_api.MyntraApi, "for_account", staticmethod(lambda account, _client: Api(account)))
            p(telegram, "send", quiet)
            p(m, "datetime", fixed_now(m, when))
            cases.append(capture(m.BOT, lambda: m.run(Namespace(no_telegram=False))))
    return cases

# ---------------------------------------------------------------------------------------------------- myntra-expense

def expense() -> list[dict]:
    import io
    from datetime import date

    import pypdfium2 as pdfium

    from ultron.workings.core import clients, dashboard, telegram
    from ultron.workings.myntra_expense import pipeline as m

    def blank_pdf() -> bytes:
        doc = pdfium.PdfDocument.new()
        doc.new_page(200, 200)
        buf = io.BytesIO()
        doc.save(buf)
        doc.close()
        return buf.getvalue()

    pdf = blank_pdf()

    def total_line(qty, unit, base, igst, cgst, sgst, total, igst_blank=False):
        cells = [f"{qty}", f"Rs {unit}", f"Rs {base}", "Rs" if igst_blank else f"Rs {igst}", f"Rs {cgst}", f"Rs {sgst}",
                 f"Rs {total}"]
        return "Tax Invoice\nItem Rs 1.00 x\nTotal " + " ".join(cells) + "\nAmount in Words: Rs 99.99 only\n"

    def inv(no, kind, when, amount, service="", sub=None, orig=None, pdf_ok=None):
        d = {"invoiceNumber": no, "documentType": kind, "invoiceDate": when, "totalAmount": amount,
             "serviceType": service, "invoiceSubType": sub, "originalInvoiceNumber": orig}
        if pdf_ok is not None:
            d["isInvoicePdfAvailable"] = pdf_ok
        return d

    texts = {
        "MI-1": total_line(3, "1,000.00", "10,000.50", "1,800.09", "0.00", "0.00", "11,800.59"),
        "MI-2": total_line(1, "500.00", "500.00", "", "45.00", "45.00", "590.00", igst_blank=True),
        "RVP-1": total_line(1, "50.00", "50.00", "9.00", "0.00", "0.00", "59.00"),
        "CN-1": total_line(1, "200.00", "-200.00", "-36.00", "0.00", "0.00", "-236.00"),
        "DN-1": "no total line here",
        "MI-3": total_line(1, "10.00", "10.00", "1.80", "0.00", "0.00", "99.00"),
        "OLD-1": total_line(1, "5.00", "4.24", "0.76", "0.00", "0.00", "5.00"),
        "D-1": total_line(2, "0.125", "1,234,567.125", "222,222.08", "0.00", "0.00", "1,456,789.21"),
    }
    listed = {
        "MAIN": [
            inv("MI-2", "marketPlaceSellerInvoice", "2026-11-20T10:00:00", "590.00", "COMMISSION"),
            inv("MI-1", "marketPlaceSellerInvoice", "2026-11-05T09:00:00", 11800.59, "LOGISTICS", "FWD"),
            inv("CN-1", "marketPlaceSellerCreditNote", "2026-11-12", 200, "COMMISSION", None, "MI-1"),
            inv("RVP-1", "rvpSellerInvoice", "2026-11-30", 59.0, "RVP"),
            inv("DN-1", "marketPlaceSellerCommercialDN", "2026-11-15", "75.5", ""),
            inv("MI-1", "marketPlaceSellerInvoice", "2026-11-05T09:00:00", 11800.59, "LOGISTICS", "FWD"),
            inv("RV-9", "receiptVoucher", "2026-11-16", 10, "X"),
            inv("MI-3", "marketPlaceSellerInvoice", "2026-11-18", 11.8, "COMMISSION"),
            inv("NP-1", "marketPlaceSellerInvoice", "2026-11-19", 25, "ADS", pdf_ok=False),
            inv("OLD-1", "marketPlaceSellerInvoice", "2026-10-31", 5, "ADS"),
            inv("OLD-1", "marketPlaceSellerInvoice", "2026-10-31", 5, "ADS"),
            inv("OLD-2", "marketPlaceSellerInvoice", "2026-10-31", 6, "ADS"),   # its PDF fails: MAIN Oct not read
        ],
        "DBCC": [inv("D-1", "marketPlaceSellerInvoice", "2026-11-02", 1456789.21, "LOGISTICS")],
        "FMCC": [],
    }

    class Portal:
        asked = [""]

        def __init__(self, account):
            if account == "EXIM":
                raise RuntimeError("login <expired> " + "q" * 200)
            self.account = account

        def invoices(self, _start, _end):
            return [dict(d) for d in listed[self.account]]

        def invoice_pdf(self, no):
            Portal.asked[0] = no
            return pdf

    def pdf_text(_data):
        if Portal.asked[0] not in texts:
            raise OSError(f"PDF {Portal.asked[0]} could not be read")
        return texts[Portal.asked[0]]

    cases = []
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        # the year's workbook as written before: an earlier month, and November rows of MAIN (read again: replaced)
        # and of EXIM (not read this time: kept)
        def old(acc, month, no, service, total, taxable):
            return {"ACCOUNT": acc, "MONTH": month, "INVOICE DATE": date.fromisoformat(month + "-10"), "INVOICE NO": no,
                    "DOCUMENT": "INVOICE", "SERVICE": service, "SUB TYPE": "", "ORIGINAL INVOICE": "",
                    "TAXABLE": taxable, "GST": None if taxable is None else round(total - taxable, 2), "TOTAL": total,
                    "PORTAL AMOUNT": total, "EXPENSE": total, "EXPENSE TAXABLE": taxable,
                    "EXPENSE GST": None if taxable is None else round(total - taxable, 2), "PDF": "X.pdf"}
        m.write_year(out / "MYNTRA EXPENSE 2026.xlsx", [
            old("MAIN", "2026-10", "O-1", "ADS", 100.0, 84.75), old("EXIM", "2026-11", "E-1", "", 0.1, None),
            old("MAIN", "2026-11", "GONE-1", "ADS", 9.0, 7.63), old("EXIM", "2026-10", "E-0", "LOGISTICS", 0.2, 0.17)])
        for today, spec in [("2026-12-07", ""), ("2026-12-07", "2026-10:2026-11")]:
            with Patch() as p:
                p(clients, "myntra", Portal)
                p(clients, "myntra_done", quiet)
                p(m, "pdf_text", pdf_text)
                p(m, "output_dir", lambda _name: out)
                p(telegram, "send", quiet)
                p(telegram, "send_document", quiet)
                p(dashboard, "publish", quiet)
                args = Namespace(today=today, months=spec, no_upload=True, no_telegram=False)
                cases.append(capture(m.BOT, lambda a=args: m.run(a)))
    return cases


CASES = {"payment": payment, "otp": otp, "tat": tat, "expense": expense}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    import logging
    logging.disable(logging.CRITICAL)
    for name, make in CASES.items():
        for i, bundle in enumerate(make(), 1):
            path = OUT / f"{name}_{i}.json"
            path.write_text(json.dumps(bundle, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
            print(f"wrote {path.relative_to(RUST.parent)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
