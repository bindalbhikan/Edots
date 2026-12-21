"""The owner's Google Sheet ACTIVE INACTIVE SHEET (STATUS_SHEET_ID), read each run (owner, 3 Dec 2026): its FABRIC CODE tab
is the workbook's FABRIC CODE sheet, its SIMILER tab the MASTER SKU sheet, and its ACTIVE / INACTIVE / PERMANENT INACTIVE
tabs give MASTER DATA's last column, STATUS, and its SIZES tab the SIZE column (owner, 12 Dec 2026; a style not there takes the
workbook's LAUNCH DATE & SIZE COUNT sizes). Read only. A copy is kept in AGENT WORK/MASTER SHEET; when Google or a tab cannot be read that copy is used and
Telegram says so, and without a copy the run fails with nothing written."""
from __future__ import annotations

import logging
from collections import Counter
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import NamedTuple

from python_calamine import CalamineWorkbook

from ..core.config import required
from . import legacy as L

log = logging.getLogger("bindal.master_sheet")

FILE = "ACTIVE INACTIVE SHEET.xlsx"
FABRIC = "FABRIC CODE"
MASTER = "MASTER SKU"                             # the workbook's sheet; the tab is SIMILER
SIMILAR_TABS = ("SIMILER", "SIMILAR")
SIMILAR_COLUMNS = ("NEW STYLE", "NEW SKU", "MASTER STYLE", "MASTER SKU")
SHORT = 0.7
FABRIC_COLUMNS = ["SKU", "FABRCI CODE"]          # the owner's heading, as the tool reads it
STATUSES = ("ACTIVE", "INACTIVE", "PERMANENT INACTIVE")        # a SKU in two tabs: the first of these
SIZES = "SIZES"                                   # pairs of columns: a style, then SIZE (XS,S,M,L,XL); a later pair wins
LAUNCH = "LAUNCH DATE & SIZE COUNT"               # the workbook's sheet: SKU, SIZES, the default


def _key(value) -> str:
    return L.text(value).upper()


class Sheet(NamedTuple):
    fabric: dict[str, str]          # SKU -> fabric code
    status: dict[str, str]          # SKU -> status
    twice: list[str]                # SKUs in two status tabs
    similar: tuple[list, list]      # the SIMILER tab: headers, its complete rows
    skipped: int                    # its rows with a SKU missing or a formula error
    size: dict[str, str]            # style -> sizes (SIZES tab; empty when the tab is missing)

    def sizes(self) -> tuple[int, int, int]:
        return len(self.fabric), len(self.status), len(self.similar[1])


def _similar(wb) -> tuple[tuple[list, list], int]:
    name = next((n for n in SIMILAR_TABS if n in wb.sheet_names), None)
    if name is None:
        raise ValueError(f"no {SIMILAR_TABS[0]} tab")
    rows = wb.get_sheet_by_name(name).to_python(skip_empty_area=False)
    head = [_key(v) for v in rows[0]] if rows else []
    missing = [c for c in SIMILAR_COLUMNS if c not in head]
    if missing:
        raise ValueError(f"no {', '.join(missing)} column in {name}")
    at = [head.index(c) for c in SIMILAR_COLUMNS]
    filled = [r for r in rows[1:] if any(L.text(r[i]) for i in at)]
    good = [r for r in filled if all(L.text(r[i]) and not L.text(r[i]).startswith("#") for i in at)]
    return (rows[0], good), len(filled) - len(good)


def _size(value) -> str:
    return ",".join(p for p in (s.strip() for s in _key(value).split(",")) if p)


def size_pairs(head: list, rows: list) -> dict[str, str]:
    """Style -> sizes from each SIZE column and the style column on its left (SKU, RELIST SKU WITH DIFF SIZE)."""
    out: dict[str, str] = {}
    for at in (i for i, h in enumerate(head) if i and _key(h) in ("SIZE", "SIZES") and _key(head[i - 1])):
        for r in rows:
            sku, size = _key(r[at - 1]), _size(r[at])
            if sku and size and not sku.startswith("#") and not size.startswith("#"):
                out[sku] = size
    return out


