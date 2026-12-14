"""Business workbook: a month whose figures are not known ("-") is left out of every total and non-month table, formula
and value alike, and the Total says it covers the known months only."""
import re
import zipfile
from datetime import datetime

import polars as pl
from python_calamine import CalamineWorkbook

from ultron.workings.business_report.workbook import Report, build

J, F = datetime(2026, 1, 1), datetime(2026, 2, 1)
RETURNS = ("rq", "tq", "tv", "nq", "nv")


def _rep(unknown: dict) -> Report:
    rows = [(J, "Cancelled")] * 100 + [(J, "Delivered")] * 900          # Jan: returns not known (return report missing)
    rows += [(F, "Cancelled")] * 100 + [(F, "RTO")] * 90 + [(F, "Customer Return")] * 81 + [(F, "Delivered")] * 729
    raw = pl.DataFrame({"ORDER MONTH": [r[0] for r in rows], "ORDER DATE": [r[0] for r in rows], "BRAND": ["B"] * len(rows),
                        "CATEGORY": ["C"] * len(rows), "QTY": [1.0] * len(rows), "FINAL STATUS": [r[1] for r in rows],
                        "REASON": [""] * len(rows), "V": [100.0] * len(rows)})
    return Report(portal="X", raw=raw, raw_cols=list(raw.columns), value="V", min_orders=1, unknown=unknown, input_log=[])


def _sheets(tmp_path, rep: Report) -> tuple[dict, zipfile.ZipFile]:
    out = tmp_path / "x.xlsx"
    build(rep, out)
    wb = CalamineWorkbook.from_path(str(out))
    return {n: wb.get_sheet_by_name(n).to_python() for n in wb.sheet_names}, zipfile.ZipFile(out)


def _col(groups: list, subs: list, group: str, sub: str) -> int:
    """The column of a (group header, sub header) pair: a merged group header stands in its first cell only."""
    cur = None
    for i, (g, s) in enumerate(zip(groups, subs)):
        cur = g if g not in (None, "") else cur
        if cur == group and s == sub:
            return i
    raise ValueError((group, sub))


def _row(rows: list, first: str) -> list:
    return next(r for r in rows if str(r[0]).startswith(first))


def _formula(z: zipfile.ZipFile, sheet_no: int, cell: str) -> str:
    xml = z.read(f"xl/worksheets/sheet{sheet_no}.xml").decode()
    return re.search(rf'<c r="{cell}"[^>]*><f>([^<]*)</f>', xml).group(1)


def test_totals_leave_out_unknown_months(tmp_path):
    s, z = _sheets(tmp_path, _rep({k: {J} for k in RETURNS}))
    month = s["MONTH WISE"]
    head = month[1]
    total = _row(month, "Total")
    assert total[0] == "Total (known months)"
    col = lambda name, start=0: head.index(name, start)  # noqa: E731
    assert total[col("Gross Qty")] == 1000                 # February only
    assert total[col("% of Dispatched")] == 0.1            # RTO 90 of 900 dispatched, not 90 of 1,800
    assert total[_col(month[0], head, "NET SALE", "Qty")] == 729         # net qty
    # the formula leaves the January row (row 3) out as well
    assert "B3" not in _formula(z, 2, "B5") and "B4" in _formula(z, 2, "B5")
    brands = s["BRAND WISE"]
    b = next(r for r in brands if r[0] == "B")
    assert b[_col(brands[1], brands[2], "NET SALE", "Value")] == 72900   # NET SALE value = MONTH WISE's
    assert "KNOWN MONTHS" in brands[0][0]
    serial = str((J - datetime(1899, 12, 30)).days)
    assert f'"&lt;&gt;{serial}"' in z.read("xl/worksheets/sheet3.xml").decode()
    log = s["INPUT LOG"]
    assert any("known months" in str(r[0]).lower() and "Jan-26" in str(r[2]) for r in log)


def test_no_unknown_month_keeps_the_plain_total(tmp_path):
    s, _ = _sheets(tmp_path, _rep({}))
    total = _row(s["MONTH WISE"], "Total")
    assert total[0] == "Total" and total[1] == 2000


def test_telegram_summary_leaves_out_and_names_unknown_months():
    from pathlib import Path

    from ultron.workings.business_report.pipeline import summary
    o, n = datetime(2026, 10, 1), datetime(2026, 11, 1)
    rows = [(o, "Delivered")] * 800 + [(o, "Customer Return")] * 200 + [(n, "Delivered")] * 1000   # Nov: returns not known yet
    raw = pl.DataFrame({"ORDER MONTH": [r[0] for r in rows], "QTY": [1.0] * len(rows), "FINAL STATUS": [r[1] for r in rows]})
    rep = Report(portal="MYNTRA", raw=raw, raw_cols=[], unknown={k: {n} for k in RETURNS}, settle="x")
    text = summary(rep, Path("x.xlsx"))
    assert "return 20.0%" in text and "1,000 qty" in text
    assert "Nov-26" in text and "left out" in text


def test_facts_keep_the_unknown_months():
    from ultron.workings.business_report.facts import facts
    rep = _rep({k: {J} for k in RETURNS})
    f = facts(rep)
    jan = f.filter(pl.col("ORDER MONTH") == J.date())["NOT KNOWN"].unique().to_list()
    assert jan == ["nq,nv,rq,tq,tv"]
    assert f.filter(pl.col("ORDER MONTH") == F.date())["NOT KNOWN"].is_null().all()


def test_facts_upload_failure_is_named_not_swallowed(tmp_path, monkeypatch):
    import argparse

    import pytest

    from ultron.workings.business_report import facts as bf
    from ultron.workings.business_report import pipeline as bp

    def fail(*a, **k):
        raise RuntimeError("Drive said 500")
    monkeypatch.setattr("ultron.workings.core.config.agent_work_id", fail)
    with pytest.raises(RuntimeError):
        bf.upload(_rep({}), tmp_path)
    monkeypatch.setattr(bp, "upload", lambda *a, **k: None)
    args = argparse.Namespace(no_upload=False, from_month="2026-01", facts_only=False)
    rep = _rep({})
    bp.finish(rep, tmp_path, args)
    assert "Drive said 500" in rep.facts_error
    assert any("facts" in line and "Drive said 500" in line for line in bp.missing_line(rep))
    with pytest.raises(RuntimeError):                       # a facts-only run has nothing else to do: it fails
        bp.finish(_rep({}), tmp_path, argparse.Namespace(no_upload=False, from_month="2026-01", facts_only=True))


def test_lines_with_no_readable_order_date_are_named(tmp_path):
    rep = _rep({})
    rep.raw = pl.concat([rep.raw, rep.raw.head(3).with_columns(pl.lit(None, dtype=pl.Datetime("us")).alias("ORDER MONTH"),
                                                               pl.lit(2.0).alias("QTY"))])
    s, _ = _sheets(tmp_path, rep)
    row = _row(s["INPUT LOG"], "Order date not read")
    assert row[3] == 3 and "6 units" in row[2]
