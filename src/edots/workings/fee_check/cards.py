"""The agreed rates of the fee check, from what the calculators read of the portals and keep by day:

    Myntra    AGENT WORK/MYNTRA/CALCULATOR/HISTORY   (myntra_calc/history.py, every day since 1 Nov 2026; older days with
              `myntra-calc --history-from`): COMMISSION and FIXED FEE per account, brand, article type and price slab
    Flipkart  AGENT WORK/FLIPKART/CALCULATOR/HISTORY (flipkart_price/rates.py, every day since 25 Dec 2026)

AJIO's margin, Myntra's logistics fees (a PDF) and Flipkart's franchise fee are in no calculator.
"""
from __future__ import annotations

import logging
from datetime import date, timedelta
from pathlib import Path

import polars as pl

from ..core import rate_history
from ..core.tables import pnum

log = logging.getLogger("bindal.fee_check")

F = pl.Float64
MYNTRA = {"ACCOUNT": pl.Utf8, "BRAND": pl.Utf8, "CATEGORY": pl.Utf8, "LO": F, "HI": F, "FROM": pl.Date, "TILL": pl.Date}
FLIPKART = {"BRAND": pl.Utf8, "CATEGORY": pl.Utf8, "FULFILMENT": pl.Utf8, "LO": F, "HI": F, "FROM": pl.Date, "TILL": pl.Date,
            "RATE": F, "FEE": F}


def months(first: date, last: date) -> list[date]:
    out, m = [], first.replace(day=1)
    while m <= last:
        out.append(m)
        m = (m + timedelta(days=32)).replace(day=1)
    return out


def _sheets(folder_names: tuple[str, ...], names: list[str], cache: Path) -> dict[str, pl.DataFrame]:
    """The rate history sheets of these month files, one under the other; {} when none is saved."""
    from ..core.drive import agent_folder
    folder = agent_folder(*folder_names)
    if folder is None:
        return {}
    have, out = folder.children(), {}
    for name in names:
        if name in have:
            for sheet, df in rate_history.read(folder.cached(name, cache, have[name])).items():
                out.setdefault(sheet, []).append(df)
    return {k: pl.concat(v, how="diagonal_relaxed") for k, v in out.items()}


def _dates() -> list[pl.Expr]:
    return [pl.col(a).str.slice(0, 10).str.to_date("%Y-%m-%d", strict=False).alias(b)
            for a, b in zip(rate_history.SEEN, ("FROM", "TILL"))]


def myntra_cards(sheets: dict[str, pl.DataFrame]) -> tuple[pl.DataFrame, pl.DataFrame]:
    """(commission with RATE, GST in it; fixed fee with FEE, without GST) of the rate history's sheets."""
    from ..business_report.myntra import ACCOUNT_OF
    out = []
    for sheet, col, name in (("COMMISSION", "Commission Percentage", "RATE"), ("FIXED FEE", "Fixed Fee", "FEE")):
        df = sheets.get(sheet)
        if df is None or not df.height:
            out.append(pl.DataFrame(schema={**MYNTRA, name: F}))
            continue
        out.append(df.select(pl.col("Seller ID").replace_strict(ACCOUNT_OF, default=None).alias("ACCOUNT"), pl.col("Brand").alias("BRAND"),
                             pl.col("Article Type").alias("CATEGORY"), pnum(pl.col("Lower Limit")).alias("LO"), pnum(pl.col("Upper Limit")).alias("HI"),
                             *_dates(), pnum(pl.col(col)).alias(name)).drop_nulls().unique())
    return out[0], out[1]


def myntra(first: date, last: date, cache: Path) -> tuple[pl.DataFrame, pl.DataFrame]:
    from ..myntra_calc import history
    return myntra_cards(_sheets(history.FOLDER, [history.file_name(m) for m in months(first, last)], cache))


def flipkart_card(sheets: dict[str, pl.DataFrame]) -> pl.DataFrame:
    """RATE (%) and FEE (fixed, pick and pack left in) by brand, category, fulfilment and seller price. Prices were read every
    Rs 25, so a slab is widened by that much on both sides: at an edge both slabs count and the higher rate is taken."""
    from ..flipkart_price import rates
    df = sheets.get(rates.SHEET)
    if df is None or not df.height:
        return pl.DataFrame(schema=FLIPKART)
    return df.select(pl.col("Brand").alias("BRAND"), pl.col("Category").alias("CATEGORY"), pl.col("Fulfilment").alias("FULFILMENT"),
                     (pnum(pl.col("Seller price from")) - rates.STEP).alias("LO"), (pnum(pl.col("Seller price to")) + rates.STEP).alias("HI"),
                     *_dates(), pnum(pl.col("Commission %")).alias("RATE"), pnum(pl.col("Fixed fee")).alias("FEE")).drop_nulls().unique()


def flipkart(first: date, last: date, cache: Path) -> pl.DataFrame:
    from ..flipkart_price import rates
    # the last day of a month is judged with the day after it too, which is in the next month's file
    return flipkart_card(_sheets(rates.FOLDER, [rates.file_name(m) for m in months(first - timedelta(days=1), last + timedelta(days=1))], cache))


def flipkart_brands(cache: Path) -> pl.DataFrame:
    """SKU -> BRAND as Flipkart writes it: the newest daily listing file (flipkart_price/listing_file.py)."""
    from datetime import datetime

    from ..core.drive import DriveFolder, agent_folder
    from ..core.tables import read_excel_text
    from ..flipkart_price.listing_file import FOLDER

    def day(text: str, fmt: str):
        try:
            return datetime.strptime(text, fmt)
        except ValueError:
            return None
    root = agent_folder(*FOLDER)
    found = {d: m for n, m in (root.children() if root else {}).items() if (d := day(n, "%b-%y"))}
    for month in sorted(found, reverse=True):
        folder = DriveFolder(found[month]["id"], root.http)
        files = {d: n for n in folder.children() if (d := day(n, "FLIPKART LISTING FILE %d-%b-%y.xlsx"))}
        if files:
            df = read_excel_text(folder.cached(files[max(files)], cache), "Listings")
            return df.select(pl.col("Seller SKU Id").alias("SKU"), pl.col("Brand").alias("BRAND")).drop_nulls()
    raise RuntimeError("no Flipkart listing file on Drive")
