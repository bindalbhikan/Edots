"""The reports the morning reports batch (`run.py reports`, 9 AM) asks a portal for and saves, so the
workings later in the day only read a file and never wait for a portal:

    AGENT WORK/<PORTAL>/DAILY REPORTS/<PORTAL> <KIND> <first day> TO <last day>.xlsx

e.g. FLIPKART/DAILY REPORTS/FLIPKART ORDER REPORT 2026-10-16 TO 2026-12-14.xlsx, or AJIO's returns 30 days a
file. One set per portal and kind: a newer batch moves the older files to the Drive trash. The name says the days the file holds, so a reader knows when it is
older than the day it wants (the batch failed that morning) and names it, never shows the missing days as 0.

Myntra's daily reports are not here: they stay jobs on the partner portal (owner, 16 Nov 2026), which the workings
download (`portals/myntra.py`). The monthly files are PORTAL REPORTS (`portal_reports.py`).
"""
from __future__ import annotations

import logging
import re
import shutil
import tempfile
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import date, timedelta
from pathlib import Path

from .drive import DriveFolder, agent_folder

log = logging.getLogger("bindal.daily_reports")

FOLDER = "DAILY REPORTS"
BATCH_DAYS = 90                 # the days of returns the batch holds of a portal (AJIO, Flipkart)
# kind -> the words in the file name; a kind can be one file or several windows (AJIO's returns: 30 days a file)
KINDS = {"orders": "ORDER REPORT", "returns": "RETURN REPORT", "credit notes": "CREDIT NOTE REPORT"}


@dataclass(frozen=True)
class Saved:
    path: Path
    first: date
    last: date


@dataclass
class Read:
    """The saved files of a kind for a window: newest first, never two for the same day; the days of the window
    no file holds (named by the reader, never shown as 0)."""
    files: list[Saved]
    missing: list[date]

    @property
    def through(self) -> date | None:
        return max((f.last for f in self.files), default=None)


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


def covers(portal: str, kind: str, first: date, last: date) -> bool:
    """Every day of first..last is held by a saved file (a second try of the batch asks for nothing again)."""
    folder = _folder(portal)
    if not folder:
        return False
    held = {a + timedelta(days=i) for _, a, b in _pick(_ours(folder, portal, kind), first, last)
            for i in range((b - a).days + 1)}
    return all(first + timedelta(days=i) in held for i in range((last - first).days + 1))


def save_set(portal: str, kind: str, parts: list[tuple[date, date, Path]], batch: Sequence[tuple[date, date]] = ()) -> list[str]:
    """Upload the windows of one batch as the portal's <kind> reports; every other file of that kind ending on or
    before the newest day saved goes to the Drive trash (one ending later, from a later day's batch, stays). batch:
    every window of the batch, when an earlier try saved some of them already: those stay too. The names saved."""
    from .portal_reports import _trash
    if not parts:
        return []
    folder = _folder(portal, create=True)
    assert folder is not None
    old = _ours(folder, portal, kind)
    names = []
    with tempfile.TemporaryDirectory() as tmp:
        for first, last, file in parts:
            name = file_name(portal, kind, first, last, file.suffix.lower() or ".xlsx")
            src = file if file.name == name else Path(shutil.copy2(file, Path(tmp) / name))
            folder.put(src, "application/octet-stream")
            names.append(name)
    newest = max(last for _, last, _ in parts)
    for n, (meta, window) in old.items():
        if n not in names and window not in batch and window[1] <= newest:          # a newer file (a later day's batch) stays
            _trash(folder, meta["id"], n)
    log.info("%s/%s: %s", portal.upper(), FOLDER, ", ".join(names))
    return names


def save(portal: str, kind: str, first: date, last: date, file: Path) -> str:
    """One file as the portal's <kind> report of first..last (save_set of one)."""
    return save_set(portal, kind, [(first, last, file)])[0]


def _pick(found: dict[str, tuple[dict, tuple[date, date]]], first: date, last: date) -> list[tuple[str, date, date]]:
    """The files touching first..last, newest first, leaving out one that shares a day with a newer one."""
    out: list[tuple[str, date, date]] = []
    for name, (_, (a, b)) in sorted(found.items(), key=lambda x: (x[1][1][1], x[1][1][0]), reverse=True):
        if b < first or a > last or any(a <= y and x <= b for _, x, y in out):
            continue
        out.append((name, a, b))
    return out


def read(portal: str, kind: str, first: date, last: date, dest: Path, wait_minutes: float = 0,
         poll_seconds: int = 60) -> Read:
    """The saved <kind> reports of the portal that hold first..last, downloaded into dest. With wait_minutes: while
    the batch has not saved a file reaching `last` yet (it runs a bit before the reader), Drive is looked at again
    every poll_seconds, at most that long."""
    import time
    deadline = time.time() + wait_minutes * 60
    dest.mkdir(parents=True, exist_ok=True)
    while True:
        folder = _folder(portal)
        found = _ours(folder, portal, kind) if folder else {}
        picked = _pick(found, first, last)
        reach = max((b for _, _, b in picked), default=None)
        if (reach is not None and reach >= last) or time.time() >= deadline:
            break
        log.info("%s %s: waiting for the batch's file up to %s", portal, kind, last)
        time.sleep(poll_seconds)
    files, held = [], set()
    for name, a, b in picked:
        path = folder.download(name, dest / name) if folder else None
        if path is None:
            continue
        files.append(Saved(path, a, b))
        held.update(a + timedelta(days=i) for i in range((b - a).days + 1))
    missing = [d for d in (first + timedelta(days=i) for i in range((last - first).days + 1)) if d not in held]
    return Read(files, missing)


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


def missing_text(days: list[date]) -> str:
    """Days as short ranges: 01 Dec to 03 Dec, 05 Dec."""
    out, run = [], []
    for d in sorted(days):
        if run and d != run[-1] + timedelta(days=1):
            out.append(run)
            run = []
        run.append(d)
    if run:
        out.append(run)
    return ", ".join(f"{r[0]:%d %b}" if len(r) == 1 else f"{r[0]:%d %b} to {r[-1]:%d %b}" for r in out)
