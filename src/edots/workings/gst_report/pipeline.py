"""GST report (the 7th, 11 AM, and again the 8th, 3:30 PM): last month's sale, returns, GST, TCS and TDS of every portal, for the accountant.

    AGENT WORK/GST REPORT/<YYYY>/GST REPORT <MON-YY>.xlsx              the owner's hand-made GST REPORT, sheet for sheet, with a
                                                                       SUMMARY (portal wise, GSTIN wise), TCS TDS and NOTES in front
    AGENT WORK/GST REPORT/<YYYY>/GST REPORT <MON-YY> - BINDAL EXIM.xlsx    the other company (its own GSTIN), Myntra only

The files come from the owner's GSTR REPORT/INPUT folder and the reports the bots already keep (sources.py); how each portal
is counted is in lines.py. A portal whose file is not there is named and has no figures, never 0: the 7th tells what is still to be
put in the folder, the 8th takes it in, before GSTR-1's last day (the 11th). Nothing is filed and no portal is asked for anything.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from datetime import date
from pathlib import Path

from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core.drive import XLSX, agent_folder
from ..portal_monthly.pipeline import report_month
from . import book, sources
from .lines import PORTALS, SEPARATE, Month, read_month

log = logging.getLogger("bindal.gst")

FOLDER = "GST REPORT"
NAMES = {"AJIO": "AJIO"}        # a portal's name in a message, where it is not just its first letter in capitals
RULES = [
    "Flipkart: Sale and Return Cancellation are sale; Return and Cancellation are return. Its Cash Back Report's credit notes add to the sale value and its debit notes to the "
    "return value, without pieces.",
    "Flipkart: a line without the customer's state goes by the billing state, the buyer's GSTIN or, with CGST and SGST on it, our own state.",
    "Flipkart B2B sheets show the lines with a buyer's GSTIN. The same lines are in FL_GJ and the others: they are counted once.",
    "Myntra: sale is GSTR Packed, return is GSTR RTO and RT, at base value (without the GTA fee).",
    "Myntra's GSTR files show a TDS of 1%. Its payouts keep 0.1%, so the TDS here is the payouts'.",
    "AJIO: sale is every invoice of the month with goods shipped; return is every credit note made in the month, also of returns created before it.",
    "Meesho: tcs_sales and tcs_sales_return as they are.",
    "Nykaa: the lines Nykaa counted its TCS on, above 0 as sale and below 0 as return.",
    "Amazon: MTR B2C, Shipment as sale and Refund as return.",
    "Snapdeal: the sheets Total_Suboders and Returns.",
    "SJIT and Amazon stock transfers are between our own GSTINs. They are tax invoices, but not a sale.",
    "TCS is 0.5% of the net taxable value (0.25% CGST + 0.25% SGST, or 0.5% IGST; CBIC notification 15/2024-Central Tax). TDS on online sales is 0.1% "
    "(Income-tax Act 2025, section 393(1), table row 8(v); section 194-O before April 2026).",
]


def name_of(month: date, separate: str = "") -> str:
    return f"GST REPORT {month:%b-%y}".upper() + (f" - {separate}" if separate else "") + ".xlsx"


def still_missing(m: Month, separate: str = "") -> list[str]:
    """Every file still to come, in the order of the portals."""
    keys = [separate] if separate else [*PORTALS, "SJIT"]
    return [what for k in keys for what in m.missing.get(k, [])]


def notes_of(m: Month, files: sources.Files, unknown: list[str], separate: str = "") -> list[str]:
    out = [f"Made by eDots on {sources.stamp()} from the portals' files. Check it before a return is filed from it."]
    out += [f"STILL MISSING: {what}" for what in still_missing(m, separate)]
    if not files.folder:
        out.append(f"There is no folder for {m.month:%b-%y} in GSTR REPORT/INPUT yet: the portals whose files are downloaded by hand have no figures")
    out += [f"NOT USED: {r}" for r in m.refused]
    if unknown:
        out.append("NOT USED: files in the folder this report does not know: " + ", ".join(unknown))
    return out + ([] if separate else m.notes) + ["HOW IT IS COUNTED", *RULES]


def board(m: Month, notes: list[str]) -> dict:
    """The dashboard's figures (key `gst`)."""
    lines, tcs = book.of_book(m)
    kept: dict[str, float] = {}
    for r in book.tcs_rows(m, lines, tcs):
        if r["TCS BY PORTAL"] is not None:
            kept[r["PORTAL"]] = kept.get(r["PORTAL"], 0.0) + r["TCS BY PORTAL"]
    tds: dict[str, float] = {}
    for r in book.tds_rows(m, lines):
        if r["TDS BY PORTAL"] is not None:
            tds[r["PORTAL"]] = tds.get(r["PORTAL"], 0.0) + r["TDS BY PORTAL"]

    def two(v):
        return None if v is None else round(v, 2)
    rows = [{"portal": r["PORTAL"], "sale": two(r["SALE TAXABLE"]), "returns": two(r["RETURN TAXABLE"]), "net": two(r["NET TAXABLE"]), "tax": two(r["TOTAL TAX"]),
             "tcs": two(kept.get(r["PORTAL"])), "tds": two(tds.get(r["PORTAL"])), "complete": r["STATUS"] == "COMPLETE", "file": r["NET TAXABLE"] is not None}
            for r in book.portal_rows(m, lines)]
    gstins: dict[str, dict] = {}
    for r in book.totals(lines, ["GSTIN"]):
        gstins[r["GSTIN"]] = {"state": book.gstin_state(r["GSTIN"]), "net": two(r["NET TAXABLE"]), "igst": two(r["IGST"]), "cgst": two(r["CGST"]), "sgst": two(r["SGST"])}
    moved = book.moves(m)
    return {"month": f"{m.month:%Y-%m}", "missing": still_missing(m) + still_missing(m, *SEPARATE.values()), "portals": rows,
            "states": sorted(gstins.values(), key=lambda g: -(g["net"] or 0)),
            "others": [{"name": name, "net": two(t["NET TAXABLE"]), "tax": two(t["TOTAL TAX"])} for name in SEPARATE.values() for t in book.totals(book.of_book(m, name)[0], ["PORTAL"])],
            "transfers": None if moved is None else {"invoices": moved["INVOICE"].n_unique(), "value": two(moved["TAXABLE"].sum())},
            "notes": [n for n in notes if n not in RULES and not n.startswith(("STILL MISSING", "HOW IT IS", "Made by"))]}


