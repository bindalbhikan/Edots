"""AJIO business report payment: only order months before the SRM ledger are worked out as the monthly files do; a later
month with no G4 is pending (or "-" when its PAYMENT report is missing), and the cash table keeps the ledger's rows."""
from datetime import date, datetime
from pathlib import Path

import polars as pl
import pytest

from edots.workings.business_report import ajio, oms
from edots.workings.business_report import pipeline as bp

MASTER = pl.DataFrame({"Channel Name": ["AJIO"], "Channel Listing SKU Code": ["SKU1"], "MY SKU": ["M"], "FINAL SKU": ["SKU1"],
                       "FINAL MY SKU": ["M"], "DESIGN-NO": ["D"], "Brand": ["B"]})
RTV_COLS = ["Cust Order No", "SELLER SKU", "RETURN ORDER NUMBER", "Return QTY", "Return Created Date",
            "FWD B2B Invoice Amt", "Return Type", "Cust Return Reason", "Return Status", "Credit Note Number"]


def _order(no: str, day: str, inv: str) -> dict:
    return {"Cust Order No": no, "Seller SKU": "SKU1", "Cust Order Date": day, "Status": "Delivered", "Order Qty": "1",
            "Selling Price": "1000", "Invoice Value": "800", "Seller Invoice No": inv, "Brand": "B", "Description": "TOP",
            "FWD Seller Order NO": "F" + no}


def _ledger(rows: list[tuple]) -> pl.DataFrame:
    return pl.DataFrame([{"DT": dt, "REFERENCE": ref, "DOCNO": doc, "AMOUNT": amt, "DOCDATE": day, "CLEARINGDOCUMENTDATE": paid,
                          "INVOICE REFERENCE NUMBER": None} for dt, ref, doc, amt, day, paid in rows],
                        schema={c: pl.Utf8 for c in ["DT", "REFERENCE", "DOCNO", "AMOUNT", "DOCDATE", "CLEARINGDOCUMENTDATE",
                                                    "INVOICE REFERENCE NUMBER"]})


ORDERS = pl.DataFrame([_order("O1", "Thu Jan 15 10:00:00 IST 2026", "INV1"),     # before the ledger (28 Feb 2026)
                       _order("O2", "Wed Oct 07 10:00:00 IST 2026", "INV2"),     # paid in the ledger
                       _order("O3", "Tue Nov 10 10:00:00 IST 2026", "INV3")])    # newest month: AJIO has not paid it yet
LEDGER = _ledger([("KP", "BANK0", "D0", "500", "28.02.2026", "28.02.2026"),
                  ("G4", "INV9", "D8", "-500", "28.02.2026", "28.02.2026"),      # the ledger's first G4 (an invoice not here)
                  ("G4", "INV2", "D1", "-800", "15.11.2026", "20.11.2026"),
                  ("KP", "BANK", "D9", "800", "20.11.2026", "20.11.2026")])


def _files(pay_months: list[date]) -> list[dict]:
    files = [{"path": Path(f"ORDER-{m:%b-%y}"), "month": m, "kind": "ORDER", "account": "", "partial": False,
              "name": f"AJIO ORDER REPORT {m:%b-%y}.xlsx"} for m in (date(2026, 1, 1), date(2026, 10, 1), date(2026, 11, 1))]
    files += [{"path": Path(f"PAYMENT-{m:%b-%y}"), "month": m, "kind": "PAYMENT", "account": "", "partial": False,
               "name": f"AJIO PAYMENT REPORT {m:%b-%y}.xlsx"} for m in pay_months]
    return files


@pytest.fixture
def frames(monkeypatch):
    def read(paths):
        kinds = {str(p).split("-")[0] for p in paths}
        if kinds == {"ORDER"}:
            return ORDERS
        if kinds == {"PAYMENT"}:
            return LEDGER
        return pl.DataFrame(schema={c: pl.Utf8 for c in RTV_COLS}) if not paths else pl.DataFrame()
    monkeypatch.setattr(ajio, "read", read)
    monkeypatch.setattr(ajio, "read_monthly", lambda paths: pl.DataFrame())
    monkeypatch.setattr(ajio, "monthly_expenses", lambda files: {})
    monkeypatch.setattr(oms, "read", lambda paths: pl.DataFrame())


