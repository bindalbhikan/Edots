"""AJIO SPF: a G4 line is the sale posted; only a cleared one (paid in a KP run) counts as payment (9 Dec 2026)."""
from datetime import date

import xlsxwriter

from edots.workings.ajio_spf import master_engine as e

HEAD = ["DT", "REFERENCE", "DOCNO", "PONO", "AMOUNT", "CLEARINGDOCUMENTDATE"]


def test_only_cleared_g4_is_paid(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    (tmp_path / e.INPUT_DIR).mkdir(parents=True)
    wb = xlsxwriter.Workbook(str(tmp_path / e.INPUT_DIR / "PAYMENT.xlsx"))
    ws = wb.add_worksheet()
    for r, row in enumerate([HEAD,
                             ["G4", "INV1", "D1", "", -500, "05.12.2026"],    # paid
                             ["G4", "INV2", "D2", "", -700, ""],              # posted, not paid
                             ["IC", "", "D3", "DC9", 300, ""]]):              # a return debit counts at once
        ws.write_row(r, 0, row)
    wb.close()
    amounts, _ = e.read_payments()
    assert amounts[("G4 PAYMENT", "INV1")] == 500
    assert amounts[("G4 PAYMENT", "INV2")] == 0
    assert amounts[("IC REVERSE", "DC9")] == 300


def test_a_clearing_date_still_to_come_is_not_paid():
    assert e.paid_out("28.12.2026", date(2026, 12, 28)) and not e.paid_out("28.12.2026", date(2026, 12, 25))
    assert not e.paid_out("") and not e.paid_out(None)


def test_bot_data_file_first_then_master(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    for name in (e.SOURCE_MASTER, e.SOURCE_DATA):
        wb = xlsxwriter.Workbook(str(tmp_path / name))
        wb.add_worksheet(e.INPUT_LOG_SHEET if name == e.SOURCE_MASTER else "OTHER")
        wb.close()
    assert e.data_book(e.INPUT_LOG_SHEET) == e.SOURCE_MASTER       # not in the data file yet
    e.save_data_sheet(lambda w: w.create_sheet(e.INPUT_LOG_SHEET), e.INPUT_LOG_SHEET)
    assert e.data_book(e.INPUT_LOG_SHEET) == e.SOURCE_DATA
    from python_calamine import CalamineWorkbook
    assert CalamineWorkbook.from_path(str(tmp_path / e.SOURCE_DATA)).sheet_names == ["OTHER", e.INPUT_LOG_SHEET]
