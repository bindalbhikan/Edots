"""The GMV sheet's count and the merged brand (owner, 15 Dec 2026)."""
from datetime import datetime

import polars as pl

from ultron.workings.business_report import myntra as m


def status(rtype, event, st):
    d = pl.DataFrame({"t": [rtype], "e": [event], "s": [st], "o": [datetime(2026, 11, 1)]},
                     schema={"t": pl.Utf8, "e": pl.Datetime("us"), "s": pl.Utf8, "o": pl.Datetime("us")})
    return d.select(m.month_end_status(pl.col("t"), pl.col("e"), pl.col("s"), pl.col("o"))).item()


def test_only_the_months_own_returns_are_taken_off():
    assert status("Return", datetime(2026, 11, 30, 23, 59), "C") == "Return"
    assert status("Return", datetime(2026, 12, 1), "C") == "Complete"


def test_rto_cancel_and_in_transit():
    assert status("RTO", datetime(2026, 11, 20), "F") == "RTO"
    assert status("RTO", datetime(2026, 12, 3), "F") == "Cancel"       # its RTO came after the month
    assert status("RTO", datetime(2026, 12, 3), "RTO") == "RTO"        # the order report itself says RTO
    assert status(None, None, "F") == "Cancel"
    assert status(None, None, "SH") == "Complete"


def test_routes_counts_as_all_about_you():
    d = pl.DataFrame({"b": ["Routes by All About You", "routes by all about you ", "DressBerry", None]})
    assert d.select(m.merged_brand(pl.col("b")))["b"].to_list() == ["all about you", "all about you", "DressBerry", None]
