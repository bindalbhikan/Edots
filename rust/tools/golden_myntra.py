"""Write the Python Myntra workings' own answers for the Rust shadow tests (rust/fixtures/golden/myntra/*.json).

    python rust/tools/golden_myntra.py          (from the repo root or rust/, with Ultron installed)

Each case runs the production Python working (its real `run`, or for grouping, SPF and the calculator the steps `run` calls, with
MYNTRA_SHADOW on) on made-up portal answers and files: nothing goes on the network, nothing is sent. The bundle the run records is the golden file; the Rust test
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

# -------------------------------------------------------------------------------------------------------- myntra-ads

def ads() -> list[dict]:
    from datetime import date as _date, timedelta

    from ultron.workings.core import dashboard, telegram
    from ultron.workings.myntra_ads import pipeline as m
    from ultron.workings.portals import myntra_ads as ma

    def metrics(spend, revenue=0.0, units=0, impressions=0, clicks=0, text=False):
        v = (lambda x: str(x)) if text else (lambda x: x)
        return {"budget_metrics": {"budget_spend": v(spend)},
                "performance_metrics": {"impressions": v(impressions), "clicks": v(clicks)},
                "revenue_metrics": {"revenue": {"direct": 0, "total": revenue}, "units_sold": {"total": units}}}

    def world(today: _date, fresh: bool, one: bool = False):
        yday = today - timedelta(days=1)
        acc1 = ma.AdAccount("AD1", "B1", "Bindal Main")
        acc2 = ma.AdAccount("AD2", "B2", "")          # no name: its id is used
        acc3 = ma.AdAccount("AD3", "B3", "Sleeping")   # nothing spent in 30 days: left out
        days = {}
        for i in range(40):
            d = yday - timedelta(days=i)
            days[d] = {"total_budget_spend": round(100 + 37.3 * (i % 5), 2), "total_revenue": round(400 + 91.7 * (i % 7), 2),
                       "units_sold": i % 4, "impressions": 1000 + 13 * i, "clicks": 20 + i % 9}
        summaries = {
            "AD1": {"detailed_summary": [{"date": ma.ms(d), "reporting_metrics": r} for d, r in days.items()],
                    "last_updated_revenue_metrics": ma.ms(yday, end=True) + (5 if fresh else -3_600_000)},
            "AD2": {"detailed_summary": [{"date": ma.ms(yday - timedelta(days=2)),
                                          "reporting_metrics": {"total_budget_spend": "1234.5", "total_revenue": "",
                                                                "units_sold": None, "impressions": "50", "clicks": "3"}}]},
            "AD3": {"detailed_summary": [{"date": ma.ms(yday - timedelta(days=45)),
                                          "reporting_metrics": {"total_budget_spend": 99}}]},
        }
        last30 = sum(r["total_budget_spend"] for d, r in days.items() if d >= yday - timedelta(days=29))
        campaigns = {
            "AD1": [
                {"campaign_id": "C1", "campaign_name": "Kurtas live", "campaign_status": "LIVE",
                 "campaign_metrics": metrics(last30 - 900.0, 9000.0, 20, 50000, 900)},
                {"campaign_id": "C2", "campaign_name": "Old sale", "campaign_status": "EXPIRED",
                 "campaign_metrics": metrics(600.0, 100.0, 1, 9000, 120)},
                {"campaign_id": "C3", "campaign_name": "Budget met", "campaign_status": "DAILY_BUDGET_MET",
                 "campaign_metrics": metrics(300.0, 0.0, 0, 3000, 40)},
                {"campaign_id": "C4", "campaign_name": "Nothing", "campaign_status": "LIVE",
                 "campaign_metrics": metrics(0)},
            ],
            "AD2": [{"campaign_id": "C9", "campaign_name": "Off by more", "campaign_status": "PAUSED",
                     "campaign_metrics": metrics(1000.0, 50.0, 0, 10, 2, text=True)}],
        }
        groups = {
            "C1": [{"ad_group_id": "G1", "ad_group_name": "Top", "ad_group_status": "ADGROUP_STATUS_LIVE",
                    "campaign_metrics": metrics(1.0)},
                   {"ad_group_id": "G2", "ad_group_name": "Paused grp", "ad_group_status": "ADGROUP_STATUS_PAUSED",
                    "campaign_metrics": metrics(1.0)},
                   {"ad_group_id": "G0", "ad_group_name": "Empty", "ad_group_status": "ADGROUP_STATUS_LIVE",
                    "campaign_metrics": metrics(0)}],
            "C2": [{"ad_group_id": "G3", "ad_group_name": "Old", "ad_group_status": "ADGROUP_STATUS_LIVE",
                    "campaign_metrics": metrics(1.0)}],
            "C3": [{"ad_group_id": "G4", "ad_group_name": "Met", "ad_group_status": "ADGROUP_STATUS_LIVE",
                    "campaign_metrics": metrics(1.0)}],
            "C9": [{"ad_group_id": "G9", "ad_group_name": "X", "ad_group_status": "ADGROUP_STATUS_LIVE",
                    "campaign_metrics": metrics(1.0)}],
        }
        c1 = last30 - 900.0
        style30 = {
            "G1": [{"product_id": 1001, "product_name": "Blue kurta set with dupatta", "campaign_metrics": metrics(c1 - 2500.0, 19000.0, 15, 30000, 500)},
                   {"product_id": " 1002 ", "product_name": "Red kurta", "campaign_metrics": metrics(1500.0, 0.0, 0, 10000, 200)},
                   {"product_id": "1003", "product_name": "Green kurta", "campaign_metrics": metrics(500.0, 600.0, 1, 5000, 100)}],
            "G2": [{"product_id": "1001", "product_name": "Blue kurta set with dupatta", "campaign_metrics": metrics(400.0, 1000.0, 5, 4000, 90)},
                   {"product_id": "ABC-9", "product_name": "Odd id", "campaign_metrics": metrics(100.0, 0.0, 0, 1000, 10)}],
            "G3": [{"product_id": "1002", "product_name": "Red kurta", "campaign_metrics": metrics(600.0, 100.0, 0, 9000, 120)}],
            "G4": [{"product_id": "1004", "product_name": "No stock tee", "campaign_metrics": metrics(300.0, 0.0, 0, 3000, 40)}],
            "G9": [{"product_id": "2001", "product_name": "Short", "campaign_metrics": metrics(10.0, 0.0, 0, 10, 2)}],
        }
        today_spend = {("G1", 0): {"1001": 55.25, "1003": 0.0}, ("G1", 2): {"1003": 7.0}, ("G1", 3): {"1001": 9.0},
                       ("G4", 5): {"1004": 3.0}}
        placements = {"AD1": [{"placement_name": "Search", "campaign_metrics": metrics(2000.0, 9000.0, 10, 1, 1)},
                              {"placement_name": "PDP", "campaign_metrics": metrics(800.0, 400.0, 1, 1, 1)},
                              {"placement_name": "Home", "campaign_metrics": metrics(499.99, 9999.0, 1, 1, 1)},
                              {"placement_name": "Feed", "campaign_metrics": metrics(700.0, 6300.0, 2, 0, 0)}],
                      "AD2": []}

        class Ads:
            accounts = [acc1] if one else [acc1, acc2, acc3]

            def details(self, acc):
                return acc

            def summary(self, acc, _start, _end):
                return summaries[acc.ad_account]

            def report(self, acc, view, start, end, campaign_id=None, ad_group_id=None):
                if view == ma.VIEW_CAMPAIGN:
                    return campaigns[acc.ad_account]
                if view == ma.VIEW_PLACEMENT:
                    return placements[acc.ad_account]
                if view == ma.VIEW_ADGROUP:
                    return groups[campaign_id]
                if start == end:   # one day of a live ad group (last spend)
                    back = (today - start).days
                    got = today_spend.get((ad_group_id, back), {})
                    return [{"product_id": k, "campaign_metrics": metrics(v)} for k, v in got.items()]
                return style30[ad_group_id]

            def wallet(self, acc):
                if acc.ad_account == "AD2":
                    raise ConnectionError("wallet api down " + "w" * 100)
                return {"ro_balance": "2500.5" if fresh else 99999.0, "fc_balance": 1234.567}

            def action_cards(self, acc):
                if acc.ad_account == "AD2":
                    raise ConnectionError("no cards")
                return [{"title": "Raise bids on <Search>"}, {"title": None}, {"title": "Add styles"},
                        {"title": "Top up"}, {"title": "Fourth"}]
        return Ads()

    class Fixed(_date):
        when = _date(2026, 12, 14)

        @classmethod
        def today(cls):
            return cls.when

    master = {"1001": {"Brand": "BINDAL", "MASTER STYLE CODE": "BK-1001"}, "1003": {"Brand": "", "MASTER STYLE CODE": None},
              "2001": {"Brand": "OTHER", "MASTER STYLE CODE": "S-1"}}
    stocks = [{"1001": 40, "1002": 3, "1004": 0}, {"1001": 0, "1003": 2, "1004": 5}]
    cases = []
    with tempfile.TemporaryDirectory() as tmp:
        for (today, fresh, master_ok, stock, one) in [(_date(2026, 12, 14), True, True, stocks[0], False),
                                                      (_date(2026, 12, 3), False, False, stocks[1], False),
                                                      (_date(2026, 12, 14), True, True, {}, True)]:
            Fixed.when = today
            fake = world(today, fresh, one)

            def master_styles(ok=master_ok):
                if not ok:
                    raise RuntimeError("sheet quota")
                return master

            def stock_by_style(_day, checks, st=stock):
                checks.append("Myntra EXIM: inventory report not read (none today) - its styles have no STOCK")
                return st

            with Patch() as p:
                p(ma, "connect", lambda f=fake: f)
                p(m, "date", Fixed)
                p(m, "master_styles", master_styles)
                p(m, "stock_by_style", stock_by_style)
                p(m, "output_dir", lambda _n: Path(tmp))
                p(telegram, "send", quiet)
                p(telegram, "send_document", quiet)
                p(dashboard, "publish", quiet)
                cases.append(capture(m.BOT, lambda: m.run(Namespace(no_upload=True, no_telegram=False))))
    return cases

# ---------------------------------------------------------------------------------------------------- myntra-reports

def reports() -> list[dict]:
    from datetime import date, datetime, timedelta

    import openpyxl

    from ultron.workings.core import drive, telegram
    from ultron.workings.myntra_reports import pipeline as m
    from ultron.workings.myntra_reports import workbook as wbk
    from ultron.workings.portals import myntra as mp
    from ultron.workings.return_analysis import sources

    day = date(2026, 12, 13)
    first = day - timedelta(days=29)
    head = "Warehouse_ID,type,order_id,deliver_to_seller_date,gatepass_lastmodified,style_id"

    def main_csv():
        lines = []
        for i in range(30):
            d = first + timedelta(days=i)
            if i >= 28 or i in (10, 11, 20):   # data up to 11 Dec; 23-24 Nov a gap; 3 Dec a lone 0
                continue
            for j in range(16 + i % 5):
                wh = ["46148", "24504.0", "28", " 46148 "][j % 4]
                kind = ["Return", "RTO_or_Cancel", "Return", "RTO_or_Cancel", "Other"][j % 5]
                stamp = f"{d:%Y-%m-%d} 1{j % 10}:00:00" if j % 6 else ""
                gate = f"{d:%Y-%m-%d}T09:00:00" if not stamp else "2026-01-01"
                lines.append(f"{wh},{kind},{100 * i + j}.0,{stamp},{gate},S{j}")
        lines.append("46148,Return,9,,,S9")   # no day at all
        return lines

    def dbcc_csv():
        return [f"50829,{'RTO_or_Cancel' if i % 2 else 'Return'},D{i},{first + timedelta(days=i * 3):%Y-%m-%d} 10:00:00,,X"
                for i in range(10)] + ["50829.0,Return,D99,2026-12-13 09:00:00,,X"]

    orders_head = "Order Release ID,Order Status,seller sku"
    orders = [f"{100 * i + j},{'F' if (i + j) % 3 == 0 else 'C'},K" for i in range(30) for j in range(1, 16, 2)]
    orders += ["101,C,K", ",F,K"]   # a second line of 101 (first one counts) and a line without an id

    def csv(header, rows):
        return (header + "\n" + "\n".join(rows) + "\n").encode()

    files = {
        ("MAIN", "Return Delivery"): csv(head, main_csv()), ("MAIN", "Orders"): csv(orders_head, orders),
        ("DBCC", "Return Delivery"): csv(head, dbcc_csv()), ("DBCC", "Orders"): csv(orders_head, []),
        ("EXIM", "Return Delivery"): csv(head, ["28,Return,E1,2026-12-01 10:00:00,,Y"]),
        ("EXIM", "Orders"): csv(orders_head, ["E1,F,K"]),
    }

    class Portal:
        def __init__(self, account):
            self.account = account

        def download(self, job):
            return "x.csv", files[(self.account, job["label"])]

    def job(account, label):
        return {"label": label, "account": account, "id": f"{account}-{label}"}

    def make_account(account, _day, _wait, _old=None, *, labels, broken):
        if account in broken:
            raise ConnectionError(f"{account} portal 502")
        if account == "MAIN" and "Listings" not in labels:
            labels = [lab for lab in labels if lab != "Orders"]
        made = {lab: f"job {account}-{lab} ({first:%d %b} to {day:%d %b})" for lab in labels}
        return made, [f"{account} Listings: not ready"] if account == "DBCC" else [], {
            lab: job(account, lab) for lab in labels}

    tmp = Path(tempfile.mkdtemp(prefix="golden_reports_"))

    def book_file():
        wb = openpyxl.Workbook()
        ws = wb.active
        ws.title = "DATA"
        ws.append(wbk.HEAD)
        ws.append([datetime(2026, 11, 10), "MYNTRA MAIN", 1, 2, 3, 6])
        ws.append([date(2026, 11, 20), "MYNTRA DBCC ", 0, 0, 0, 0])
        ws.append([date(2026, 12, 12), "MYNTRA MAIN", 9, 9, 9, 27])
        ws.append([date(2026, 10, 1), "MYNTRA EXIM", 4, 0, 0, 4])
        ws.append([None, None, None, None, None, None])
        ws.append(["TOTAL", None, 5, 5, 5, 15])
        path = tmp / "book.xlsx"
        wb.save(path)
        return path

    class Root:
        http = None

        def children(self):
            return {m.WORKBOOK: {"id": "book"}}

    class DriveFile:
        def __init__(self, *_a):
            self.url = "https://drive.example/book"

        def download(self, path, need_edit=False):
            path.write_bytes(book_file().read_bytes())
            return path

        def upload(self, _path):
            return None

    def agent_folder(_area, create=False, fail=False):
        if fail:
            raise PermissionError("drive quota")
        return Root()

    cases = []
    for accounts, labels, broken, book_fails in [
        ("MAIN,DBCC,FMCC,EXIM", list(m.REPORTS), {"FMCC"}, False),
        ("MAIN,DBCC", ["Return Delivery", "Returns", "Orders"], set(), True),
    ]:
        def portal_range(j, _rid):
            return (first, day) if j else None

        with Patch() as p:
            p(m, "make_account", lambda a, d, w, o=None, la=labels, b=broken: make_account(a, d, w, o, labels=la, broken=b))
            p(sources, "myntra_portal", Portal)
            p(mp, "job_range", portal_range)
            p(drive, "agent_folder", lambda area, create=False, f=book_fails: agent_folder(area, create, f))
            p(drive, "DriveFile", DriveFile)
            p(telegram, "send", quiet)
            os.environ["MYNTRA_REPORT_ACCOUNTS"] = accounts
            try:
                args = Namespace(date=day.isoformat(), backfill_from=None, backfill_to=None, no_telegram=False)
                cases.append(capture(m.BOT, lambda a=args: m.run(a)))
            finally:
                os.environ.pop("MYNTRA_REPORT_ACCOUNTS", None)
    return cases

# ----------------------------------------------------------------------------------------------------- myntra-zero-td

def zero_td() -> list[dict]:
    import openpyxl
    import polars as pl

    from ultron.workings.core import master_sheet, telegram
    from ultron.workings.myntra_zero_td import pipeline as m

    tmp = Path(tempfile.mkdtemp(prefix="golden_zero_td_"))
    head = ["Article Type", "Brand", "Style ID", "MY SKU", "FINAL SKU", "COST", "LIQ STYLES"]
    tabs = {
        "MAIN": [["Kurta", "OLD", 1001, "K-1", None, 300, None]],
        "MAIN-SEP-26": [["Kurta", "BINDAL", 1001, "K-1", None, 310.5, "YES"],
                        ["Kurta", "BINDAL", 1002, "K-2", "FK-2", 280, None],
                        ["Dress", None, 1003, "D-3", None, 400, None],
                        ["Dress", "BINDAL", "1004.0", "D-4", None, 420, None],
                        ["Dress", "BINDAL", 1004, "D-4 again", None, 420, None],
                        [None, None, None, "no id", None, None, None],
                        ["Top", "BINDAL", 1005, "T-5", None, 150, None],
                        ["Top", "BINDAL", 1006, "T-6", None, 150, None],
                        ["Top", "BINDAL", 1007, "T-7", None, 150, None],
                        ["Top", "BINDAL", 1008, "T-8", None, 150, None]],
        "DBCC": [["Kurta", "DB", 2001, 551, None, 200, None],
                 ["Dress", "DB", 1003, "D-3", None, 400, None],
                 ["Top", "DB", 2002, "T-22", None, 120.25, None]],
        "OTHER": [["x", "y", 9, "z", None, 1, None]],
    }
    source = tmp / "source.xlsx"
    wb = openpyxl.Workbook()
    wb.remove(wb.active)
    for name, rows in tabs.items():
        ws = wb.create_sheet(name)
        ws.append(head)
        for r in rows:
            ws.append(r)
    wb.save(source)
    price = tmp / "price.xlsx"
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "Input"
    ws.append(["Style ID", "URL", "TP With GST"])
    for r in [[1001, "u", 650], [1002, "u", "700.5"], [3001, "u", 500], [3002, "u", None], [3001, "u", 1], [4001, "u", 90]]:
        ws.append(r)
    wb.save(price)

    def frame(rows):
        return pl.DataFrame(rows, schema={c: (pl.Int64 if c == "STYLE ID" else pl.Utf8) for c in m.SHEET_COLUMNS},
                            orient="row")

    master = {
        "MAIN": frame([[None, "BRAND-M", 1003, None, "MY-3", "MASTER-3", None, None],
                       [None, None, 1005, None, "MY-5", None, None, None]]),
        "FMCC": frame([[None, "FM", 3001, None, "FM-1", "FMS-1", None, None],
                       [None, "FM", 1002, None, "FM-2", None, None, None]]),
        "EXIM": frame([[None, "EX", 3001, None, "EX-1", None, None, None],
                       [None, None, 3003, None, None, None, None, None]]),
    }

    def ans(sid, sizes, sellers=("Bindal Exports",), mrp=1999):
        return {"id": sid, "mrp": mrp, "sellers": [{"displayName": n} for n in sellers] + [{"sellerName": " Other "}],
                "sizes": [{"label": lab, "available": av, "sizeSellerData": [
                    {"availableCount": c, "mrp": mp_, "discountedPrice": dp} for c, mp_, dp in data]}
                    for lab, av, data in sizes]}

    answers = {
        1001: ans(1001, [("S", True, [(3, 1999, 1999)]), ("M", True, [(2, 1999, None)]), ("L", False, [(5, 1999, 999)])]),
        1002: ans(1002, [("S", True, [(4, 1999, 1999)]), ("M", True, [(1, 1999, 1199), (2, 2099, 1099)])]),
        1003: ans(1003, [("S", True, [(1, 1299, 1049)]), ("M", True, [(1, 1299, 1050)])]),
        1004: ans(1004, [("S", True, [(0, 999, 999)]), ("M", True, [])], mrp=1499),
        1005: "NOT FOUND",
        1006: "HTTP 403",
        1007: ans(1007, [("Free", True, [("7", "1100", "1100")])], sellers=()),
        1008: ans(1008, [("S", True, [(10, 2999, 2999)]), ("M", True, [(9, 2999, 2999)])]),
        2001: ans(2001, [("S", True, [(2, 1099, 1000)])]),
        2002: ans(2002, [("S", True, [(1, 999, 999)])]),
        3001: ans(3001, [("S", True, [(1, 1100, 1001)])]),
        3002: ans(3002, [("S", True, [(1, 1500, 1500)])]),
        3003: ans(3003, [("S", True, [(1, 1500, 1020)]), ("M", True, [(1, 1500, 1030.333)])]),
        4001: "timeout",
    }

    cases = []
    for when, master_ok, with_price, limit, times in [
        ("2026-12-14 10:00:00", True, True, 0, {1001: 3, 1002: 1, 1008: 2}),
        ("2026-12-14 15:00:00", False, False, 3, None),
    ]:
        def master_styles(_path, _accounts, ok=master_ok):
            if not ok:
                raise RuntimeError("MasterSheet locked")
            return master

        def update_master(*_a, t=times, **_k):
            if t is None:
                raise PermissionError("drive quota")
            return tmp / "summary.xlsx", "https://drive.example/folder", t

        with Patch() as p:
            p(master_sheet, "download", lambda work: work / "MasterSheet.xlsx")
            p(m, "master_styles", master_styles)
            p(m, "price_sheet", lambda _work: None)
            p(m, "lookup", lambda ids: {i: answers.get(i, "no answer") for i in ids})
            p(m, "datetime", fixed_now(m, when))
            p(m, "update_master", update_master)
            p(m, "output_dir", lambda _n: tmp)
            p(telegram, "send", quiet)
            p(telegram, "send_document", quiet)
            args = Namespace(source=str(source), price_sheet=str(price) if with_price else None, limit=limit,
                             no_upload=True, no_telegram=False, asp=False, rebuild_master=False)
            cases.append(capture(m.BOT, lambda a=args: m.run(a)))
    return cases

# --------------------------------------------------------------------------------------------------- myntra-grouping

def grouping() -> list[dict]:
    """The report rows and pending groups of build_account_rows on made-up listings and myntra.com answers. The run's
    Drive, listing and myntra.com steps are left out: this calls the same engine steps run() calls, then its record."""
    import polars as pl

    from ultron.workings.myntra_grouping import engine as e
    from ultron.workings.myntra_grouping import pipeline as m

    groups = [("Tops", ["S1", "S2", "S3", "S4", "S5"]), ("Dress", ["D1", "D2", "D3", "D9"]), ("Single", ["X1", "X2"])]
    rows = [
        ("A1", "101", "Fashfun", "Tops", "S1", "Active"), ("A1", "102", "Fashfun", "Tops", "S2", "Active"),
        ("A1", "103", "Fashfun", "Tops", "S3", "Inactive"), ("A1", "104", "Fashfun", "Shirts", "S3", "Active"),
        ("A1", "105", "Fashfun", "Tops", "S4", "Active"), ("A1", "106", "Fashfun", "Tops", "S2", "Active"),
        ("A1", "107", "Fashfun", "", "S5", "Active"), ("A1", "201", "murcia", "Dresses", "D1", "Active"),
        ("A1", "202", "murcia", "Dresses", "D2", "Active"), ("A1", "203", "murcia", "Dresses", "D3", "Active"),
        ("A1", "301", "Fashfun", "Tops", "X1", "Active"), ("A1", "302", "DressBerry", "Kurtas", "X2", "Active"),
        ("A2", "401", "Fashfun", "Tops", "S1", "Active"), ("A2", "402", "Fashfun", "Tops", "S2", "Active"),
        ("A2", "403", "Fashfun", "Tops", "S3", "Active"), ("A2", "404", "Fashfun", "Tops", "S4", "Inactive"),
        ("A2", "405", "murcia", "Dresses", "D1", "Active"), ("A2", "406", "murcia", "Dresses", "D2", "Active"),
        ("A2", "407", "murcia", "Dresses", "D3", "Active"),
    ]
    styles = pl.DataFrame(rows, schema=list(e.Style._fields), orient="row")

    def rec(live, color="", *colours):
        r = {"http": 200 if live else 404, "live": live, "colours": [{"styleId": c, "label": ""} for c in colours]}
        if live:
            r["color"] = color
        return r

    cache = {
        "101": rec(True, "Red", "102", "999"), "102": rec(True, "Blue", "101"), "103": rec(True, "Pink"),
        "104": rec(True, "Black"), "105": rec(False), "106": rec(True, "Blue"), "107": rec(True, "Green"),
        "201": rec(True, "Red", "202"), "202": rec(True, "Navy"), "301": rec(True, "White"), "302": rec(True, "Teal"),
        "401": rec(True, "Red", "402"), "402": rec(True, "Blue", "401"), "403": rec(True, "Pink", "404"),
        "404": rec(True, "Grey", "403", "None"), "405": rec(True, "Red"), "406": rec(True, "Blue"),
        "407": rec(True, "Olive", "405"),
    }
    master = {"final": {"S1": "FS1", "D1": "FD1", "X1": "FX1"}, "style": {"999": "S9", "101": "S1"}}
    cases = []
    for sales, inventory in (
        ({("A1", "101"): 25, ("A1", "102"): 3, ("A2", "401"): 5, ("A2", "403"): 30, ("A2", "402"): 5}, {"FS1": 7, "S2": 0}),
        ({("A1", "106"): 40, ("A2", "404"): 20, ("A2", "406"): 2}, None),
    ):
        def run(sales=sales, inventory=inventory):
            accounts = sorted(styles["account"].unique().to_list())
            account_rows = {a: e.build_account_rows(a, groups, styles, master, sales, inventory, cache) for a in accounts}
            for rows_ in account_rows.values():
                e.pending_group_styles(rows_)
            m._record(groups, styles, master, sales, inventory, cache, account_rows)
        cases.append(capture(m.BOT, run))
    return cases

# -------------------------------------------------------------------------------------------------------- myntra-spf

def spf() -> list[dict]:
    """The master rows' formula values (engine.row_values), the duplicate drop and the SUMMARY sheet of
    engine.write_master on made-up returns. Reading the reports, the portal, OMSGuru and Drive are left out: this
    writes the master the way run_engine's engine.main() ends, with the same shadow hooks."""
    import datetime as dt
    import importlib

    from ultron.workings.myntra_spf import pipeline as mp

    today = dt.date(2026, 12, 14)

    def r(line, created, status, **kw):
        rec = {"order_line_id": line, "return_id": "R" + str(line), "model": "PPMP", "type": "Return",
               "return_tracking_number": "AWB" + str(line), "status": status, "return_created_date": created,
               "ORDER AMOUNT": 500}
        rec.update(kw)
        return rec

    d = dt.datetime
    cases = []
    for variant in (1, 2):
        data = {
            "MAIN": [
                r(1, d(2026, 12, 1), "Ret Delivered", deliver_to_seller_date=d(2026, 12, 10, 14, 5)),
                r(2, d(2026, 11, 1), "Ret Delivered", deliver_to_seller_date=d(2026, 11, 20), **{"SPF PAID": 450.5}),
                r(3, d(2026, 10, 1), "Delivered", **{"TICKET ID": "T3", "STATUS": "accept", "ORDER AMOUNT": 799.9}),
                r(4, d(2026, 9, 1), "Ret Delivered", deliver_to_seller_date=dt.date(2026, 9, 30),
                  **{"OMSGURU STATUS": "Return Received", "ORDER SETTLEMENT": 899.0, "RETURN DEBIT": -899}),
                r(5, d(2026, 8, 1), "Ret Delivered", deliver_to_seller_date="2026-08-20",
                  **{"MANUAL RETURN STATUS": "pickup not done"}),
                r(6, d(2026, 7, 1), "Ret Delivered", deliver_to_seller_date=d(2026, 12, 5), model="SJIT"),
                r(1, d(2026, 12, 1), "Ret Delivered", deliver_to_seller_date=d(2026, 12, 11)),
                r(None, d(2026, 6, 1), "Ret Delivered", deliver_to_seller_date=d(2026, 6, 3),
                  **{"ORDER SETTLEMENT": 300, "RETURN CHARGE": 20}),
            ],
            "DBCC": [
                r(11, d(2026, 11, 25), "Ret Delivered", deliver_to_seller_date=d(2026, 12, 20), **{"ORDER AMOUNT": None}),
                r(12, dt.date(2026, 10, 10), "Ret Delivered", deliver_to_seller_date=d(2026, 10, 30),
                  **{"ORDER SETTLEMENT": 250, "TICKET ID": " ", "STATUS": "PAYMENT_COMPLETED"}),
                r(13, d(2026, 9, 9), "Ret Delivered", deliver_to_seller_date=d(2026, 9, 12), model="fbm",
                  **{"ORDER AMOUNT": 1200.25}),
            ],
            "FMCC": [],
        }
        parked = {
            "MAIN": [
                r(21, d(2026, 11, 1), "Ret Created"),
                r(22, d(2026, 9, 1), "RTO Created", type="RTO", return_tracking_number=None),
                r(23, d(2026, 7, 1), "Ret Dispatched", **{"ORDER SETTLEMENT": 640.5}),
                r(24, d(2026, 5, 1), "Lost", type="return", return_tracking_number=""),
                r(25, d(2026, 4, 1), "", **{"SPF PAID": 300, "ORDER SETTLEMENT": 100.25, "RETURN DEBIT": -50.5}),
                r(1, d(2026, 12, 1), "Ret Created"),
                r(26, None, "Ret Created"),
            ],
            "DBCC": [r(31, d(2026, 10, 20), "Dispatched", **{"ORDER AMOUNT": "n/a"}),
                     r(31, d(2026, 10, 20), "Dispatched")],
            "FMCC": [r(41, d(2026, 12, 13), "Ret Created", **{"ORDER AMOUNT": 99.99})],
        }
        if variant == 2:
            # hand-overwritten formula cells keep their value
            data["MAIN"][0].update({"_locked": {"CLAIM STATUS", "AGE (DAYS)"}, "CLAIM STATUS": "CHECKED",
                                    "AGE (DAYS)": 3})
            parked["MAIN"][0].update({"_locked": {"FINAL RETURN STATUS"}, "FINAL RETURN STATUS": "Return Received"})
            data["DBCC"][1].update({"_locked": {"RETURN MONTH", "NET"}, "RETURN MONTH": "2026-01", "NET": "x"})
            parked["FMCC"] = []

        def run(data=data, parked=parked):
            with tempfile.TemporaryDirectory() as work, Patch() as p:
                os.environ["MYNTRA_SPF_DIR"] = work
                from ultron.workings.myntra_spf import engine
                engine = importlib.reload(engine)
                row_values = engine.row_values
                p(engine, "row_values", lambda rec, day=None: row_values(rec, day or today))
                p(mp, "_today", lambda: today)
                engine.PARKED.clear()
                engine.PARKED.update(parked)
                try:
                    from contextlib import redirect_stdout
                    from io import StringIO
                    with redirect_stdout(StringIO()), mp.myntra_shadow.recording(mp.BOT):
                        mp._shadow(engine)
                        engine.write_master(data)
                finally:
                    os.environ.pop("MYNTRA_SPF_DIR", None)
        cases.append(capture(mp.BOT, run))
    return cases