def _month(rep, m: datetime) -> dict:
    return rep.raw.filter(pl.col("ORDER MONTH") == m).row(0, named=True)


def test_newest_unpaid_month_is_pending_not_paid(frames):
    months = [date(2026, m, 1) for m in range(2, 12)]
    rep = bp.build_ajio(_files(months), MASTER, {}, date(2025, 4, 1))
    jan, oct_, nov = (_month(rep, datetime(2026, m, 1)) for m in (1, 10, 11))
    assert jan["PAYMENT STATUS"] == "As per monthly file" and jan["NET SETTLEMENT"] == 800
    assert oct_["PAYMENT STATUS"] == "Settled" and oct_["NET SETTLEMENT"] == 800
    assert nov["PAYMENT STATUS"] == "Payment Pending" and nov["NET SETTLEMENT"] is None
    assert not rep.unknown["recv"]
    cash = dict(zip(rep.pay_months["m"].to_list(), rep.pay_months["Bank Paid (KP)"].to_list()))
    assert cash[datetime(2026, 11, 1)] == 800                  # the ledger's real November row stays
    assert cash[datetime(2026, 2, 1)] == 500                   # and February's, beside the monthly-file month Jan-26
    assert datetime(2026, 1, 1) in cash


def test_missing_payment_report_makes_the_month_unknown(frames):
    months = [date(2026, m, 1) for m in range(2, 11)]          # Nov-26's ledger file is not in PORTAL REPORTS
    rep = bp.build_ajio(_files(months), MASTER, {}, date(2025, 4, 1))
    assert rep.unknown["recv"] == {datetime(2026, 10, 1), datetime(2026, 11, 1)}
    assert _month(rep, datetime(2026, 11, 1))["PAYMENT STATUS"] == "No Payment Report"
    assert any(row[0] == "Report missing" and "PAYMENT" in row[2] and "Nov-26" in row[2] for row in rep.input_log)


def test_no_ledger_at_all_is_unknown_never_paid(frames, monkeypatch):
    rep = bp.build_ajio(_files([]), MASTER, {}, date(2025, 4, 1))
    assert rep.unknown["recv"] == {datetime(2026, 1, 1), datetime(2026, 10, 1), datetime(2026, 11, 1)}
    assert "As per monthly file" not in rep.raw["PAYMENT STATUS"].to_list()


def test_ledger_start_is_the_first_g4():
    assert ajio.ledger_start(LEDGER) == datetime(2026, 2, 28)
    assert ajio.ledger_start(pl.DataFrame()) is None


def test_line_with_unreadable_order_date_is_named_not_dropped(frames, monkeypatch, tmp_path):
    from types import SimpleNamespace
    odd = pl.concat([ORDERS, pl.DataFrame([_order("O4", "15/11/2026", "INV4")])])
    monkeypatch.setattr(ajio, "read", lambda paths: odd if {str(p).split("-")[0] for p in paths} == {"ORDER"}
                        else (LEDGER if paths else pl.DataFrame(schema={c: pl.Utf8 for c in RTV_COLS})))
    rep = bp.build_ajio(_files([date(2026, m, 1) for m in range(2, 12)]), MASTER, {}, date(2025, 4, 1))
    assert rep.raw.filter(pl.col("CUST ORDER NO") == "O4").height == 1        # kept until the report names it
    bp.finish(rep, tmp_path, SimpleNamespace(from_month="2025-04", facts_only=False, no_upload=True), date(2025, 4, 1))
    assert "O4" not in rep.raw["CUST ORDER NO"].to_list()
    assert any(row[0] == "Order date not read" and row[3] == 1 for row in rep.input_log)


