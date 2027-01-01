"""MASTER DATA's FIRST INWARD DATE, right of PORTAL LISTING DATE (owner, 31 Dec 2026): the first day any size of the row's
MASTER STYLE CODE got stock in OMSGuru, Virtual Stock counted too; the same date on every size and portal.

Source: OMSGuru's stock log (SKU transaction logs). A month about four months old moves to its Archive Logs, one file a
month for every warehouse; the newer days are exported, 15 days at most at a time, one warehouse at a time. A SKU's own
history page shows the newer days only. The logs are read oldest first and a SKU is done with its first date, kept in FILE
on Drive with the day each log is read to, so a run asks only for the days since."""
from __future__ import annotations

import io
import logging
import re
import time
import zipfile
from collections import Counter, defaultdict
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import TYPE_CHECKING

from python_calamine import CalamineWorkbook

from ..core import clients
from ..core import master_sheet as ms
from ..core.xlsx import write_sheets
from . import legacy as L

if TYPE_CHECKING:
    import polars as pl

log = logging.getLogger("bindal.master_sheet")

COLUMN = "FIRST INWARD DATE"
FILE = "FIRST INWARD STOCK.xlsx"
FIRST, READ = "FIRST INWARD", "READ TO"
ARCHIVE = "SkuTransactionLogs-"     # an archive file's name starts so; READ has each one read, with its last day
DAYS = 15               # OMSGuru's limit for one export (its page says a month)
MINUTES = 35            # no new export after this long: OMSGuru makes them one after another, 2 minutes each (a night needs 2)
KEPT = 119              # days back an export may start ("not older than 4 months", the shortest being 120 days)
# what puts stock in ("" = the log of 2023, which named no action for a bulk update), when it is not one of NOT_INWARD
INWARD = ("", "Manual Adjustments", "Putaway", "Auto Putaway", "Complete Putaway", "Virtual Stock")
NOT_INWARD = r"(?i)return|order #|revert|cancel|refold|IWT|transfer|picklist|^(un)?map "
# Warehouse 4 set up with 1 piece on each of 9,812 SKUs, all taken off again 7 minutes later: the date of a style only when
# the log has no other stock for it (owner, 1 Jan 2027)
SET_UP_NOTE = "Warehouse 4 set-up"
SET_UP = (datetime(2025, 12, 1, 16, 40), datetime(2025, 12, 1, 16, 47))

First = dict[str, tuple[date, str, str]]        # SKU -> (day, action, note)


def _rank(entry: tuple[date, str, str]) -> tuple[bool, date]:
    """What the first entry is the least of: real stock before the set-up, then the day."""
    return entry[2] == SET_UP_NOTE, entry[0]


def _day(value) -> date | None:
    return value.date() if isinstance(value, datetime) else value if isinstance(value, date) else None


def inwards(data: bytes) -> "pl.DataFrame":
    """sku, time, action, note of the log's lines that put new stock in, oldest first (an archive's or an export's CSV)."""
    import polars as pl
    if data[:2] == b"PK":
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            data = z.read(next(n for n in z.namelist() if n.lower().endswith(".csv")))
    df = pl.read_csv(data, infer_schema_length=0, truncate_ragged_lines=True, encoding="utf8-lossy")
    exported = "Action" in df.columns
    action, time = ("Action", "Date") if exported else ("Transaction", "Time")
    if missing := {"Sku Code", action, time, "Qty", "Notes"} - set(df.columns):
        raise ValueError(f"stock log without {', '.join(sorted(missing))}")
    when = pl.col(time).str.to_datetime("%B %d, %Y %I:%M:%S %p" if exported else "%Y-%m-%d %H:%M:%S")
    return (df.select(sku=pl.col("Sku Code").str.strip_chars().str.to_uppercase(), time=when,
                      action=pl.col(action).fill_null("").str.strip_chars(), note=pl.col("Notes").fill_null(""),
                      qty=pl.col("Qty").cast(pl.Int64, strict=False))
            .filter((pl.col("qty") > 0) & pl.col("sku").is_not_null() & (pl.col("sku") != "")
                    & pl.col("action").is_in(INWARD) & ~pl.col("note").str.contains(NOT_INWARD))
            .with_columns(note=pl.when(pl.col("time").is_between(*SET_UP) & (pl.col("qty") == 1))
                          .then(pl.lit(SET_UP_NOTE)).otherwise(pl.col("note")))
            .drop("qty").sort("time", maintain_order=True))


