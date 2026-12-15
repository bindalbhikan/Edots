"""The return analysis' last 12 months return % per SKU (owner, 15 Dec 2026)."""
from datetime import date, datetime

import polars as pl
import python_calamine

from ultron.workings.return_analysis import engine


def lines(rows):
    cols = ["MONTH", "PORTAL", "BRAND", "MY SKU", "QTY", "ORDER STATUS", "RETURN/EXCHANGE REASON"]
    d = pl.DataFrame([dict(zip(cols, r)) for r in rows], schema={c: pl.Int64 if c == "QTY" else pl.Utf8 for c in cols})
    return d.with_columns(pl.lit("Tops").alias("CATEGORY"), pl.lit(None, dtype=pl.Utf8).alias("STATE"),
                          pl.lit("o").alias("ORDER ID"), pl.lit(1.0).alias("SALE PRICE"))


def sheet(path, name):
    return python_calamine.CalamineWorkbook.from_path(path).get_sheet_by_name(name).to_python()


def test_last_12_months_cross_the_year():
    got = engine.last_months(date(2026, 11, 1))
    assert len(got) == 12 and got[0] == datetime(2025, 12, 1) and got[-1] == datetime(2026, 11, 1)
    assert engine.last_months(date(2026, 12, 1), 2) == [datetime(2026, 11, 1), datetime(2026, 12, 1)]


def test_history_after_the_reasons_in_a_one_month_report(tmp_path):
    now = [("11-2026", "AJIO", "B", "X", 2, "Delivered", None), ("11-2026", "AJIO", "C", "Y", 1, "Return", "Quality")]
    old = [("12-2025", "AJIO", "B", "X", 3, "Delivered", None), ("12-2025", "AJIO", "B", "X", 1, "Return", "Quality"),
           ("12-2025", "AJIO", "C", "X", 1, "Return", "Quality")]
    months = engine.last_months(date(2026, 11, 1))
    path = engine.write_report(lines(now), "AJIO", "NOV-26", str(tmp_path), {}, {}, lines(old + now), months)
    rows = sheet(path, "All Brands")
    at = rows[1].index("Dec-25")
    assert rows[0][at] == engine.MONTHS_TITLE and len(rows[1]) == at + 12 and rows[1][-1] == "Nov-26"
    assert rows[0][3] == 3                                        # the sale stays the report's own month
    got = {r[0]: r[at:] for r in rows[2:]}
    assert got["X"] == [0.4] + ["-"] * 10 + [0] and got["Y"] == ["-"] * 11 + [1]
    assert sheet(path, "B")[2][at - 1:][0:2] == [0.25, "-"]       # a brand sheet: that brand's lines only


def test_combined_uses_one_brand_spelling(tmp_path):
    a = lines([("11-2026", "AJIO", "FASHFUN CLOTHING", "X", 1, "Delivered", None)])
    f = lines([("11-2026", "FLIPKART", "Fashfun", "X", 2, "Delivered", None)])
    old = lines([("10-2026", "AJIO", "FASHFUN CLOTHING", "X", 1, "Return", "Quality")])
    months = engine.last_months(date(2026, 11, 1))
    launch = pl.DataFrame(schema={"Channel Name": pl.Utf8, "FINAL SKU": pl.Utf8, "date": pl.Datetime("us")})
    out = engine.write_combined([("AJIO", a, {}), ("FLIPKART", f, {})], str(tmp_path), {}, launch, "NOV-26", {"AJIO": old}, months)
    names = python_calamine.CalamineWorkbook.from_path(out[0]["report"]).sheet_names
    brand = [n for n in names if n.lower().startswith("fashfun")]
    assert len(brand) == 1
    rows = sheet(out[0]["report"], brand[0])
    assert rows[2][rows[1].index("Oct-26")] == 1
