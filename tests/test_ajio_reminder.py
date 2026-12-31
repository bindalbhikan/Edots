"""AJIO SLA reminder: only orders due today or before and not processed, and what the message says."""
from datetime import datetime

import pytest

from edots.workings.ajio_tat import reminder as R

NOW = datetime(2026, 12, 31, 14, 31)


def _line(order, status="New", ordered=datetime(2026, 12, 30, 18), sla=datetime(2026, 12, 31, 15), channel="1", qty=1):
    return {"order": order, "status": status, "ordered": ordered, "sla": sla, "channel": channel, "qty": qty, "skus": ["A-1-S"]}


def test_only_open_ajio_orders_due_by_today():
    rows = R.not_processed([_line("late", sla=datetime(2026, 12, 30, 15)), _line("today", "Packed", qty=2), _line("shipped", "Ready to ship"),
                            _line("tomorrow", sla=datetime(2027, 1, 1, 15)), _line("other", channel="2"), _line("cancelled", "Cancelled"),
                            _line("no sla", ordered=datetime(2026, 12, 31, 9), sla=None), _line("no sla, tomorrow", ordered=datetime(2026, 12, 31, 11), sla=None)],
                           {"1"}, NOW)
    assert [r["order"] for r in rows] == ["late", "today", "no sla"]
    text = "\n".join(x for x in R.message(rows, NOW) if isinstance(x, str))
    assert "2 orders not processed</b> · 3 pieces" in text and "SLA 3:00 PM today, 29 minutes left" in text
    assert "₹450" in text and "1 more from earlier ship dates" in text


def test_nothing_open_is_nothing_and_no_order_time_stops():
    assert R.not_processed([_line("a", "Ready to ship")], {"1"}, NOW) == []
    with pytest.raises(RuntimeError, match="no order time"):
        R.not_processed([_line("a", ordered=None)], {"1"}, NOW)
