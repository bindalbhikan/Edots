"""Count by quantity: a line partly cancelled and partly returned keeps its return (business report, AJIO)."""
from datetime import datetime

import polars as pl

from ultron.workings.business_report import ajio
from ultron.workings.business_report.pipeline import split_part


def _line(status: str, qty: float = 2.0) -> pl.DataFrame:
    return pl.DataFrame({"ORDER DATE": [datetime(2026, 5, 3)], "ORDER MONTH": [datetime(2026, 5, 1)],
                         "CUST ORDER NO": ["C1"], "SELLER SKU": ["S1"], "QTY": [qty], "SALE VALUE": [2000.0],
                         "INVOICE VALUE": [1800.0], "NET SETTLEMENT": [None], "FINAL STATUS": [status],
                         "RETURN TYPE": ["RVP"], "REASON": ["Size"], "RETURN ORDER NUMBER": ["R1"], "RETURN STATUS": ["x"],
                         "RETURN CREATED DATE": [datetime(2026, 5, 20)], "RETURN MONTH": [datetime(2026, 5, 1)],
                         "CREDIT NOTE NUMBER": ["CN"]}, schema_overrides={"NET SETTLEMENT": pl.Float64})


MONEY = ajio.MONEY - {"MRP", "SELLING PRICE"}


def _both_splits(raw: pl.DataFrame, cancelled: float, returned: float) -> pl.DataFrame:
    raw, _ = split_part(raw, [cancelled], "Cancelled", MONEY, ajio.RETURN_COLS)
    part = [returned if s in ("Customer Return", "RTO") and q > returned else 0.0
            for s, q in zip(raw["FINAL STATUS"], raw["QTY"])]
    raw, _ = split_part(raw, part, raw["FINAL STATUS"], MONEY, ajio.RETURN_COLS, rest="Delivered")
    return raw


def _by_status(raw: pl.DataFrame) -> dict:
    return dict(raw.group_by("FINAL STATUS").agg(pl.col("QTY").sum()).iter_rows())


def test_cancelled_and_returned_line_keeps_its_return():
    out = _both_splits(_line("Customer Return"), cancelled=1, returned=1)
    assert _by_status(out) == {"Cancelled": 1.0, "Customer Return": 1.0}
    ret = out.filter(pl.col("FINAL STATUS") == "Customer Return").row(0, named=True)
    assert ret["RETURN ORDER NUMBER"] == "R1" and ret["RETURN TYPE"] == "RVP"
    canc = out.filter(pl.col("FINAL STATUS") == "Cancelled").row(0, named=True)
    # the cancelled units never went out: no return of theirs
    assert canc["RETURN ORDER NUMBER"] is None and canc["RETURN CREATED DATE"] is None and canc["REASON"] == ""
    assert out["SALE VALUE"].sum() == 2000.0


def test_rto_line_with_three_units():
    out = _both_splits(_line("RTO", 3.0), cancelled=1, returned=1)
    assert _by_status(out) == {"Cancelled": 1.0, "RTO": 1.0, "Delivered": 1.0}
    delivered = out.filter(pl.col("FINAL STATUS") == "Delivered").row(0, named=True)
    assert delivered["RETURN ORDER NUMBER"] is None


def test_return_split_alone_unchanged():
    raw, n = split_part(_line("Customer Return"), [1.0], pl.Series(["Customer Return"]), MONEY, ajio.RETURN_COLS, rest="Delivered")
    assert n == 1 and _by_status(raw) == {"Customer Return": 1.0, "Delivered": 1.0}
