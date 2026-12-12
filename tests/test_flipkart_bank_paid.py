"""Flipkart Settled Transactions summary: a sheet laid out otherwise fails with the file's name, never a bare StopIteration."""
from datetime import datetime

import pytest
import xlsxwriter

from ultron.workings.business_report import flipkart


def _summary(path, rows):
    wb = xlsxwriter.Workbook(str(path))
    ws = wb.add_worksheet("Summary of report")
    for i, r in enumerate(rows):
        ws.write_row(i, 0, r)
    wb.close()
    return path


def test_summary_without_its_table_names_the_file(tmp_path):
    f = _summary(tmp_path / "FLIPKART PAYMENT REPORT NOV-26.xlsx", [["Something", "else"], ["x", 1]])
    with pytest.raises(ValueError, match="FLIPKART PAYMENT REPORT NOV-26.xlsx.*Line Item"):
        flipkart.bank_paid([(f, datetime(2026, 11, 1))], [])


def test_summary_amount_with_thousands_separator(tmp_path):
    f = _summary(tmp_path / "S.xlsx", [["Line Item", "Amount Settled (Rs.)"], ["Net Bank Settlement (A)", "1,23,456.50"]])
    got = flipkart.bank_paid([(f, datetime(2026, 11, 1))], [])
    assert got["Net Bank Paid"].to_list() == [123456.5]