def test_categories_without_myntra_are_named(frames):
    months = [date(2026, m, 1) for m in range(2, 12)]
    rep = bp.build_ajio(_files(months), MASTER, {}, date(2025, 4, 1))
    assert any(row[0] == "Category" and "Myntra" in row[2] for row in rep.input_log)
    rep = bp.build_ajio(_files(months), MASTER, {"D": "Tops"}, date(2025, 4, 1))
    assert not any(row[0] == "Category" for row in rep.input_log)


def test_an_invoice_is_paid_only_once_it_is_cleared_and_the_newest_copy_of_the_ledger_line_counts():
    orders = pl.DataFrame([_order(f"O{i}", "Wed Oct 07 10:00:00 IST 2026", f"INV{i}") for i in range(1, 5)])
    ledger = pl.concat([
        _ledger([("G4", "INV1", "D1", "-800", "08.10.2026", None), ("G4", "INV2", "D2", "-800", "08.10.2026", None),
                 ("G4", "INV3", "D3", "-800", "08.10.2026", None)]),                     # the month as saved on the 2nd
        _ledger([("G4", "INV1", "D1", "-800", "08.10.2026", "17.11.2026")]),             # read again: paid since
        _ledger([("IC", "CN", "D9", "800", "20.10.2026", None)]).with_columns(pl.lit("D3").alias("INVOICE REFERENCE NUMBER"))])
    raw = ajio.raw_data(orders, pl.DataFrame(schema={c: pl.Utf8 for c in RTV_COLS}), ledger, MASTER)
    got = {r["CUST ORDER NO"]: (r["PAYMENT STATUS"], r["NET SETTLEMENT"], r["INVOICE TO COME"], r["CREDIT NOTE TO COME"]) for r in raw.iter_rows(named=True)}
    assert got == {"O1": ("Settled", 800.0, None, None), "O2": (ajio.TO_COME, None, 800.0, None),
                   "O3": (ajio.TO_COME, None, 0.0, -800.0), "O4": ("Payment Pending", None, None, None)}
    assert raw.filter(pl.col("CUST ORDER NO") == "O1")["PAYMENT DATE"].item() == datetime(2026, 11, 17)
    steps = dict(ajio.payment_match(raw, ledger, pl.DataFrame({"Bank Paid (KP)": [800.0], "Difference": [0.0]})))
    assert steps["= G4 + IC, the whole ledger"] == 1600.0 and list(steps.values())[-1] == 800.0
    assert sum(v for k, v in steps.items() if not k.startswith("=")) == 800.0


def test_a_saved_ledger_with_open_invoices_is_read_again(monkeypatch, tmp_path):
    from edots.workings.portal_monthly import pipeline as pm
    line = lambda doc, paid: _ledger([("G4", f"INV{doc}", doc, "-800", "08.10.2026", paid)])  # noqa: E731
    books = {"sep": line("D1", "17.10.2026"), "oct": line("D2", None), "nov": line("D3", None), "again-10": line("D2", "17.11.2026"), "again-11": line("D8", None)}
    monkeypatch.setattr(ajio, "read", lambda paths: books[Path(paths[0]).name])
    asked, kept = [], []
    monkeypatch.setattr(pm, "ajio_payments", lambda a, b, dest: asked.append((a, b)) or Path(f"again-{a:%m}"))
    monkeypatch.setattr(pm.pr, "save", lambda *a, **k: kept.append(a))
    files = [{"kind": k, "path": Path(p), "month": date(2026, m, 1), "partial": False, "saved": date(2026, 12, 15)}
             for k, p, m in (("PAYMENT", "sep", 9), ("PAYMENT", "oct", 10), ("PAYMENT", "nov", 11), ("ORDER", "x", 10))]
    notes = pm.ajio_ledger_again(files, tmp_path, keep=True)
    assert asked == [(date(2026, 10, 1), date(2026, 10, 31)), (date(2026, 11, 1), date(2026, 11, 30))]      # September is all paid
    assert [f["path"].name for f in files] == ["sep", "again-10", "nov", "x"] and [a[1] for a in kept] == [date(2026, 10, 1)]
    assert len(notes) == 1 and "15 Dec 2026" in notes[0]                 # November came back without a line it had: the saved one stays


