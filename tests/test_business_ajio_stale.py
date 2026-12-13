"""AJIO's "Shipped long ago, no return since" rule is dated by the reports, not by the day the report is run."""
from datetime import datetime

import polars as pl

from ultron.workings.business_report import ajio

MASTER = pl.DataFrame(schema={c: pl.Utf8 for c in (
    "Channel Name", "Channel Listing SKU Code", "MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "Brand")})


def _orders():
    return pl.DataFrame({
        "Cust Order No": ["OLD", "MID", "NEW"],
        "Seller SKU": ["S"] * 3,
        "Cust Order Date": ["Sat Aug 01 10:00:00 IST 2026", "Thu Oct 01 10:00:00 IST 2026", "Sun Nov 15 10:00:00 IST 2026"],
        "Status": ["Shipped", "Shipped", "Delivered"],
        "Order Qty": ["1"] * 3,
        "Selling Price": ["100"] * 3,
    })


def _run_on(day: datetime) -> dict:
    class Clock(datetime):
        @classmethod
        def today(cls):
            return day

        @classmethod
        def now(cls, tz=None):
            return day

    old = ajio.datetime
    ajio.datetime = Clock
    try:
        raw = ajio.raw_data(_orders(), None, None, MASTER)
    finally:
        ajio.datetime = old
    return dict(zip(raw["CUST ORDER NO"], raw["FINAL STATUS"]))


def test_same_reports_give_the_same_status_whatever_the_run_date():
    # the reports reach 15 Nov 2026: OLD (Aug) is over 60 days before that, MID (1 Oct) is not
    want = {"OLD": "Delivered", "MID": "In Transit", "NEW": "Delivered"}
    assert _run_on(datetime(2026, 11, 20)) == want
    assert _run_on(datetime(2030, 1, 1)) == want
    assert _run_on(datetime(2026, 8, 20)) == want