def rupees(v: float | None) -> str:
    """Indian grouping, whole rupees: 1234567 -> 12,34,567."""
    if v is None:
        return book.NONE
    n = str(abs(round(v)))
    head, tail = n[:-3], n[-3:]
    while len(head) > 2:
        head, tail = head[:-2], f"{head[-2:]},{tail}"
    return ("-" if v < 0 else "") + "₹" + (f"{head},{tail}" if head else tail)


def message(b: dict, month: date) -> str:
    out = [f"🧾 <b>GST report · {month:%B %Y}</b>", ""]
    there = [r for r in b["portals"] if r["file"]]
    for r in there:
        out.append(f"• <b>{NAMES.get(r['portal'], r['portal'].title())}</b> net {rupees(r['net'])} · GST {rupees(r['tax'])}" + ("" if r["complete"] else " ⚠️ not complete"))
    if there:
        short = "" if all(r["complete"] for r in b["portals"]) else " (without what is missing)"
        out += ["", f"Total net <b>{rupees(sum(r['net'] for r in there))}</b> · GST <b>{rupees(sum(r['tax'] for r in there))}</b>{short}",
                f"TCS the portals show {rupees(sum(r['tcs'] or 0 for r in there))} · TDS {rupees(sum(r['tds'] or 0 for r in there))}"]
    for o in b["others"]:
        out.append(f"{telegram.esc(o['name'].title())}, its own GSTIN: net {rupees(o['net'])} · GST {rupees(o['tax'])}")
    if b["missing"]:
        out += ["", f"<b>Still missing</b> (put them in GSTR REPORT/INPUT/{f'{month:%b-%y}'.upper()}, then send /gst):", *(f"• {telegram.esc(w)}" for w in b["missing"])]
    return "\n".join(out)


def run(args) -> int:
    today = date.today()
    month = report_month(args.month, today)
    m0 = Month(month)
    if m0.last >= today:
        raise ValueError(f"{month:%b-%y} is not over yet")
    work = Path(tempfile.mkdtemp(prefix="gst_"))
    files = sources.from_folder(Path(args.folder)) if args.folder else sources.from_drive(month, m0.last, today, work)
    tables, unknown = sources.tables_of(files, work / "read")
    m = read_month(month, tables, files.sjit_made)
    for portal, gaps in files.gaps.items():
        for gap in gaps:
            m.lack(portal, gap)
    if not m.lines:
        raise RuntimeError(f"No portal's file of {month:%b-%y} was found: " + "; ".join(still_missing(m))[:600])

    out = output_dir("gst")
    main_notes = notes_of(m, files, unknown)
    books = []
    for separate in ("", *SEPARATE.values()):
        lines, _ = book.of_book(m, separate)
        if not lines.height:
            continue
        found = book.companies(lines)
        if len(found) > 1:
            raise RuntimeError(f"The lines of {name_of(month, separate)} are of {len(found)} companies (PANs): nothing is written")
        title = f"GST REPORT, {month:%B %Y}" + (f" - {separate}" if separate else "")
        books.append(book.write(out / name_of(month, separate), m, title, main_notes if not separate else notes_of(m, files, [], separate), separate))
    figures = board(m, main_notes)
    log.info("GST %s: %d portals with a file, missing: %s", f"{month:%b-%y}", sum(r["file"] for r in figures["portals"]), "; ".join(figures["missing"]) or "nothing")
    if not args.no_upload:
        folder = agent_folder(FOLDER, f"{month:%Y}", create=True)
        for path in books:
            folder.put(path, XLSX)
    text = message(figures, month)
    if args.no_telegram:
        print(text)
        return 0
    if month == report_month("", today):            # an older month made again does not replace the newest on the dashboard
        dashboard.publish("gst", figures)
    telegram.send(text)
    for path in books:
        telegram.send_document(path, f"🧾 <b>{telegram.esc(path.stem)}</b>")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py gst", description="The month's GST, TCS and TDS of every portal, for the accountant")
    p.add_argument("--month", default="", help="YYYY-MM (default: last month)")
    p.add_argument("--folder", default="", help="read the month's files from this folder of this computer instead of Drive (a test)")
    p.add_argument("--no-upload", action="store_true", help="keep the workbooks in output/gst only (test run)")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    return run_bot("GST report", p, run, argv, key="gst")
