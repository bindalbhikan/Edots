"""AJIO ads / TOT gap, monthly: G4 amount per month against the TOT marketing charge AJIO took.

On the 3rd of every month at 9 AM (worker cron), and again on the 5th when the 3rd's run did
not save the report (--if-missing). The SRM statement of accounts (the AJIO vendor ledger)
from STATEMENT_FROM to yesterday is fetched, the hand-run tool's rules build the single-sheet
report (engine.py, unchanged), and it goes to Drive AGENT WORK/AJIO/Ajio Ads Gap Working/output/
AJIO_Simple_Monthly_G4_Charges.xlsx (replaced in place), with a Telegram table.
"""
from __future__ import annotations

import argparse
import importlib
import logging
import os
import tempfile
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import env, output_dir
from ..core.drive import DriveFolder
from ..core import clients, rust_shadow

log = logging.getLogger("bindal.ajio_ads")

REPORT_NAME = "AJIO_Simple_Monthly_G4_Charges.xlsx"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


def done_this_month(out: DriveFolder | None, today: date) -> bool:
    """The report on Drive was already saved this month on or after the 3rd."""
    f = (out.children().get(REPORT_NAME) if out else None)
    if not f:
        return False
    saved = datetime.fromisoformat(f["modifiedTime"].replace("Z", "+00:00")).astimezone().date()
    return saved.year == today.year and saved.month == today.month and saved.day >= 3


def fetch_statement(work: Path, start: date, end: date) -> int:
    """The SRM statement as the StatementOfAccount*.xlsx the tool reads; rows written."""
    from ..ajio_spf.inputs import write_xlsx
    from ..portals.srm import PAYMENT_COLUMNS, payment_rows
    srm = clients.srm()
    rows = payment_rows(srm.statement(start, end))
    if not rows:
        raise RuntimeError(f"SRM statement {start}..{end} has no lines")
    write_xlsx(work / "input" / f"StatementOfAccount_{end:%d-%m-%Y}_bot.xlsx",
               {"Sheet1": (list(PAYMENT_COLUMNS), rows)})
    return len(rows)


def report_table(path: Path) -> list[list]:
    from openpyxl import load_workbook
    ws = load_workbook(path, read_only=True, data_only=True).active
    return [list(r) for r in ws.iter_rows(values_only=True) if any(v is not None for v in r)]


def month_rows(rows: list[list]) -> list[dict]:
    """The report's month lines for the dashboard: G4, charge without GST / total, % (or None
    where no charge was posted yet)."""
    out = []
    for r in rows:
        if not r or not hasattr(r[0], "strftime") or not isinstance(r[1], (int, float)):
            continue
        cell = lambda i: r[i] if len(r) > i and isinstance(r[i], (int, float)) else None  # noqa: E731
        pct = cell(5)
        out.append({"month": r[0].strftime("%Y-%m"), "g4": round(r[1], 2), "charge": cell(2), "total": cell(4),
                    "pct": round(pct * 100, 2) if pct is not None and pct < 1 else pct,
                    "status": str(r[6]) if len(r) > 6 and r[6] else ""})
    return out


def summary_text(rows: list[list], start: date, end: date, n: int) -> str:
    """Month | G4 (lakh) | marketing charge | %, 28 wide: fits a phone."""
    lines = [f"{'Month':<7}{'G4':>8}{'Mkt':>8}{'%':>5}"]
    for r in rows[1:]:
        month, g4, total = r[0], r[1], r[4] if len(r) > 4 else None
        pct = r[5] if len(r) > 5 else None
        if month is None or not isinstance(g4, (int, float)):
            continue
        mkt = f"{total:,.0f}" if isinstance(total, (int, float)) else "-"
        p = f"{pct * 100:.1f}" if isinstance(pct, (int, float)) and pct < 1 else (
            f"{pct:.1f}" if isinstance(pct, (int, float)) else "-")
        label = f"{month:%b-%y}" if hasattr(month, "strftime") else str(month)[:6]
        lines.append(f"{label:<7}{g4 / 1e5:>7.2f}L{mkt:>8}{p:>5}")
    return "\n".join(["📣 <b>AJIO ads / TOT gap</b>",
                      f"<i>SRM statement {start:%d %b %Y} - {end:%d %b %Y}, {n} lines</i>", "",
                      "<pre>" + telegram.esc("\n".join(lines)) + "</pre>", "",
                      "📁 Drive: AGENT WORK / AJIO / Ajio Ads Gap Working / output"])


LEDGER_FIELDS = ("DT", "DOCDATE", "AMOUNT", "TEXT", "VENDORCODE")


def run(args) -> int:
    rec = rust_shadow.start("ajio-ads")
    try:
        return _run(args, rec)
    finally:
        rec.save()


def _run(args, rec: rust_shadow.Recorder) -> int:
    if not env("AJIO_ADS_FOLDER_ID"):
        raise RuntimeError("AJIO_ADS_FOLDER_ID (Drive folder AJIO/Ajio Ads Gap Working) not set")
    today = date.today()
    root = DriveFolder(env("AJIO_ADS_FOLDER_ID"))
    out = root.subfolder("output", create=not args.no_upload)
    if args.if_missing and done_this_month(out, today):
        log.info("Report already saved this month: nothing to do")
        return 0
    start = datetime.strptime(env("STATEMENT_FROM", "2026-01-01"), "%Y-%m-%d").date()
    end = today - timedelta(days=1)
    work = Path(tempfile.mkdtemp(prefix="ajio_ads_"))
    n = fetch_statement(work, start, end)
    os.environ["AJIO_ADS_DIR"] = str(work)
    from . import engine
    engine = importlib.reload(engine)             # picks up AJIO_ADS_DIR
    engine.main()
    report = Path(engine.TARGET)
    if rec.on:      # what the report's rules read (the statement as the engine sees it), for the Rust shadow
        rec.put("ledger", [{k: r.get(k) for k in LEDGER_FIELDS} for r in engine.read_sheet(engine.latest_statement())])
    (output_dir("ajio_ads") / REPORT_NAME).write_bytes(report.read_bytes())
    if not args.no_upload:
        out.put(report, XLSX)
    table = report_table(report)
    text = summary_text(table, start, end, n)
    months = month_rows(table)
    rec.put("period", {"start": start, "end": end, "lines": n})
    rec.put("table", table)
    rec.put("text", text)
    rec.put("months", months)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
        telegram.send_document(report, f"<b>{REPORT_NAME}</b>")
    dashboard.publish("ajio_ads", {"from": start, "to": end, "lines": n, "months": months})
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py ajio-ads", description="AJIO ads / TOT gap, monthly")
    p.add_argument("--if-missing", action="store_true",
                   help="do nothing when this month's report is already on Drive (the 5th's retry)")
    p.add_argument("--no-upload", action="store_true", help="keep the report in output/ajio_ads only")
    p.add_argument("--no-telegram", action="store_true", help="print the summary instead of sending it")
    return run_bot("AJIO ads / TOT gap", p, run, argv, key="ajio_ads")
