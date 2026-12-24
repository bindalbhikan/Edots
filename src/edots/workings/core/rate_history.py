"""A portal's rates by day, kept in one workbook per month (Myntra: myntra_calc/history.py, Flipkart: flipkart_price/rates.py)
and read by the fee check (fee_check/cards.py). A row is one rate, kept once, with From Date / Till Date: the first and the
last day it was read. Everything is text until it is written or compared."""
from __future__ import annotations

from datetime import date
from pathlib import Path

import polars as pl

SEEN = ["From Date", "Till Date"]     # owner, 8 Dec 2026: one row per rate, from date to till date
OLD_SEEN = {"First Seen": "From Date", "Last Seen": "Till Date"}   # the files saved before


def frame(rows: list[dict], cols: list[str], day: date) -> pl.DataFrame:
    """These rates as read on `day`."""
    data = {c: [text(r.get(c)) for r in rows] for c in cols}
    df = pl.DataFrame(data, schema={c: pl.Utf8 for c in cols})
    return df.with_columns(pl.lit(day.isoformat()).alias(SEEN[0]), pl.lit(day.isoformat()).alias(SEEN[1]))


def text(v) -> str:
    if isinstance(v, float) and v.is_integer():
        return str(int(v))
    if hasattr(v, "isoformat"):
        return v.isoformat()[:10]
    return "" if v is None else str(v)


def number(v):
    try:
        f = float(v)
    except (TypeError, ValueError):
        return v
    return int(f) if f.is_integer() else f


def merge(old: pl.DataFrame | None, new: pl.DataFrame, order: tuple[str, ...] = ("Seller ID", "Style ID", "Brand", "Article Type")) -> pl.DataFrame:
    """One row per distinct record: From Date the earliest day, Till Date the latest."""
    df = pl.concat([old, new], how="diagonal_relaxed") if old is not None and old.height else new
    key = [c for c in df.columns if c not in SEEN]
    df = df.with_columns([pl.col(c).fill_null("") for c in key])
    return (df.group_by(key, maintain_order=True)
              .agg(pl.col(SEEN[0]).min(), pl.col(SEEN[1]).max())
              .sort([c for c in order if c in key]))


def read(path: Path | None) -> dict[str, pl.DataFrame]:
    if path is None or not path.exists():
        return {}
    from python_calamine import CalamineWorkbook
    wb, out = CalamineWorkbook.from_path(str(path)), {}
    for name in wb.sheet_names:
        rows = wb.get_sheet_by_name(name).to_python()
        if rows:
            head = [OLD_SEEN.get(str(h), str(h)) for h in rows[0]]
            out[name] = pl.DataFrame([[text(v) for v in r] for r in rows[1:]], schema={h: pl.Utf8 for h in head},
                                     orient="row")
    return out


def write(path: Path, sheets: dict[str, pl.DataFrame], order: list[str], numeric: set[str]) -> Path:
    from .xlsx import write_sheets
    out = []
    for name in sorted(sheets, key=lambda n: order.index(n) if n in order else 99):
        df = sheets[name]
        rows = [[number(v) if c in numeric else v for c, v in zip(df.columns, r)] for r in df.iter_rows()]
        out.append((name, df.columns, rows))
    return write_sheets(path, out, bold_header=True, freeze=True, autofilter=True, auto_width=True)