def add(first: First, data: bytes) -> int:
    """The first date of the SKUs that have none yet (an earlier one replaces a later, real stock the set-up); how many
    SKUs are new."""
    import polars as pl
    before = len(first)
    lines = inwards(data).with_columns(set_up=pl.col("note") == SET_UP_NOTE)
    for sku, when, action, note, _ in lines.unique(["sku", "set_up"], keep="first", maintain_order=True).iter_rows():
        entry = (when.date(), action, note)
        if sku not in first or _rank(entry) < _rank(first[sku]):
            first[sku] = entry
    return len(first) - before


def load(path: Path) -> tuple[First, dict[str, date]]:
    with CalamineWorkbook.from_path(str(path)) as wb:
        first = {L.text(r[0]): (_day(r[1]), L.text(r[2]), L.text(r[3])) for r in wb.get_sheet_by_name(FIRST).to_python()[1:]}
        read = {L.text(r[0]): _day(r[1]) for r in wb.get_sheet_by_name(READ).to_python()[1:]}
    if not first or None in read.values() or any(v[0] is None for v in first.values()):
        raise ValueError(f"{FILE} is not as the run wrote it")
    return first, read


def save(path: Path, first: First, read: dict[str, date]) -> Path:
    return write_sheets(path, [(FIRST, ["SKU", "DATE", "ACTION", "NOTE"], [[k, *v] for k, v in sorted(first.items())]),
                               (READ, ["LOG", "READ TO"], [list(x) for x in read.items()])],
                        bold_header=True, freeze=True, autofilter=True, column_widths=[(0, 3, 28)])


def windows(after: date, until: date) -> list[tuple[date, date]]:
    """The exports for the days after `after` up to `until`, oldest first."""
    out, start = [], after + timedelta(days=1)
    while start <= until:
        end = min(start + timedelta(days=DAYS - 1), until)
        out.append((start, end))
        start = end + timedelta(days=1)
    return out


def catch_up(client, first: First, read: dict[str, date], today: date, notes: list[str]) -> None:
    """The logs not read yet, oldest first: every archive file (a month can have two, or come late), then each warehouse's own
    days up to yesterday."""
    houses = client.warehouses()
    client.set_warehouse(next(iter(houses)))
    for _, end, name, url in client.stock_log_archives():
        if name not in read:
            log.info("Stock log archive %s: %d new SKUs", name, add(first, client.get(url).content))
            read[name] = end
    archived = max((day for name, day in read.items() if name.startswith(ARCHIVE)), default=None)
    stop = time.monotonic() + MINUTES * 60
    for house, name in houses.items():
        client.set_warehouse(house)         # an export holds the chosen warehouse only
        done = max(d for d in (read.get(house), archived, today - timedelta(days=KEPT)) if d)
        for start, end in windows(done, today - timedelta(days=1)):
            if time.monotonic() >= stop:
                break
            log.info("Stock log %s, %s to %s: %d new SKUs", name, start, end, add(first, client.export_stock_log(start, end)))
            read[house] = end
        if (left := (today - timedelta(days=1) - read.get(house, done)).days) > 0:
            notes.append(f"ℹ️ {COLUMN}: {name}'s stock log is read to {read.get(house, done):%d %b %Y}, {left} days left for the next runs")


