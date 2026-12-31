"""Myntra listing sheets (owner, 31 Dec 2026): what became of every uploaded sheet, and the upload of new ones on the owner's word.

  python run.py myntra-listing                                    only reads: the sheets of the last 30 days, and a check of those waiting
  python run.py myntra-listing --upload [--account X] [--limit 1] sends the waiting sheets that pass the check

  Drive AGENT WORK/MYNTRA/LISTING UPLOAD/<ACCOUNT>/*.xlsx    Myntra's own template, filled: one brand and article type a file
  Drive AGENT WORK/MYNTRA/LISTING UPLOAD/LISTING STATUS.xlsx LOTS (each sheet on the portal), UPLOADS (what this bot sent)
"""
from __future__ import annotations

import argparse
import hashlib
import logging
import tempfile
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

from python_calamine import CalamineWorkbook

from ..core import clients, telegram
from ..core.app import run_bot
from ..core.drive import XLSX, agent_folder
from ..core.xlsx import write_sheets
from ..portals import myntra as mp
from . import portal as listing
from .sheet import Sheet, check

log = logging.getLogger("bindal.myntra_listing")

FOLDER, BOOK = ("MYNTRA", "LISTING UPLOAD"), "LISTING STATUS.xlsx"
LOTS_HEAD = ["ACCOUNT", "LOT", "UPLOADED", "BRAND", "ARTICLE TYPE", "STYLES", "FAILED", "STATE", "MYNTRA STATUS", "WHY", "QC"]
UPLOADS_HEAD = ["WHEN", "ACCOUNT", "FILE", "BRAND", "ARTICLE TYPE", "STYLES", "SKUS", "LOT", "RESULT", "FILE MARK"]
DEFAULT_STUDIO = "other_studios"


def read_uploads(path: Path | None) -> list[list[str]]:
    if path is None:
        return []
    book = CalamineWorkbook.from_path(str(path))
    if "UPLOADS" not in book.sheet_names:
        raise RuntimeError(f"{BOOK} has no sheet UPLOADS: which files were sent already is not known, nothing sent")
    rows = book.get_sheet_by_name("UPLOADS").to_python(skip_empty_area=False)
    return [[str(int(c)) if isinstance(c, float) and c.is_integer() else str(c or "") for c in r] for r in rows[1:] if any(r)]


def mark(data: bytes) -> str:
    """The file's own mark: the same file is never sent twice, a corrected one is a new file."""
    return hashlib.sha256(data).hexdigest()[:20]


def lot_rows(account: str, lots: list[listing.Lot]) -> list[list]:
    return [[account, str(x.id), x.created, x.brand, x.article, x.products, x.failed, x.state, x.status, x.why,
             ", ".join(f"{k.replace('QC_', '').replace('_', ' ').lower()} {n}" for k, n in x.qc.items())] for x in lots]


def waiting(folder, account: str, work: Path, sent: dict[tuple[str, str], str], portal) -> list[tuple[str, bytes, Sheet]]:
    """The account's files not sent yet, each with its check."""
    sub = folder.subfolder(account)
    names = sorted(n for n in (sub.children() if sub else {}) if n.lower().endswith(".xlsx") and not n.startswith("~$"))
    out, articles, brands = [], None, None
    (work / account).mkdir(exist_ok=True)
    for name in names:
        path = sub.download(name, work / account / name)
        data = path.read_bytes() if path else b""
        if (account, mark(data)) in sent:
            continue
        if articles is None:
            articles, brands = listing.article_types(portal), listing.brands(portal)
        out.append((name, data, check(data, articles, brands)))
    return out


def send(portal, account: str, files: list, studio: str, limit: int) -> list[list]:
    """Upload the checked files; an UPLOADS row for each one Myntra has or may have."""
    rows = []
    for name, data, sheet in files:
        if sheet.problems or (limit and len(rows) >= limit):
            continue
        row = [f"{datetime.now():%d-%m-%Y %H:%M}", account, name, sheet.brand, sheet.article, sheet.styles, sheet.skus]
        try:
            lot = listing.upload(portal, name, data, sheet.brand, sheet.article, studio)
            rows.append([*row, str(lot), "SENT", mark(data)])
        except mp.PortalUnsure as exc:
            log.warning("%s %s: %s", account, name, exc)
            rows.append([*row, "", "NOT SURE: look on Myntra before sending it again", mark(data)])
    return rows