# ------------------------------------------------------------------------------------------------------- myntra-calc

def calc() -> list[dict]:
    """The live styles, the styles file (one style per Brand x Category) and the TP TO SP rows sync_rows writes before
    the owner's V2 scripts run, on a made-up portal style list, calculator and costs. The portal scan, V2 and Drive are
    left out: this calls the steps fetch() calls (pick_styles, sync_rows with tp_lookup), then its record."""
    import openpyxl
    from openpyxl.worksheet.table import Table

    from ultron.workings.core import myntra_shadow
    from ultron.workings.myntra_calc import pipeline as m

    head = ["Style ID", "Brand", "Category", "Gender", "SKU", "MRP", "TP", "Return %"]

    class Portal:
        def __init__(self, text):
            self.text = text

        def style_list(self):
            return self.text.encode()

    def book(path, rows):
        wb = openpyxl.Workbook()
        ws = wb.active
        ws.title = "TP TO SP"
        ws.append(head)
        for r in rows:
            ws.append(r)
        ws.add_table(Table(displayName="TPTOSP", ref=f"A1:H{len(rows) + 1}"))
        wb.save(path)

    portal_1 = ("STYLE ID,BRAND NAME,ARTICLE TYPE,STATUS\n"
                "5001,Fashfun,Tops,LIVE\n5002, FASHFUN ,Tops,LIVE\n5001,Fashfun,Shirts,LIVE\n5010,Murcia,Dresses,LIVE\n"
                "abc,Fashfun,Tops,LIVE\n0,Fashfun,Tops,LIVE\n\"6,001\",DressBerry,Kurtas,LIVE\n 6002.9 ,all about you,Tops,LIVE\n"
                "7001,Other Brand,Tops,LIVE\n7002,,Tops,LIVE\n6003,DressBerry,Kurta Sets,LIVE\n6004,Murcia,Dresses,LIVE\n")
    rows_1 = [
        [5001, "Fashfun", "Tops", "Women", "FF-1", "=G2*2", 100, 0.25],
        ["5002", "Fashfun", "Tops", "Women", 12345, "=G3*2", None, 0.25],
        [None, None, None, None, "OLD", "=G4*2", None, None],
        [9001, "Other Brand", "Jeans", "Men", "OB-1", "=G5*2", None, 0.3],
        [9002, "Murcia", "Sarees", "Women", None, "=G6*2", 5, "0.25"],
        [8001, "Fashfun", "Shirts", "Men", "LAST", "=G7*2", "=F7/2", 0.3],
    ]
    master_1 = {5001: ("FF-1", 400.0), 5010: ("MU-10", None), 6001: ("", 99.0), 6002: ("DB-2", 0.0), 9001: ("OB-1", 10.0)}
    sheet_1 = {"FF-1": 410.0, "12345": 200, "MU-10": 0.0, "LAST": 333.33, "OB-1": 55.5, "DB-2": 87.6}
    genders_1 = {("Fashfun", "Tops"): "Women", ("Murcia", "Dresses"): "", ("DressBerry", "Kurtas"): "Men"}

    portal_2 = "STYLE ID,BRAND NAME,ARTICLE TYPE\n3001,Exim Basics,Tops\n3002,Exim Kids,Dresses\n3003,Exim Basics,Tops\n"
    rows_2 = [[None, None, None, None, None, None, None, None]]
    master_2 = {3001: ("EX-1", 250.5), 3002: ("", 120)}
    genders_2 = {("Exim Basics", "Tops"): "Unisex"}

    cases = []
    for account, text, rows, master, sheet, genders in (
        ("MAIN", portal_1, rows_1, master_1, sheet_1, genders_1),
        ("EXIM", portal_2, rows_2, master_2, None, genders_2),
    ):
        def run(account=account, text=text, rows=rows, master=master, sheet=sheet, genders=genders):
            with tempfile.TemporaryDirectory() as tmp, myntra_shadow.recording(m.BOT):
                path = Path(tmp) / "calc.xlsx"
                book(path, rows)
                seen: dict = {}
                table = m.table_rows(path)
                live, scan_rows = m.pick_styles(account, Portal(text), table, seen)
                counts = m.sync_rows(path, live, genders, m.tp_lookup(master, sheet), seen)
                m._record(account, seen, table, live, scan_rows, genders, counts, master, sheet)
        cases.append(capture(m.BOT, run))
    return cases


