"""Myntra rate history: what the calculator reads from the portal each day, kept in one file per month for every
account (owner, 8 Dec 2026: "ek jagah save karna he monthly", all accounts), for the CTA / incentive claim working:
TP events, incentive anchors, the rate card by date (Commission, Fixed Fee with Incentive Value, Seller Marketing) and
the logistics rate card PDF.

Drive AGENT WORK/MYNTRA/CALCULATOR/HISTORY/MYNTRA RATE HISTORY <MON-YY>.xlsx; the PDFs in HISTORY/PDF. A row is kept
once (every column but the dates the same) with From Date / Till Date: the days it was on the portal. Past events
leave the portal's Recommendations, so only these daily copies keep them. Read from the same files V2 reads
(portal_anchors_*.txt, the rate card export), so the history is what the calculator used.
"""
from __future__ import annotations

import logging
from datetime import date
from pathlib import Path

import polars as pl

from ..core import rate_history
from ..core.rate_history import merge, read, text as _text  # noqa: F401 - merge, read: the callers' names

log = logging.getLogger("bindal.myntra_calc.history")

FOLDER = ("MYNTRA", "CALCULATOR", "HISTORY")
TP = ["Seller ID", "Style ID", "Brand", "Event From", "Event To", "Cohort", "Opt-in", "TP Settlement",
      "TP Comm % (incl GST)", "TP Fixed Fee (incl GST)"]
ANCHOR = ["Seller ID", "Style ID", "Brand", "Anchor Settlement", "Tolerance %", "Opt-in", "Updated On"]
PDFS = ["Rate Card PDF"]
EXPORT_SHEETS = ("Commission", "Fixed Fee", "Seller Marketing")
SHEETS = ["TP EVENTS", "INCENTIVE ANCHORS", "COMMISSION", "FIXED FEE", "SELLER MARKETING", "RATE CARD PDFS"]
DROP = ("Rate Date", "Brand Filter", "Fulfilment Mode")
NUMERIC = {"Seller ID", "Style ID", "TP Settlement", "TP Comm % (incl GST)", "TP Fixed Fee (incl GST)", "Anchor Settlement",
           "Tolerance %", "Lower Limit", "Upper Limit", "Commission Percentage", "Minimum Commission", "Fixed Fee",
           "Incentive Value", "contributionPercentage", "Term ID"}


def file_name(day: date) -> str:
    return f"MYNTRA RATE HISTORY {day:%b-%y}".upper() + ".xlsx"


def from_anchors(seller: str, path: Path, day: date) -> dict[str, pl.DataFrame]:
    """TP EVENTS and INCENTIVE ANCHORS of one portal_anchors_*.txt (the scanner's / scan.py's format)."""
    tp, inc = [], []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        rec = dict(p.split("=", 1) for p in line.split("|"))
        if rec.get("type") == "tp":
            tp.append({"Seller ID": seller, "Style ID": rec.get("style"), "Brand": rec.get("brand"),
                       "Event From": rec.get("from"), "Event To": rec.get("to"), "Cohort": rec.get("cohort"),
                       "Opt-in": "Yes" if rec.get("optin") == "1" else "No", "TP Settlement": rec.get("settlement"),
                       "TP Comm % (incl GST)": rec.get("commission"), "TP Fixed Fee (incl GST)": rec.get("fixedfee")})
        else:
            inc.append({"Seller ID": seller, "Style ID": rec.get("style"), "Brand": rec.get("brand"),
                        "Anchor Settlement": rec.get("settlement"), "Tolerance %": rec.get("tolerance"),
                        "Opt-in": "Yes" if rec.get("optin") == "1" else "No", "Updated On": rec.get("updated")})
    return {"TP EVENTS": rate_history.frame(tp, TP, day), "INCENTIVE ANCHORS": rate_history.frame(inc, ANCHOR, day)}


def from_export(seller: str, path: Path, day: date) -> dict[str, pl.DataFrame]:
    """COMMISSION / FIXED FEE / SELLER MARKETING of one rate card export (the portal's download or scan.export)."""
    from python_calamine import CalamineWorkbook
    wb, out = CalamineWorkbook.from_path(str(path)), {}
    for sheet in EXPORT_SHEETS:
        if sheet not in wb.sheet_names:
            continue
        rows = wb.get_sheet_by_name(sheet).to_python()
        if not rows:
            continue
        head = [str(h) for h in rows[0]]
        cols = ["Seller ID"] + [h for h in head if h not in DROP]
        found = [{"Seller ID": seller, **{h: _text(v) for h, v in zip(head, r)}} for r in rows[1:] if any(x not in ("", None) for x in r)]
        out[sheet.upper()] = rate_history.frame(found, cols, day)
    return out


def from_pdf(name: str, day: date) -> dict[str, pl.DataFrame]:
    return {"RATE CARD PDFS": rate_history.frame([{"Rate Card PDF": name}], PDFS, day)}


def write(path: Path, sheets: dict[str, pl.DataFrame]) -> Path:
    return rate_history.write(path, sheets, SHEETS, NUMERIC)


def add(by_month: dict[str, dict[str, pl.DataFrame]], day: date, parts: dict[str, pl.DataFrame]) -> None:
    month = by_month.setdefault(file_name(day), {})
    for name, df in parts.items():
        month[name] = merge(month.get(name), df)


def save(by_month: dict[str, dict[str, pl.DataFrame]], dest: Path, pdfs: dict[str, bytes], upload: bool) -> list[str]:
    """Merge into each month's file on Drive (kept rows stay) and put it back; the PDFs into HISTORY/PDF once each.
    Returns the files' links (or local paths when not uploading)."""
    from ..core.drive import DriveFile, agent_folder
    folder = agent_folder(*FOLDER, create=upload)
    links = []
    for name, parts in by_month.items():
        old = read(folder.cached(name, dest / "cache") if folder else None)
        merged = {**old, **{k: merge(old.get(k), v) for k, v in parts.items()}}
        path = write(dest / name, merged)
        if upload:
            links.append(DriveFile(folder.put(path, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")).url)
        else:
            links.append(str(path))
    if upload and pdfs:
        pdf_folder = agent_folder(*FOLDER, "PDF", create=True)
        have = pdf_folder.children()
        for name, data in pdfs.items():
            if name not in have:
                p = dest / name
                p.write_bytes(data)
                pdf_folder.put(p, "application/pdf")
    return links
