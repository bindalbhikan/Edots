"""MASTER DATA's COST column, next to MASTER SKU (owner, 3 Dec 2026): FINAL COST of the row's MASTER STYLE CODE in the owner's
merged cost sheet. That file is found by its Drive id (COST_SHEET_ID), so it may be moved or renamed. Read only. A style
without a cost stays blank, never 0. When the file cannot be read, the costs already in the MasterSheet are kept and
Telegram says so."""
from __future__ import annotations

import logging
from pathlib import Path

from python_calamine import CalamineWorkbook

from ..core import master_sheet as ms
from ..core.config import required
from . import legacy as L

log = logging.getLogger("bindal.master_sheet")

COST = "COST"
FINAL_COST = "FINAL COST"


def _key(value) -> str:
    return L.text(value).upper()


def _read(rows: list[list], sku: str, cost: str) -> tuple[dict[str, float], list[str]]:
    """(SKU -> cost, the SKUs with two different costs, left out). No cost: not a number, or 0."""
    head = [_key(v) for v in rows[0]] if rows else []
    if sku not in head or cost not in head:
        raise ValueError(f"no {sku} / {cost} column")
    s, c = head.index(sku), head.index(cost)
    out: dict[str, float] = {}
    twice = set()
    for row in rows[1:]:
        key, value = _key(row[s]), row[c]
        if not key or isinstance(value, bool) or not isinstance(value, (int, float)) or value <= 0:
            continue
        value = round(float(value), 2)
        if out.setdefault(key, value) != value:
            twice.add(key)
    return {k: v for k, v in out.items() if k not in twice}, sorted(twice)


def parse(path: Path) -> tuple[dict[str, float], list[str]]:
    """The merged cost sheet: its first sheet, columns SKU and FINAL COST."""
    with CalamineWorkbook.from_path(str(path)) as wb:
        costs, twice = _read(wb.get_sheet_by_index(0).to_python(skip_empty_area=False), "SKU", FINAL_COST)
    if not costs:
        raise ValueError("no costs in it")
    return costs, twice


def saved(master: Path) -> dict[str, float]:
    """The costs the MasterSheet already has, per MASTER STYLE CODE."""
    with CalamineWorkbook.from_path(str(master)) as wb:
        name = ms.sheet_of(wb.sheet_names, ms.SHEET)
        try:
            return _read(wb.get_sheet_by_name(name).to_python(skip_empty_area=False), "MASTER STYLE CODE", COST)[0] if name else {}
        except ValueError:          # a sheet from before this column
            return {}


def read(work: Path, master: Path, notes: list[str], http=None) -> dict[str, float]:
    from ..core.drive import DriveFile
    try:
        file = DriveFile(required("COST_SHEET_ID"), http)
        path = file.download(work / "cost.xlsx")
        if file.meta.get("trashed"):
            raise ValueError("it is in Drive's bin; a new file needs its id in COST_SHEET_ID")
        costs, twice = parse(path)
    except Exception as exc:  # noqa: BLE001 - the costs already there count
        reason = str(exc) if isinstance(exc, ValueError) else type(exc).__name__
        log.warning("Cost sheet not used: %s", reason)
        costs = saved(master)
        notes.append(f"⚠️ Cost sheet not used ({reason}): " + (f"the {len(costs):,} costs already in {ms.FILE} kept" if costs
                                                              else "COST is blank"))
        return costs
    if twice:
        notes.append(f"⚠️ Two different costs in the cost sheet, left blank: {', '.join(twice[:10])}"
                     + (f" +{len(twice) - 10}" if len(twice) > 10 else ""))
    log.info("Cost sheet: %d SKUs", len(costs))
    return costs


def costs_of(rows: list[list], costs: dict[str, float]) -> list[float | None]:
    """COST per MASTER DATA row: one style, one cost."""
    style = L.MASTER_COLUMNS.index("FINAL MY SKU")
    return [costs.get(_key(row[style])) for row in rows]
