"""AJIO business report payment: only order months before the SRM ledger are worked out as the monthly files do; a later
month with no G4 is pending (or "-" when its PAYMENT report is missing), and the cash table keeps the ledger's rows."""
from datetime import date, datetime
from pathlib import Path

import polars as pl
import pytest

from ultron.workings.business_report import ajio, oms
from ultron.workings.business_report import pipeline as bp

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
