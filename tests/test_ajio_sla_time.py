"""AJIO's SLA time: 3 PM for orders from the evening of 26 Nov 2026, older ones keep the rule of their time."""
from datetime import datetime

import polars as pl
import pytest

from edots.workings.ajio_tat import tat_engine as T


@pytest.mark.parametrize("order, courier, due", [
    (datetime(2026, 11, 26, 9), "BLUEDART", datetime(2026, 11, 26, 12)),
    (datetime(2026, 11, 26, 19), "BLUEDART", datetime(2026, 11, 27, 15)),
    (datetime(2026, 12, 31, 9), "SHADOWFAX", datetime(2026, 12, 31, 15)),
    (datetime(2026, 12, 31, 10), None, datetime(2027, 1, 1, 15)),
    (datetime(2026, 11, 1, 9), "SHADOWFAX", datetime(2026, 11, 1, 12, 30)),
    (datetime(2026, 7, 1, 9), "BLUEDART", datetime(2026, 7, 1, 23, 59, 59))])
def test_the_deadline_follows_the_ship_date(order, courier, due):
    df = pl.DataFrame({"Order Time": [order], "Courier": [courier]}, schema={"Order Time": pl.Datetime("us"), "Courier": pl.Utf8})
    assert T.dispatch_deadlines(df).to_list() == [due]


@pytest.mark.parametrize("ready, status, result", [((14, 0), "Pending Pickup", "NOT CORRECT"), ((15, 30), "Next Day Pickup", "NOT CORRECT")])
def test_ready_before_3_pm_is_due_the_same_day(ready, status, result):
    row = dict.fromkeys(T.DATA_COLS) | {"Order ID": "1", "Invoice No": "1", "AWB": "9", "Courier": "BLUEDART", "Order Time": datetime(2026, 12, 31, 8),
                                        "RTS Time": datetime(2026, 12, 31, *ready), "RTS Exact": True}
    df = pl.DataFrame([row], schema=T.SCHEMA)
    now = datetime(2026, 12, 31, 18)
    out = T.apply_status(df.with_columns(T.dispatch_deadlines(df)), now, T.next_day_after(now)).row(0, named=True)
    assert (out["Pickup Status"], out["TAT Result"], out["Process Status"]) == (status, result, "On Time")


def test_flipkart_keeps_its_own_time():
    s = T.summarize(T.apply_status(T.normalize_master(None), datetime(2027, 1, 5)))
    last = lambda **k: T.summary_rows(s, datetime(2027, 1, 5), "", **k)[-1][0]  # noqa: E731
    assert "after 12:00 PM" in last(title="Flipkart", rule="its rule") and "after 03:00 PM" in last()
