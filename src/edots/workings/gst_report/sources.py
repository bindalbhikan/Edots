"""Where the month's files are on Drive:

  * the owner's folder BINDAL EXPORTS/ACCOUNTING/GSTR REPORT/INPUT/<MON-YY>: the files downloaded by hand from Myntra (GSTR
    Packed / RTO / RT), Meesho, Nykaa, Amazon and Snapdeal, whatever their names; INPUT/SJIT holds Myntra's movement files
  * AGENT WORK/PORTAL REPORTS (core/portal_reports.py): Flipkart's Sales Report, AJIO's order, return and payment reports,
    Myntra's payment reports
  * AGENT WORK/AJIO/DAILY REPORTS (core/daily_reports.py): AJIO's returns as of this morning (a credit note can come weeks
    after its return was created)

Everything is only read.
"""
from __future__ import annotations

import logging
import re
from collections.abc import Iterable
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import daily_reports
from ..core import portal_reports as pr
from ..core.drive import API, DriveFolder, agent_folder
from ..portals.myntra import ACCOUNTS
from .lines import Table, read_file

log = logging.getLogger("bindal.gst")

INPUT = "ACCOUNTING/GSTR REPORT/INPUT"      # under the folder AGENT WORK is in
SJIT = "SJIT"
RETURNS_BACK = 62                           # days before the month a return can be created and still get its credit note in it
SJIT_AFTER = 75                             # a movement file goes back about 45 to 90 days: one made later is of no use


@dataclass
class Files:
    """The month's files on this computer, the oldest first where two can hold the same line."""
    paths: list[Path] = field(default_factory=list)
    by_hand: list[str] = field(default_factory=list)
    sjit_made: date | None = None
    folder: str = ""                        # the hand folder read, "" when it is not there
    gaps: dict[str, list[str]] = field(default_factory=dict)


def previous(month: date, n: int = 1) -> date:
    for _ in range(n):
        month = (month - timedelta(days=1)).replace(day=1)
    return month


def is_month_folder(name: str, month: date) -> bool:
    """"NOV-26", "JULY-26", "Nov 2026" are the folder of that month."""
    found = re.fullmatch(r"\s*([A-Za-z]{3,9})[\s_-]*(\d{2}|\d{4})\s*", name)
    if not found:
        return False
    word, year = found.group(1).lower(), int(found.group(2)) % 100
    return year == month.year % 100 and f"{month:%B}".lower().startswith(word[:3]) and (len(word) == 3 or word == "sept" or f"{month:%B}".lower().startswith(word))


def sjit_day(name: str) -> date | None:
    """The day Myntra made a movement file, from its name (2026-11-04_..._STN_Movement.zip)."""
    found = re.match(r"(\d{4}-\d\d-\d\d)_.*(STN|RTV)_Movement", name, re.I)
    try:
        return date.fromisoformat(found.group(1)) if found else None
    except ValueError:
        return None


def input_folder() -> DriveFolder | None:
    work = agent_folder()
    assert work is not None
    r = work._check(work.http.get(f"{API}/{work.folder_id}", params={"fields": "parents", "supportsAllDrives": "true"}, timeout=60), "parents")
    parents = r.json().get("parents") or []
    folder: DriveFolder | None = DriveFolder(parents[0], work.http) if parents else None
    for name in [n for n in INPUT.split("/")]:
        folder = folder.subfolder(name) if folder else None
    return folder


def _get(folder: DriveFolder, names: Iterable[str], dest: Path) -> list[Path]:
    dest.mkdir(parents=True, exist_ok=True)
    return [p for n in names if (p := folder.download(n, dest / re.sub(r"[^\w .()-]", "_", n)))]