# ------------------------------------------------------------------ the months before the ledger

JAN = {datetime(2026, 1, 1)}


def _return(no: str, rt: str, qty: str, amount: str) -> dict:
    return {**dict.fromkeys(RTV_COLS), "Cust Order No": no, "SELLER SKU": "SKU1", "RETURN ORDER NUMBER": rt, "Return QTY": qty,
            "Return Created Date": "Tue Jan 20 10:00:00 IST 2026", "FWD B2B Invoice Amt": amount, "Return Type": "RVP"}


def _january(*lines: dict) -> pl.DataFrame:
    return pl.DataFrame([{**_order(f"O{i}", "Thu Jan 15 10:00:00 IST 2026", f"INV{i}"), **x} for i, x in enumerate(lines, 1)])


def test_a_line_the_order_report_left_at_new_takes_the_monthly_files_value_and_status():
    """The report was saved before AJIO invoiced its last days: 22 delivered lines of Aug-25 stood as sold for nothing."""
    orders = _january({"Status": "New", "Invoice Value": "0", "Seller Invoice No": None}, {"Status": "Cancelled", "Invoice Value": "0", "Cancelled Qty": "1"}, {})
    monthly = _january({"Status": "Delivered"}, {"Status": "Delivered"}, {"Status": "Shipped", "Invoice Value": "750"})
    orders, monthly = (x.with_columns(pl.lit("STYLE").alias("Seller Style Code")) for x in (orders, monthly))
    raw = ajio.raw_data(orders, None, None, MASTER, monthly=monthly)
    assert raw.select("CUST ORDER NO", "FINAL STATUS", "INVOICE VALUE", "SELLER INVOICE NO").rows() == [
        ("O1", "Delivered", 800.0, "INV1"), ("O2", "Cancelled", 0.0, "INV2"), ("O3", "Delivered", 800.0, "INV3")]
    assert ajio.file_payment(raw, None, JAN)["NET SETTLEMENT"].to_list() == [800.0, None, 800.0]


def test_a_return_before_the_ledger_takes_back_the_part_of_the_pieces_that_came_back():
    """FWD B2B Invoice Amt is the whole order line's, on each of its returns."""
    orders = _january({"Order Qty": "2"}, {"Order Qty": "2"}, {"Order Qty": "3", "Cancelled Qty": "1"}, {}, {"Invoice Value": "0"}, {"Invoice Value": "0"})
    rtv = pl.DataFrame([_return("O1", "R1", "1", "800"), _return("O2", "R2", "1", "800"), _return("O2", "R3", "1", "800"),      # one of two; both, one by one
                        _return("O3", "R4", "1", "800"), _return("O4", "R5", "1", "800"), _return("O4", "R6", "1", "800"),      # one of the two sent; one piece twice
                        _return("O5", "R7", "1", "800")], schema=dict.fromkeys(RTV_COLS, pl.Utf8))
    raw = ajio.raw_data(orders, rtv, None, MASTER)
    paid = ajio.file_payment(raw, rtv, JAN, ajio.cancelled_units(raw, orders))
    assert dict(zip(paid["CUST ORDER NO"], paid["NET SETTLEMENT"])) == {
        "O1": 400.0, "O2": 0.0, "O3": 400.0, "O4": 0.0, "O5": 0.0, "O6": None}                      # O6: no value anywhere, not known and never 0
    cash = ajio.file_payment_months(paid, rtv, JAN)
    assert cash["Reversed (IC)"].to_list() == [-(400 + 800 + 800 / 3 + 800 + 800)]                    # raw not split by quantity here: O3 has 3 units
