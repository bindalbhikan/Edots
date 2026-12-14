"""tools/business.py: the agent's sale / return / GMV answers, with the business report's definitions."""
from datetime import date

import polars as pl
import pytest

from ultron.tools import business


def _facts():
    rows = [  # portal, order date, qty, value, status
        ("MYNTRA", date(2026, 10, 3), 1, 1000.0, "Delivered"),
        ("MYNTRA", date(2026, 10, 4), 1, 500.0, "Customer Return"),
        ("MYNTRA", date(2026, 10, 5), 2, 800.0, "RTO"),
        ("MYNTRA", date(2026, 10, 6), 1, 300.0, "Cancelled"),
        ("MYNTRA", date(2026, 10, 7), 2, 700.0, "In Transit"),
        ("MYNTRA", date(2026, 9, 30), 1, 999.0, "Delivered"),          # outside October
        ("AJIO", date(2026, 10, 10), 3, 1500.0, "Delivered"),
    ]
    frame = pl.DataFrame(rows, schema=["PORTAL", "ORDER DATE", "QTY", "VALUE", "FINAL STATUS"], orient="row").with_columns(
        pl.col("ORDER DATE").dt.truncate("1mo").alias("ORDER MONTH"), pl.lit("Brand A").alias("BRAND"),
        pl.col("QTY").cast(pl.Float64))
    return {p: frame.filter(pl.col("PORTAL") == p) for p in ("MYNTRA", "AJIO")}, ["FLIPKART"]


def test_periods_in_plain_words():
    assert business.span("Oct-26") == (date(2026, 10, 1), date(2026, 10, 31))
    assert business.span("october 2026") == (date(2026, 10, 1), date(2026, 10, 31))
    assert business.span("2026-10") == (date(2026, 10, 1), date(2026, 10, 31))
    assert business.span("10/2026") == (date(2026, 10, 1), date(2026, 10, 31))
    assert business.span("2026-10-05 to 2026-10-20") == (date(2026, 10, 5), date(2026, 10, 20))
    with pytest.raises(ValueError):
        business.span("someday")


def test_portal_wise_numbers_follow_the_report(monkeypatch):
    monkeypatch.setattr(business, "_facts", _facts)
    text = business.business_numbers("Oct-26")
    myntra = next(line for line in text.splitlines() if line.startswith("MYNTRA"))
    cells = [c.strip() for c in myntra.split("|")]
    # gross 7 qty, GMV 3,300; cancelled 1; RTO 2 of dispatched 6; return 1 of (1+1) = 50%; in transit 2; net 1 qty, 1,000
    # and the parts add up: 1 + 2 + 1 + 2 + 1 = 7
    assert cells == ["MYNTRA", "7", "3,300", "1", "2", "33.3%", "1", "50.0%", "500", "2", "1", "1,000"]
    assert next(line for line in text.splitlines() if line.startswith("AJIO")).split("|")[1].strip() == "3"
    assert "Not included (no facts yet): FLIPKART" in text            # named, never counted as 0


def test_one_portal_and_by_month(monkeypatch):
    monkeypatch.setattr(business, "_facts", _facts)
    text = business.business_numbers("2026-09-01 to 2026-10-31", portal="myntra", by="month")
    assert "Sep-26 | 1 |" in text and "Oct-26 | 7 |" in text and "AJIO" not in text


def test_query_is_read_only_and_answers(monkeypatch):
    monkeypatch.setattr(business, "_facts", _facts)
    out = business.business_query('SELECT PORTAL, SUM(QTY) AS qty FROM facts GROUP BY PORTAL ORDER BY PORTAL')
    assert "AJIO" in out and "MYNTRA" in out
    assert business.business_query("DELETE FROM facts").startswith("Error")
    assert business.business_query("SELECT 1; SELECT 2").startswith("Error")


def _facts_with_unknown():
    frames, missing = _facts()
    nov = pl.DataFrame({"PORTAL": ["MYNTRA"], "ORDER DATE": [date(2026, 11, 3)], "QTY": [4.0], "VALUE": [4000.0],
                        "FINAL STATUS": ["Delivered"], "ORDER MONTH": [date(2026, 11, 1)], "BRAND": ["Brand A"],
                        "NOT KNOWN": ["nq,nv,rq,tq,tv"]})
    frames["MYNTRA"] = pl.concat([frames["MYNTRA"].with_columns(pl.lit(None, dtype=pl.Utf8).alias("NOT KNOWN")), nov],
                                 how="diagonal_relaxed")
    frames["AJIO"] = frames["AJIO"].with_columns(pl.lit(None, dtype=pl.Utf8).alias("NOT KNOWN"))
    return frames, missing


def test_unknown_month_is_dash_and_named(monkeypatch):
    monkeypatch.setattr(business, "_facts", _facts_with_unknown)
    text = business.business_numbers("Nov-26", portal="MYNTRA")
    cells = [c.strip() for c in next(line for line in text.splitlines() if line.startswith("MYNTRA")).split("|")]
    # gross is known; RTO, returns and net are not: "-", never 0
    assert cells == ["MYNTRA", "4", "4,000", "0", "-", "-", "-", "-", "-", "-", "-", "-"]
    assert "Nov-26" in text and "not known" in text.lower()


def test_requested_portal_missing_or_short_is_named(monkeypatch):
    monkeypatch.setattr(business, "_facts", _facts)
    text = business.business_numbers("Oct-26", portal="MYNTRA,FLIPKART")
    assert "FLIPKART" in text and "no facts yet" in text
    text = business.business_numbers("2026-10-01 to 2026-10-31", portal="AJIO")
    assert "AJIO" in text and "10 Oct 2026" in text           # its facts reach only 10 Oct 2026