def parse(path: Path) -> Sheet:
    """Raises when a tab or a column it needs is missing, or the fabric codes, all statuses or the SIMILER rows are empty."""
    tabs = {}
    with CalamineWorkbook.from_path(str(path)) as wb:
        similar, skipped = _similar(wb)
        size = {}
        if SIZES in wb.sheet_names:
            rows = wb.get_sheet_by_name(SIZES).to_python(skip_empty_area=False)
            size = size_pairs(rows[0], rows[1:]) if rows else {}
        for name in (FABRIC, *STATUSES):
            if name not in wb.sheet_names:
                raise ValueError(f"no {name} tab")
            rows = wb.get_sheet_by_name(name).to_python(skip_empty_area=False)
            head = [_key(v) for v in rows[0]] if rows else []
            if "SKU" not in head:
                raise ValueError(f"no SKU column in {name}")
            tabs[name] = (head, rows[1:])
    head, rows = tabs[FABRIC]
    code = next((head.index(h) for h in ("FABRCI CODE", "FABRIC CODE") if h in head), None)
    if code is None:
        raise ValueError(f"no fabric code column in {FABRIC}")
    fabric = {_key(r[head.index("SKU")]): L.text(r[code]) for r in rows
              if _key(r[head.index("SKU")]) and L.text(r[code]) and not L.text(r[code]).startswith("#")}
    status: dict[str, str] = {}
    twice = []
    for name in STATUSES:
        head, rows = tabs[name]
        for sku in dict.fromkeys(_key(r[head.index("SKU")]) for r in rows):
            if sku and not sku.startswith("#"):
                if sku in status:
                    twice.append(sku)
                status.setdefault(sku, name)
    if not fabric or not status or not similar[1]:
        raise ValueError("empty")
    return Sheet(fabric, status, twice, similar, skipped, size)


def being_edited(new: tuple[int, ...], before: tuple[int, ...], modified: str, now: datetime) -> bool:
    """The sheet holds far fewer fabric codes, statuses or SIMILER rows than before and was changed within the hour: a tab cleared to
    paste a new list (3 Dec 2026: 1 of 1,206 codes was read). One left so for longer is meant."""
    short = any(n < SHORT * b for n, b in zip(new, before, strict=True))
    return short and now - datetime.fromisoformat(modified.replace("Z", "+00:00")) < timedelta(hours=1)


def read(work: Path, folder, notes: list[str], save: bool, known: tuple[int, int, int] = (0, 0, 0)) -> Sheet:
    """The sheet from Google, else its copy in folder (AGENT WORK/MASTER SHEET). known: the workbook's own sizes, what a
    first run without a copy is measured against."""
    from ..core.drive import XLSX, DriveFile
    path = work / FILE
    copy = folder.download(FILE, work / "copy" / FILE)
    last = parse(copy) if copy else None
    try:
        sheet = DriveFile(required("STATUS_SHEET_ID"), folder.http)
        path.write_bytes(sheet.export_xlsx())
        data = parse(path)
        before = last.sizes() if last else known
        if being_edited(data.sizes(), before, sheet.metadata()["modifiedTime"], datetime.now(timezone.utc)):
            raise ValueError("being edited: fabric codes, statuses, SIMILER rows now "
                             f"{', '.join(map(str, data.sizes()))}, before {', '.join(map(str, before))}")
    except Exception as exc:  # noqa: BLE001 - the last copy counts
        reason = str(exc) if isinstance(exc, ValueError) else type(exc).__name__
        log.warning("ACTIVE INACTIVE SHEET not used: %s", reason)
        if last is None:
            raise RuntimeError(f"ACTIVE INACTIVE SHEET not used ({reason}) and no copy of it on Drive (nothing written)") from exc
        data = last
        notes.append(f"⚠️ ACTIVE INACTIVE SHEET not used ({reason}): its last copy used")
    else:
        if save:
            try:
                folder.put(path, XLSX)
            except Exception as exc:  # noqa: BLE001 - the run itself has the fresh sheet
                notes.append(f"⚠️ {FILE} copy not saved: {type(exc).__name__}")
    if data.twice:
        notes.append(f"⚠️ In two status tabs (ACTIVE first, then INACTIVE): {', '.join(data.twice[:10])}"
                     + (f" +{len(data.twice) - 10}" if len(data.twice) > 10 else ""))
    if not data.size:
        notes.append(f"⚠️ No {SIZES} tab read: SIZE from {LAUNCH} only")
    if data.skipped:
        notes.append(f"⚠️ SIMILER tab: {data.skipped} rows with a SKU missing, not used")
    log.info("ACTIVE INACTIVE SHEET: %d fabric codes, %s, %d SIMILER rows, %d sizes", len(data.fabric),
             dict(Counter(data.status.values())), len(data.similar[1]), len(data.size))
    return data


