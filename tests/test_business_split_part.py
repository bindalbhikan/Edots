"""Count by quantity: a line partly cancelled and partly returned keeps its return (business report, AJIO)."""
from datetime import datetime

import polars as pl

from edots.workings.business_report import ajio
from edots.workings.business_report.pipeline import split_part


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


def test_a_cancelled_unit_has_no_invoice_money_and_the_credit_note_is_the_returned_unit_s():
    """AJIO, 3 units of 480: one cancelled, one returned, one kept; the invoice (836) holds the two that went out."""
    line = _line("Customer Return", 3.0).with_columns(pl.lit(1440.0).alias("SALE VALUE"), pl.lit(836.0).alias("INVOICE VALUE"),
                                                      pl.lit(835.2).alias("INVOICE PAID"), pl.lit(-418.0).alias("CREDIT NOTE DEBIT"),
                                                      pl.lit(417.2).alias("NET SETTLEMENT"))
    raw, _ = split_part(line, [1.0], "Cancelled", MONEY, ajio.RETURN_COLS, not_theirs=MONEY - {"SALE VALUE"})
    part = [1.0 if s == "Customer Return" else 0.0 for s in raw["FINAL STATUS"]]
    raw, _ = split_part(raw, part, raw["FINAL STATUS"], MONEY, ajio.RETURN_COLS, rest="Delivered", theirs={"CREDIT NOTE DEBIT": "NET SETTLEMENT"})
    got = {r["FINAL STATUS"]: [r[c] if r[c] is None else round(r[c], 2) for c in ("SALE VALUE", "INVOICE VALUE", "CREDIT NOTE DEBIT", "NET SETTLEMENT")]
           for r in raw.iter_rows(named=True)}
    assert got == {"Cancelled": [480.0, 0.0, 0.0, 0.0], "Customer Return": [480.0, 418.0, -418.0, -0.4], "Delivered": [480.0, 418.0, None, 417.6]}


def test_the_payment_recon_reads_every_file_of_the_batch_oldest_first(monkeypatch, tmp_path):
    """AJIO's returns are four files; the newest alone holds one day."""
    from datetime import date

    from edots.workings.business_report import pipeline
    from edots.workings.core import daily_reports
    saved = [daily_reports.Saved(tmp_path / n, date(2026, 12, 1), date(2026, 12, 2)) for n in ("new.xlsx", "old.xlsx")]
    monkeypatch.setattr(daily_reports, "read", lambda *a, **k: daily_reports.Read(saved, []))
    got = pipeline.newest_returns("AJIO", [{"path": "month"}], tmp_path)
    assert [f["path"] for f in got] == ["month", tmp_path / "old.xlsx", tmp_path / "new.xlsx"] and got[1]["kind"] == "RETURN"