def style_index(rows: list[list]) -> tuple[dict[str, str], dict[str, str]]:
    """(sized SKU -> MASTER STYLE CODE, MY SKU -> MASTER STYLE CODE) of MASTER DATA; the commonest when there are two."""
    my, size, final, style = (L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU"))
    sized, plain = defaultdict(Counter), defaultdict(Counter)
    for row in rows:
        if code := L.text(row[style]).upper():
            for table, columns in ((sized, (size, final)), (plain, (my, style))):
                for at in columns:
                    if key := L.text(row[at]).upper():
                        table[key][code] += 1
    return tuple({k: c.most_common(1)[0][0] for k, c in t.items()} for t in (sized, plain))


def style_of(sku: str, sized: dict[str, str], plain: dict[str, str], same) -> str:
    """The MASTER STYLE CODE of a SKU of the log: as it is, else without its brand prefix (DB-WU-1-M51-XL), else its style
    without the size; same = the pipeline's plain_style."""
    if sku in sized:
        return sized[sku]
    parsed = L.parse_and_clean(sku)
    if parsed:
        return (sized.get(parsed.normalized) or plain.get(parsed.my_sku) or plain.get(same(parsed.my_sku)) or "")
    return plain.get(sku) or plain.get(L.parent_family_base(sku)) or ""


def by_style(rows: list[list], first: First, same) -> dict[str, date]:
    """MASTER STYLE CODE -> the earliest day of any of its sizes. A style the log does not have takes the date of the style
    OMSGuru has its listings mapped to (COORD-CG-1-P1, a listing of COORD-CG-1-P17)."""
    sized, plain = style_index(rows)
    best: First = {}
    for sku, entry in first.items():
        code = style_of(sku, sized, plain, same)
        if code and (code not in best or _rank(entry) < _rank(best[code])):
            best[code] = entry
    style, product = (L.MASTER_COLUMNS.index(n) for n in ("FINAL MY SKU", "Product SkuCode (Reference Only)"))
    mapped: First = {}
    for row in rows:
        code = L.text(row[style]).upper()
        if code and code not in best and (sku := L.text(row[product]).upper()):
            entry = best.get(style_of(sku, sized, plain, same))
            if entry and (code not in mapped or _rank(entry) < _rank(mapped[code])):
                mapped[code] = entry
    return {code: entry[0] for code, entry in (best | mapped).items()}


def saved(master: Path) -> dict[str, date]:
    """The dates the MasterSheet already has, per MASTER STYLE CODE."""
    with CalamineWorkbook.from_path(str(master)) as wb:
        name = ms.sheet_of(wb.sheet_names, ms.SHEET)
        rows = wb.get_sheet_by_name(name).to_python(skip_empty_area=False) if name else []
    head = [L.text(v) for v in rows[0]] if rows else []
    if COLUMN not in head or "MASTER STYLE CODE" not in head:
        return {}
    style, at = head.index("MASTER STYLE CODE"), head.index(COLUMN)
    return {L.text(r[style]).upper(): d for r in rows[1:] if (d := _day(r[at])) and L.text(r[style])}


def read(work: Path, folder, rows: list[list], master: Path, notes: list[str], save_it: bool, same, client=None) -> dict[str, date]:
    """MASTER STYLE CODE -> its first inward day. A log that cannot be read leaves the dates there are, and Telegram says so."""
    try:
        path = folder.download(FILE, work / "stock" / FILE)
        first, done = load(path) if path else ({}, {})
    except Exception as exc:  # noqa: BLE001 - the dates already in the sheet count
        log.warning("%s not used: %s", FILE, exc)
        notes.append(f"⚠️ {FILE} not used ({type(exc).__name__}): the {COLUMN}s already in {ms.FILE} kept")
        return saved(master)
    before = (len(first), dict(done))
    try:
        catch_up(client or clients.omsguru(), first, done, date.today(), notes)
    except Exception as exc:  # noqa: BLE001 - what was read counts, the rest is asked for again next time
        log.warning("Stock log not read to the end: %s", exc)
        notes.append(f"⚠️ OMSGuru's stock log not read to the end ({re.sub(r'https?://\S+', '', str(exc))[:120]}): the next run goes on from there")
    if save_it and (len(first), done) != before and first:
        try:
            folder.put(save(work / FILE, first, done))
        except Exception as exc:  # noqa: BLE001 - only this run's new days are lost, and read again next time
            notes.append(f"⚠️ {FILE} not saved: {type(exc).__name__}")
    log.info("First inward: %d SKUs, read to %s", len(first), {k: str(v) for k, v in done.items() if not k.startswith(ARCHIVE)})
    return by_style(rows, first, same)


def dates_of(rows: list[list], dates: dict[str, date]) -> list[datetime | None]:
    """FIRST INWARD DATE per MASTER DATA row: one style, one date; blank when OMSGuru's log has no stock for it."""
    style = L.MASTER_COLUMNS.index("FINAL MY SKU")
    found = (dates.get(L.text(row[style]).upper()) for row in rows)
    return [datetime(d.year, d.month, d.day) if d else None for d in found]