def from_drive(month: date, last: date, today: date, work: Path) -> Files:
    out = Files()
    # the reports the bots keep: the oldest first
    for portal, kind, back, account in [("FLIPKART", "sales", 0, ""), ("AJIO", "sale", 2, ""), ("AJIO", "return", 2, ""), ("AJIO", "payment", 0, ""),
                                        *(("MYNTRA", "payment", 0, a) for a in ACCOUNTS)]:
        for n in range(back, -1, -1):
            m = previous(month, n)
            got = pr.load(portal, m, kind, work / f"{portal}_{kind}_{m:%Y%m}_{account}", account)
            out.paths += got
            whole = [p for p in got if " PARTIAL" not in p.name]
            # an order invoiced on the 1st was placed the month before; the month before that matters only for AJIO's late ones
            if not whole and n <= 1 and kind in ("sale", "sales"):
                out.gaps.setdefault(portal, []).append(f"{portal} {pr.KINDS[kind]} {pr.label(m).upper()}")
    # an invoice of the month's last days can ship after the month's report was saved: the 9 AM batch's newer lines win
    orders = daily_reports.read("AJIO", "orders", month - timedelta(days=31), min(last, today), work / "ajio_daily_orders")
    out.paths += [f.path for f in sorted(orders.files, key=lambda f: f.last)]
    first = month - timedelta(days=RETURNS_BACK)
    daily = daily_reports.read("AJIO", "returns", first, min(last, today), work / "ajio_daily")
    out.paths += [f.path for f in sorted(daily.files, key=lambda f: f.last)]
    lost = [d for d in daily.missing if d >= month - timedelta(days=31)]
    kept = {m for m in (previous(month), month) if any(pr.file_name("AJIO", m, "return", "", "") + p.suffix == p.name for p in out.paths)}
    lost = [d for d in lost if d.replace(day=1) not in kept]
    if lost:
        out.gaps.setdefault("AJIO", []).append(f"AJIO returns created {min(lost):%d %b} to {max(lost):%d %b}")

    hand = input_folder()
    if hand is None:
        log.warning("The GST input folder (%s) is not on Drive", INPUT)
        return out
    children = hand.children()
    for name, meta in children.items():
        if meta["mimeType"] == DriveFolder.FOLDER and is_month_folder(name, month):
            folder = DriveFolder(meta["id"], hand.http)
            names = [n for n, f in folder.children().items() if f["mimeType"] != DriveFolder.FOLDER]
            got = _get(folder, sorted(names), work / "hand")
            out.folder, out.by_hand = name, sorted(names)
            out.paths = [p for p in got] + out.paths          # a portal report of the bots is newer than a hand download
    if SJIT in children:
        folder = DriveFolder(children[SJIT]["id"], hand.http)
        made = {n: d for n in folder.children() if (d := sjit_day(n)) and month < d <= last + timedelta(days=SJIT_AFTER)}
        newest = sorted(set(made.values()))[-3:]
        out.paths += _get(folder, [n for n, d in sorted(made.items(), key=lambda x: (x[1], x[0])) if d in newest], work / "sjit")
        out.sjit_made = max(made.values(), default=None)
    return out


def from_folder(folder: Path) -> Files:
    """The same from a folder of this computer, for a test: every file in it, by name."""
    paths = sorted(p for p in folder.iterdir() if p.is_file())
    return Files(paths, [p.name for p in paths], max((d for p in paths if (d := sjit_day(p.name))), default=None), folder.name)


def tables_of(files: Files, work: Path) -> tuple[list[Table], list[str]]:
    """(the tables, the hand files that hold nothing this report knows)."""
    work.mkdir(parents=True, exist_ok=True)
    out: list[Table] = []
    unknown = []
    for i, path in enumerate(files.paths):
        sub = work / str(i)
        sub.mkdir(exist_ok=True)
        try:
            found = read_file(path, sub)
        except Exception as exc:  # noqa: BLE001 - one broken download must not stop the others; it is named
            log.warning("%s not read: %s", path.name, exc)
            unknown.append(f"{path.name} (cannot be opened)")
            continue
        if not found and path.name in files.by_hand:
            unknown.append(path.name)
        log.info("%s: %s", path.name, ", ".join(f"{t.kind} {t.df.height}" for t in found) or "nothing for this report")
        out += found
    return out, unknown


def stamp() -> str:
    return f"{datetime.now():%d %b %Y, %I:%M %p}"
