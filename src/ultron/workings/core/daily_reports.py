"""The reports the morning reports batch (`run.py reports`, 9:40 AM) asks a portal for and saves, so the
workings later in the day only read a file and never wait for a portal:

    AGENT WORK/<PORTAL>/DAILY REPORTS/<PORTAL> <KIND> <first day> TO <last day>.xlsx

e.g. FLIPKART/DAILY REPORTS/FLIPKART ORDER REPORT 2026-10-16 TO 2026-12-14.xlsx. One file per portal and kind: a
newer one moves the older to the Drive trash. The name says the days the file holds, so a reader knows when it is
older than the day it wants (the batch failed that morning) and names it, never shows the missing days as 0.

Myntra's daily reports are not here: they stay jobs on the partner portal (owner, 16 Nov 2026), which the workings
download (`portals/myntra.py`). The monthly files are PORTAL REPORTS (`portal_reports.py`).
"""
from __future__ import annotations

import logging
import re
import shutil
import tempfile
from dataclasses import dataclass
from datetime import date
from pathlib import Path

from .drive import DriveFolder, agent_folder

log = logging.getLogger("bindal.daily_reports")

FOLDER = "DAILY REPORTS"
KINDS = {"orders": "ORDER REPORT"}


@dataclass(frozen=True)
class Saved:
    path: Path
    first: date
    last: date


def file_name(portal: str, kind: str, first: date, last: date, ext: str = ".xlsx") -> str:
    return f"{portal.upper()} {KINDS[kind]} {first:%Y-%m-%d} TO {last:%Y-%m-%d}{ext}"


def days_of(portal: str, kind: str, name: str) -> tuple[date, date] | None:
    """(first, last) of a saved file's name; None when the name is not one of this portal's <kind> files."""
    m = re.fullmatch(rf"{re.escape(portal.upper())} {KINDS[kind]} (\d{{4}}-\d\d-\d\d) TO (\d{{4}}-\d\d-\d\d)\.\w+", name)
    if not m:
        return None
    return date.fromisoformat(m.group(1)), date.fromisoformat(m.group(2))


def _folder(portal: str, create: bool = False) -> DriveFolder | None:
    return agent_folder(portal.upper(), FOLDER, create=create)


def _ours(folder: DriveFolder, portal: str, kind: str) -> dict[str, tuple[dict, tuple[date, date]]]:
    return {n: (meta, days) for n, meta in folder.children().items() if (days := days_of(portal, kind, n))}


def have(portal: str, kind: str, first: date, last: date) -> bool:
    """The file for exactly these days is already saved (a second try of the batch asks for nothing again)."""
    folder = _folder(portal)
    return bool(folder) and any(d == (first, last) for _, d in _ours(folder, portal, kind).values())


def save(portal: str, kind: str, first: date, last: date, file: Path) -> str:
    """Upload file as the portal's <kind> report of first..last; the files of that kind ending on or before `last`
    go to the Drive trash (one ending later, from a later day's batch, stays). The name saved."""
    from .portal_reports import _trash
    name = file_name(portal, kind, first, last, file.suffix.lower() or ".xlsx")
    folder = _folder(portal, create=True)
    assert folder is not None
    old = _ours(folder, portal, kind)
    with tempfile.TemporaryDirectory() as tmp:
        src = file if file.name == name else Path(shutil.copy2(file, Path(tmp) / name))
        folder.put(src, "application/octet-stream")
    for n, (meta, (_, until)) in old.items():
        if n != name and until <= last:          # a newer file (a later day's batch) stays
            _trash(folder, meta["id"], n)
    log.info("%s/%s: %s", portal.upper(), FOLDER, name)
    return name


def latest(portal: str, kind: str, dest: Path) -> Saved | None:
    """The newest saved <kind> report of the portal (the one reaching the latest day), downloaded into dest;
    None when there is none."""
    folder = _folder(portal)
    if not folder:
        return None
    found = _ours(folder, portal, kind)
    if not found:
        return None
    name, (_, (first, last)) = max(found.items(), key=lambda x: (x[1][1][1], x[1][1][0]))
    path = folder.download(name, dest / name)
    return Saved(path, first, last) if path else None
