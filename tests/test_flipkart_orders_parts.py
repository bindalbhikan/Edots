"""A short Flipkart Orders file is asked for again in parts."""
import sys
import unittest
from datetime import date
from pathlib import Path

import polars as pl

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from edots.workings.portal_monthly import pipeline as p

FIRST, LAST = date(2026, 10, 1), date(2026, 10, 31)


def lines(*rows):
    return pl.DataFrame(rows, schema=["order_item_id", "order_date"], orient="row")


class Parts(unittest.TestCase):
    def test_parts_cover_the_month_without_a_gap(self):
        parts = p.month_parts(FIRST, LAST)
        self.assertEqual(parts[0][0], FIRST)
        self.assertEqual(parts[-1][1], LAST)
        self.assertTrue(all((b[0] - a[1]).days == 1 for a, b in zip(parts, parts[1:])))
        self.assertTrue(all((b - a).days < 11 for a, b in parts))

    def test_merge_adds_the_lost_day_once_and_stays_in_the_month(self):
        month = lines(("a", "2026-10-30 10:00:00"))
        parts = [lines(("a", "2026-10-30 10:00:00"), ("b", "2026-10-31 11:00:00")),
                 lines(("b", "2026-10-31 11:00:00"), ("c", "2026-11-01 09:00:00"))]
        merged = p.merge_order_parts(month, parts, FIRST, LAST)
        self.assertEqual(merged["order_item_id"].to_list(), ["a", "b"])

    def test_month_file_is_kept_when_parts_hold_fewer(self):
        month = lines(("a", "2026-10-29 10:00:00"), ("b", "2026-10-30 10:00:00"))
        merged = p.merge_order_parts(month, [lines(("a", "2026-10-29 10:00:00"))], FIRST, LAST)
        self.assertEqual(merged.height, 2)


def test_the_daily_reports_lines_fill_and_renew_the_months_file(tmp_path, monkeypatch):
    from edots.workings.core import daily_reports
    from edots.workings.core.tables import read_excel_text
    from edots.workings.core.xlsx import write_sheets
    head = ["order_item_id", "order_date", "order_item_status"]
    month, daily = tmp_path / "m.xlsx", tmp_path / "d.xlsx"
    write_sheets(month, [("Help", ["h"], [["x"]]), ("Orders", head, [["a", "2026-10-05 10:00:00", "DELIVERED"], ["b", "2026-10-30 10:00:00", "APPROVED"]])])
    write_sheets(daily, [("Orders", head, [["b", "2026-10-30 10:00:00", "DELIVERED"], ["c", "2026-10-27 09:00:00", "RETURNED"], ["d", "2026-11-01 00:10:00", "DELIVERED"]])])
    monkeypatch.setattr(daily_reports, "latest", lambda *_a: daily_reports.Saved(daily, FIRST, LAST))
    p.flipkart_orders_with_daily(FIRST, LAST, tmp_path, month)
    assert read_excel_text(month, "Orders").rows() == [("a", "2026-10-05 10:00:00", "DELIVERED"), ("c", "2026-10-27 09:00:00", "RETURNED"),
                                                       ("b", "2026-10-30 10:00:00", "DELIVERED")]
    monkeypatch.setattr(daily_reports, "latest", lambda *_a: 1 / 0)           # Drive does not answer: the month's own file stays
    p.flipkart_orders_with_daily(FIRST, LAST, tmp_path, month)
    assert read_excel_text(month, "Orders").height == 3


def test_an_item_written_on_several_lines_is_all_its_pieces():
    """29 Dec 2026: its settlements say Quantity 2 where the Orders report has 1 DELIVERED and 1 RETURNED."""
    from edots.workings.business_report.flipkart import one_line_per_item
    rows = pl.DataFrame({"order_item_id": ["a", "a", "b", "c", "c", "d", "d"], "order_item_status": ["RETURNED", "DELIVERED", "DELIVERED", "DELIVERED", "RETURNED", "APPROVED", "DELIVERED"],
                         "return_id": ["R1", None, None, "", "R2", None, None]})
    assert one_line_per_item(rows).select("order_item_id", "order_item_status").rows() == [("a", "RETURNED"), ("b", "DELIVERED"), ("c", "RETURNED"), ("d", "DELIVERED")]
    assert one_line_per_item(rows[1:4]).equals(rows[1:4])
    rows = pl.DataFrame({"order_item_id": ["a", "a", "b", "c", "c", "d", "d", "e", "e"], "quantity": ["1", "1", "3", "4", "1", "2", "1", "1", "2"],
                         "order_item_status": ["RETURNED", "DELIVERED", "DELIVERED", "RETURN_REQUESTED", "CANCELLED", "CANCELLED", "CANCELLED", "APPROVED", "DELIVERED"],
                         "return_id": ["R1", None, None, None, None, None, None, None, None], "_file": ["1"] * 7 + ["1", "2"]})
    assert one_line_per_item(rows).select("order_item_id", "order_item_status", "quantity", "cancelled_quantity", "returned_quantity").rows() == [
        ("a", "RETURNED", "2", None, 1.0), ("b", "DELIVERED", "3", None, None), ("c", "RETURN_REQUESTED", "5", 1.0, 4.0), ("d", "CANCELLED", "3", None, 0.0),
        ("e", "DELIVERED", "2", None, None)]                      # e: one line in each of two reports, the later one counts


if __name__ == "__main__":
    unittest.main()
