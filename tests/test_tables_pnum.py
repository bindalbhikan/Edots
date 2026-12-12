"""core/tables.pnum: a number as the portals write it, never a silent null (that the callers fill with 0)."""
import polars as pl

from ultron.workings.core.tables import pnum


def test_thousands_separators_and_rupee_sign_are_read():
    s = pl.Series("v", ["1,234.50", "₹ 1,23,456", "₹99", " 12 ", "-1,000", "", None, "abc", "-"])
    got = pl.select(pnum(pl.lit(s))).to_series().to_list()
    assert got == [1234.5, 123456.0, 99.0, 12.0, -1000.0, None, None, None, None]
