"""The SKU master, one file for every working (owner, 24 Nov 2026): Drive AGENT WORK/MASTER SHEET/MasterSheet.xlsx.

Sheets: MASTER DATA (every listing, REMARK UNMAPPED = not in OMSGuru, INACTIVE = not there and off on the
portal, UNMANAGED = on its UnManaged tab; updated at 1 AM by the master-sheet working, the owner's OMSGuru mapping tool), and the owner's own MASTER SKU / FABRIC CODE /
LAUNCH DATE & SIZE COUNT. Older files also had UNMAPPED LISTINGS / REMOVED LISTINGS (still read). Read it only through read() / download() here.

The owner renamed two columns (24 Nov 2026): FINAL SKU -> MASTER SKU, FINAL MY SKU -> MASTER STYLE CODE. read()
gives the old names too, so a reader written for them keeps working.
"""
from __future__ import annotations

from pathlib import Path
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import polars as pl

FOLDER = "MASTER SHEET"
FILE = "MasterSheet.xlsx"
SHEET = "MASTER DATA"                      # sheet names in capitals (owner, 24 Nov 2026); was "MasterData"
REMOVED = "REMOVED LISTINGS"
UNMAPPED = "UNMAPPED LISTINGS"             # in a portal's listing file, not in OMSGuru
NEED = "NEED DATA"                         # MasterData rows with a value missing (MISSING names it); not read
PORTAL_FOLDER = "PORTAL SHEET"             # AGENT WORK/MASTER SHEET/PORTAL SHEET: the owner's portal data, read each run
OLD_SHEET = "Master"                       # the layout before 24 Nov 2026
RENAMED = {"MASTER SKU": "FINAL SKU", "MASTER STYLE CODE": "FINAL MY SKU"}   # new name -> the old one
# MASTER DATA Channel Name -> Myntra account (portals/myntra.py ACCOUNTS)
MYNTRA_ACCOUNT = {"MYNTRA PPMP": "MAIN", "MYNTRA": "MAIN", "MYNTRA FMCC": "FMCC", "MYNTRA DBCC": "DBCC",
                  "MYNTRA EXIM": "EXIM"}


def sheet_of(names: list[str], name: str) -> str | None:
    """The workbook's sheet called `name`, whatever its case or spacing ("MasterData" is MASTER DATA)."""
    key = name.upper().replace(" ", "")
    return next((n for n in names if n.upper().replace(" ", "") == key), None)


def download(dest: Path) -> Path:
    """MasterSheet.xlsx from AGENT WORK/MASTER SHEET into dest (a copy already there with the same content is reused)."""
    from .drive import agent_folder
    folder = agent_folder(FOLDER)
    path = folder.cached(FILE, Path(dest)) if folder else None
    if path is None:
        raise RuntimeError(f"{FILE} not found in Drive AGENT WORK/{FOLDER}")
    return path


def listing_sheet(path: Path, sheet: str) -> "pl.DataFrame":
    """Read the wide generated listing table directly into string columns with calamine."""
    import polars as pl

    return pl.read_excel(path, sheet_name=sheet, read_options={"dtypes": "string"},
                         drop_empty_cols=False, raise_if_empty=False)


def read(path: Path, removed: bool = True) -> "pl.DataFrame":
    """MasterData (then REMOVED LISTINGS when removed=True) as text columns, with the old column names FINAL SKU /
    FINAL MY SKU added. A file in the old layout (sheet Master) is read as it is."""
    import polars as pl
    from python_calamine import CalamineWorkbook

    from .tables import read_excel_text
    names = CalamineWorkbook.from_path(str(path)).sheet_names
    main = sheet_of(names, SHEET)
    if main is None:
        return read_excel_text(path, OLD_SHEET)
    frames = [listing_sheet(path, main)]
    if removed and "REMARK" not in frames[0].columns:  # legacy workbooks keep additional listings on these tabs
        frames += [read_excel_text(path, n) for n in (sheet_of(names, UNMAPPED), sheet_of(names, REMOVED)) if n]
    df = pl.concat([f for f in frames if f.width], how="diagonal")
    return df.with_columns(pl.col(new).alias(old) for new, old in RENAMED.items() if new in df.columns and old not in df.columns)


def load(dest: Path, removed: bool = True) -> "pl.DataFrame":
    """download() then read()."""
    return read(download(dest), removed)