def master_sku_sheet(sheets, similar: tuple[list, list]):
    """The owner's sheets with MASTER SKU as the Google Sheet's SIMILER tab has it."""
    at = next((i for i, s in enumerate(sheets) if s[0] == MASTER), 0)
    return [*(s for s in sheets[:at] if s[0] != MASTER), (MASTER, *similar, []), *(s for s in sheets[at:] if s[0] != MASTER)]


def fabric_sheet(sheets, fabric: dict[str, str]):
    """The owner's sheets with FABRIC CODE from the Google Sheet. A SKU only the workbook has keeps its code, at the end."""
    out, old, at = [], [], len(sheets)
    for i, (name, headers, rows, merges) in enumerate(sheets):
        if name != FABRIC:
            out.append((name, headers, rows, merges))
            continue
        at = i
        rows = [list(r) for r in rows]
        for (r0, c0), (r1, c1) in merges:           # 0-based, the header is row 0
            for r in range(max(r0, 1), r1 + 1):
                for c in range(c0, c1 + 1):
                    rows[r - 1][c] = rows[max(r0, 1) - 1][c0]
        head = [_key(h) for h in headers]
        sku, code = head.index("SKU"), next(head.index(h) for h in ("FABRCI CODE", "FABRIC CODE") if h in head)
        old = [[_key(r[sku]), L.text(r[code])] for r in rows if _key(r[sku]) not in fabric and _key(r[sku]) and L.text(r[code])]
    out.insert(at, (FABRIC, list(FABRIC_COLUMNS), [[k, v] for k, v in fabric.items()] + old, []))
    return out, len(old)


def statuses_of(rows: list[list], status: dict[str, str]) -> list[str]:
    """STATUS per MASTER DATA row: of its MY SKU, else of its MASTER STYLE CODE; blank when in no tab."""
    my, final_my = L.MASTER_COLUMNS.index("MY SKU"), L.MASTER_COLUMNS.index("FINAL MY SKU")
    return [status.get(_key(r[my])) or status.get(_key(r[final_my]), "") for r in rows]


def sizes_of(rows: list[list], size: dict[str, str], sheets) -> tuple[list[str], Counter]:
    """SIZE per MASTER DATA row: the SIZES tab's for its MY SKU, else its MASTER STYLE CODE; else the workbook's LAUNCH DATE &
    SIZE COUNT sizes the same way; blank when neither has it. Also how many came from where."""
    default: dict[str, str] = {}
    for name, headers, sheet_rows, _ in sheets:
        if name == LAUNCH:
            default = size_pairs([*headers], sheet_rows)
    my, final_my = L.MASTER_COLUMNS.index("MY SKU"), L.MASTER_COLUMNS.index("FINAL MY SKU")
    out, where = [], Counter()
    for r in rows:
        keys = (_key(r[my]), _key(r[final_my]))
        got = next((size[k] for k in keys if k in size), "")
        source = SIZES if got else ""
        if not got:
            got = next((default[k] for k in keys if k in default), "")
            source = LAUNCH if got else ""
        out.append(got)
        where[source] += 1
    return out, where