def message(states: dict[str, list[listing.Lot]], ready: list, bad: list, sent: list, notes: list[str], days: int) -> str:
    esc = telegram.esc
    lines = ["👗 <b>Myntra listing sheets</b>", f"<i>Uploaded in the last {days} days</i>", ""]
    for account, lots in states.items():
        n = Counter(x.state for x in lots)
        lines.append(f"<b>{account}</b>: {len(lots)} sheets · {n[listing.DONE]} done · {n[listing.WORKING]} in progress · {n[listing.FAILED]} failed")
    failed = [(a, x) for a, lots in states.items() for x in lots if x.state == listing.FAILED]
    if failed:
        lines += ["", "❌ <b>Failed</b>", *(f"• {a} {x.id} {esc(x.brand)} {esc(x.article)}: {esc(x.why or x.status)}" for a, x in failed[:12])]
        lines += [f"… {len(failed) - 12} more in the Excel"] if len(failed) > 12 else []
    if sent:
        lines += ["", "⬆️ <b>Uploaded now</b>", *(f"• {r[1]} {esc(r[2])}: {('lot ' + r[7]) if r[7] else esc(r[8])}" for r in sent)]
    if ready:
        lines += ["", "🟢 <b>Ready to upload</b>", *(f"• {a} {esc(n)}: {esc(s.brand)}, {esc(s.article)}, {s.styles} styles" for a, n, s in ready[:10]),
                  "Send them: /mylisting upload"]
    if bad:
        lines += ["", "⚠️ <b>Not sent, to be corrected</b>", *(f"• {a} {esc(n)}: {esc('; '.join(s.problems))}" for a, n, s in bad[:10])]
    if notes:
        lines += ["", "⚠️ <b>Not read</b>", *(f"• {esc(n)}" for n in notes)]
    return "\n".join([*lines, "", f"📁 Drive: AGENT WORK / {' / '.join(FOLDER)}"])


def run(args) -> int:
    work = Path(tempfile.mkdtemp(prefix="myntra_listing_"))
    save = not args.no_upload
    folder = agent_folder(*FOLDER, create=save)
    if save:
        for account in mp.ACCOUNTS:
            folder.subfolder(account, create=True)
    (work / "saved").mkdir()
    uploads = read_uploads(folder.download(BOOK, work / "saved" / BOOK) if folder else None)
    known = {(r[1], r[9]): r[7] for r in uploads}
    today = date.today()
    states, rows, ready, bad, sent, notes = {}, [], [], [], [], []

    def write() -> None:
        if save:
            folder.put(write_sheets(work / BOOK, [("LOTS", LOTS_HEAD, rows), ("UPLOADS", UPLOADS_HEAD, sent + uploads)],
                                    bold_header=True, freeze=True, auto_width=True, autofilter=True), XLSX)

    for account in mp.ACCOUNTS:
        try:
            portal = clients.myntra(account)
            files = waiting(folder, account, work, known, portal) if folder else []
            lots = listing.lots(portal, today - timedelta(days=args.days), today)
            if args.upload and args.account in ("", account):
                left = args.limit - len(sent) if args.limit else 0
                if not args.limit or left > 0:
                    new = send(portal, account, files, next((x.studio for x in lots if x.studio), DEFAULT_STUDIO), left)
                    sent += new
                    if new:
                        write()         # what was sent is on Drive at once: a run that breaks off later never sends it again
                        lots = listing.lots(portal, today - timedelta(days=args.days), today)
            gone = {r[9] for r in sent if r[1] == account}
            for name, data, sheet in files:
                if mark(data) not in gone:
                    (bad if sheet.problems else ready).append((account, name, sheet))
            states[account] = lots
            rows += lot_rows(account, lots)
            clients.myntra_done(portal, account)
        except Exception as exc:  # noqa: BLE001 - one account's trouble is named, the others go on
            log.exception("%s", account)
            notes.append(f"{account}: {str(exc)[:200]}")
    if not states:
        raise RuntimeError("No Myntra account could be read: " + "; ".join(notes))
    write()
    text = message(states, ready, bad, sent, notes, args.days)
    print(text) if args.no_telegram else telegram.send(text)
    return 1 if notes else 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py myntra-listing", description="Myntra listing sheets: status of the uploaded ones, upload of new ones")
    p.add_argument("--upload", action="store_true", help="send the waiting sheets that pass the check")
    p.add_argument("--account", default="", choices=["", *mp.ACCOUNTS], help="with --upload: only this account's")
    p.add_argument("--limit", type=int, default=0, help="with --upload: at most this many sheets (1 = a test)")
    p.add_argument("--days", type=int, default=30, help="status of the sheets uploaded in the last N days")
    p.add_argument("--no-upload", action="store_true", help="save nothing on Drive (not with --upload)")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")

    def checked(args) -> int:
        if args.upload and args.no_upload:
            raise RuntimeError("--upload needs the record on Drive: not with --no-upload")
        return run(args)
    return run_bot("Myntra listing sheets", p, checked, argv, key="myntra-listing")