# ---------------------------------------------------------------------------------------------------- myntra-history

def history() -> list[dict]:
    """A whole Python run of the fetch step and of the all step on a made-up Drive folder; the portal lines are
    replaced by ones that save or fail months at once (asking the portal and waiting 16 minutes are left out)."""
    import types

    from ultron.workings.core import drive
    from ultron.workings.myntra_history import pipeline as m

    class Folder:
        def __init__(self, files=None):
            self.files, self.subs = dict(files or {}), {}

        def subfolder(self, name, create=False):
            if name not in self.subs and create:
                self.subs[name] = Folder()
            return self.subs.get(name)

        def children(self):
            return {n: {"name": n} for n in [*self.files, *self.subs]}

        def put(self, path, _mime):
            self.files[Path(path).name] = Path(path).read_bytes()

        def download(self, name, path):
            if name in self.files:
                Path(path).parent.mkdir(parents=True, exist_ok=True)
                Path(path).write_bytes(self.files[name])

    def csv(*rows):
        return ("\n".join(",".join(r) for r in rows) + "\n").encode()

    def tree(spec):
        root = Folder()
        top = root.subfolder("MYNTRA ORDER RETURN REPORTS JAN-26 TO APR-26", create=True)
        for (label, account), files in spec.items():
            top.subfolder(label, create=True).subfolder(account, create=True).files.update(files)
        return root

    def line_for(plan):
        class Line:
            def __init__(self, account, label, rid, wanted, folder, work, results):
                self.args = (account, label, wanted, folder, work, results)

            def start(self):
                account, label, wanted, folder, work, results = self.args
                for start, _ in wanted:
                    got = plan(account, label, start)
                    if isinstance(got, bytes):
                        path = work / label / account / f"{account} {label} {m.tag(start)}.csv"
                        path.parent.mkdir(parents=True, exist_ok=True)
                        path.write_bytes(got)
                        folder.subfolder(label).subfolder(account).put(path, m.CSV)
                        results["saved"].append((account, label, m.tag(start), got.count(b"\n") - 1))
                    else:
                        results["failed"].append((account, label, m.tag(start), got))

            def join(self):
                return None
        return Line

    def plan_1(account, label, start):
        if start.month == 4:
            return 'not saved: <bad> & "x"'
        return csv(["ORDER ID", "STATUS"], [f"O{start.month}", "DELIVERED"])

    def plan_2(account, label, start):
        if label == "RETURNS":
            return "job FAILED"
        if account == "DBCC" and start.month < 3:
            return "not given by the portal (too old?)"
        return csv(["STATUS", "SKU", "NOTE"], ["RTO", f"S{start.month}", "NA"], ["DELIVERED", "S9", ""])

    cases = []
    for step, accounts, reports, spec, plan in (
        ("fetch", "MAIN", "ORDERS", {("ORDERS", "MAIN"): {"MAIN ORDERS JAN-26.csv": csv(["ORDER ID"], ["O0"]),
                                                          "notes.txt": b"x"}}, plan_1),
        ("all", "MAIN,DBCC", "ORDERS,RETURNS",
         {("ORDERS", "MAIN"): {"MAIN ORDERS JAN-26.csv": csv(["ORDER ID", "STATUS"], ["O1", "PACKED"])}}, plan_2),
    ):
        def run(step=step, accounts=accounts, reports=reports, spec=spec, plan=plan):
            root = tree(spec)
            with Patch() as patch:
                patch(drive, "agent_folder", lambda *a, **k: root)
                patch(m, "Line", line_for(plan))
                patch(m, "time", types.SimpleNamespace(sleep=quiet, time=lambda: 0.0))
                m.run(Namespace(from_month="2026-01", to_month="2026-04", accounts=accounts, reports=reports,
                                step=step, no_telegram=True))
        cases.append(capture(m.BOT, run))
    return cases


CASES = {"payment": payment, "otp": otp, "tat": tat, "expense": expense, "ads": ads, "reports": reports, "zero-td": zero_td,
         "grouping": grouping, "spf": spf, "calc": calc,
         "history": history}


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
