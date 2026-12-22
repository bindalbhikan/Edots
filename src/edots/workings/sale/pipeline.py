"""Daily sale report: OMSGuru (all channels) + Flipkart FBF + Myntra SJIT -> SALE REPORT.xlsx -> Telegram.

What is written for each report day:
  OMS blocks (AZ/FX/FBA, MEESHO, AJIO B2C, FLIPKART, MYNTRA, NYKAA, SNAPDEAL): GROSS by order date
  FBF : GROSS and Cancel from Flipkart Seller Hub (Flipkart warehouses only)
  SLIKK: GROSS by order date from the Slikk brand dashboard (portals/slikk.py; login by SMS code from the Phone
        OTP sheet); a failed login or no code leaves its cells blank and is named, the report still goes out
  SJIT: GROSS and Cancel from the Myntra Seller_Orders_Report, fetched from the partner portal
        with a saved login session and/or dropped by hand into the SJIT Drive folder;
        when no report covers the day, its cells stay blank and the report names the day (never a 0)
  RETURN: the RETURN rows of the team's Daily OTP sheet (MYNTRA_OTP_SHEET_ID), summed per day and block,
        written into blank (or 0) RETURN cells only: a number already there (typed by hand) is kept (returns.py)
  CANCEL of the OMS blocks: the ERP's cancelled pieces (GR GRN Report, Stock Type "Cancel") by the date written in
        Trans. Remarks, not the voucher date (owner, 9 Dec 2026), for the report days and the month before
        (erp_cancel.py); an ERP that cannot be read leaves those CANCEL cells blank, named
  ZERO FILL (owner, 8 Dec 2026): after all sources, every GROSS / RETURN / Cancel cell of the report days that is
        still blank gets a 0 (no data that day = 0). Cells whose source failed or did not cover the day stay blank
        and are named: a failed FBF / Slikk, an SJIT day no report covers, RETURN when the Daily OTP sheet was not
        read, and a RETURN row whose COUNT is not typed yet.
A source that fails is skipped and reported on Telegram; the rest of the report is still written.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import dashboard, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import ROOT, csv_list, env, num, output_dir
from ..core.drive import DriveFile
from ..core.files import replace_atomically
from .oms_sales import OMS_BLOCKS, block_for, blocks_of, report_blocks, units_by_channel
from .erp_cancel import FROM as ERP_FROM, NOT_ERP, erp_rows, fill_cancels
from .returns import fill_returns, otp_rows
from .workbook import SaleWorkbook
from ..core import clients

BOOK_NAME = "SALE REPORT.xlsx"
REPORT_ORDER = ["AZ/FX/FBA", "COCOBLU", "MEESHO", "AJIO B2C", "FLIPKART", "FBF", "MYNTRA", "SJIT", "NYKAA"]
TODAY_ORDER = [b for b in REPORT_ORDER if b != "SJIT"]  # the SJIT report has no data for today
SHORT = {"AZ/FX/FBA": "Amazon", "COCOBLU": "Cocoblu", "AJIO B2C": "Ajio", "FBF": "FBF", "SJIT": "SJIT",
         "LIMEROAD": "LimeRoad"}
log = logging.getLogger("bindal.sale")


def in_order(blocks, order=REPORT_ORDER) -> list[str]:
    """The report's order; a Myntra account's own block right after MYNTRA, other new ones at the end."""
    new = [b for b in dict.fromkeys(blocks) if b not in REPORT_ORDER]
    at = order.index("MYNTRA") + 1
    return [*order[:at], *(b for b in new if b.startswith("MYNTRA ")), *order[at:], *(b for b in new if not b.startswith("MYNTRA "))]


def report_days(args) -> list[date]:
    today = date.today()
    if args.from_date:
        start = datetime.strptime(args.from_date, "%Y-%m-%d").date()
        end = datetime.strptime(args.to_date, "%Y-%m-%d").date() if args.to_date else today - timedelta(days=1)
    else:
        end = today - timedelta(days=1)
        # 0 (the default since 14 Nov 2026, owner): every day from the 1st of yesterday's month, so a
        # day left blank or wiped is written again by the next run
        start = end.replace(day=1) if args.days <= 0 else end - timedelta(days=args.days - 1)
    return [start + timedelta(days=i) for i in range((end - start).days + 1)]


# ------------------------------------------------------------------ sources

def oms_source(days):
    """(gross units per (day, block), unmapped channel units, every configured report block) from OMSGuru."""
    client = clients.omsguru()
    units, _, names = units_by_channel(client, days)
    gross, unmapped = blocks_of(units, names)
    blocks = report_blocks(names)
    shadow = rust_shadow.rec()
    if shadow.on and shadow.bot == "sale":           # the Rust shadow (rust/docs/shadows.md)
        shadow.put("oms", {"days": days, "units": [[d, c, q] for (d, c), q in units.items()],
                           "names": rust_shadow.pairs(names), "gross": sorted([d, b, q] for (d, b), q in gross.items()),
                           "unmapped": rust_shadow.pairs(unmapped), "blocks": blocks})
    return gross, unmapped, blocks


def fbf_source(days):
    from ..portals.flipkart import DEFAULT_FBF_LOCATIONS
    fk = clients.flipkart()
    locations = csv_list("FBF_LOCATIONS") or DEFAULT_FBF_LOCATIONS
    return fk.fbf_units(days, locations)


def slikk_source(days):
    """Slikk units by order date (portals/slikk.py): the saved token, else a login by SMS code read from the
    Phone OTP sheet."""
    from ..portals import slikk
    return slikk.units_by_day(days)


def sjit_source(days: list[date], notes: list[str], alerts: list[str], ask: bool = True):
    """Myntra SJIT: the Seller_Orders_Report fetched from the partner portal with the saved
    session (MYNTRA_SESSION_JSON), plus any report dropped by hand into the SJIT Drive folder.
    The portal report wins for the lines it holds; every day it was requested for counts as
    covered. Session trouble goes into `alerts` (sent on Telegram as its own message).
    ask=False: no report is asked for, the one the 9 AM reports batch asks for is waited for; days it does not
    hold are left uncovered (named)."""
    from ..portals import myntra as mp
    from . import sjit
    files: list[tuple[str, bytes]] = []
    fetched: set[date] = set()
    portal = myntra_portal(alerts)
    if portal and days[-1] < date.today():
        try:
            extra_from = days[-1] - timedelta(days=num("SJIT_FETCH_DAYS", 30) - 1)
            files, fetched = portal.reports(days, extra_from, wait_minutes=num("SJIT_WAIT_MINUTES", 20), ask=ask)
            for name, data in files:
                (output_dir("sale") / name).write_bytes(data)
            mp.save_to_worker(env, portal.cookies())
        except mp.SessionExpired as exc:
            alerts.append(f"Myntra portal session expired ({exc})")
        except Exception as exc:  # noqa: BLE001 - the dropped reports still count
            log.warning("SJIT portal fetch failed: %s", exc)
            notes.append(f"SJIT portal fetch failed ({str(exc)[:80]})")

    folder = env("SJIT_DRIVE_FOLDER_ID")
    try:
        if folder:
            files += sjit.files_from_drive(folder)
        else:
            local = Path(env("SJIT_LOCAL_DIR") or ROOT / "sjit")
            files += [(p.name, p.read_bytes()) for p in sorted(local.glob("*"), key=lambda p: p.stat().st_mtime,
                                                               reverse=True)
                      if p.suffix.lower() in (".csv", ".zip")] if local.is_dir() else []
    except Exception as exc:  # noqa: BLE001
        if not files:
            raise
        log.warning("SJIT drop folder not read: %s", exc)
    if not files:
        raise RuntimeError("no SJIT report file found")
    gross, cancel, covered = sjit.parse(files)
    record_sjit(rust_shadow.rec(), files, (gross, cancel, covered))
    return gross, cancel, covered | fetched


def myntra_portal(alerts: list[str]):
    """The partner portal client with the saved session, checked; None (with the reason in
    `alerts` when it is session trouble) when there is no working session."""
    from ..portals import myntra as mp
    text = mp.session_text(env, ROOT / "myntra_session.json")
    if not text:
        log.info("No Myntra session saved: SJIT only from dropped reports")
        return None
    try:
        session = mp.parse_session(text)
        portal = mp.MyntraPortal(session)
        portal.check()
    except mp.SessionExpired as exc:
        alerts.append(f"Myntra portal session expired ({exc})")
        return None
    warning = mp.expiry_warning(session, num("MYNTRA_SESSION_WARN_DAYS", 3),
                                life_days=num("MYNTRA_SESSION_LIFE_DAYS", 15))
    if warning:
        alerts.append(warning)
    return portal


def run_sjit_request(args) -> int:
    """By hand only (the 7 AM run was dropped on 16 Nov 2026: the 9 AM reports batch asks for
    the 30-day order report the sale reads): ask the partner portal for the Seller_Orders_Report of
    the coming sale run's days, so it is ready by then. Reports already there are not asked for again.
    Telegram only hears about session trouble."""
    from ..portals import myntra as mp
    days = report_days(args)
    alerts: list[str] = []
    portal = myntra_portal(alerts)
    if portal:
        try:
            job = portal.request(days)
            log.info("SJIT report %s for %s..%s", f"job {job.get('id')} requested" if job else "already on the portal",
                     days[0], days[-1])
        except mp.SessionExpired:
            raise
        except Exception as exc:  # noqa: BLE001 - only a head start: the sale run asks for it itself
            log.warning("SJIT report not asked for ahead (%s): the sale run asks for it itself", exc)
        mp.save_to_worker(env, portal.cookies())
    keep_other_accounts_alive(alerts)
    if alerts:
        print(session_alert(alerts)) if args.no_telegram else telegram.send(session_alert(alerts))
    return 0


def session_alert(alerts: list[str]) -> str:
    return "\n".join([
        "🔐 <b>Myntra partner portal session</b>",
        *(f"• {telegram.esc(a)}" for a in alerts),
        "",
        "Renew it: log in on the Myntra partner portal with that account, copy the <code>cookie:</code> "
        "request header (DevTools > Network > a partnersapi request), then run "
        "<code>python scripts/myntra/myntra_session.py ACCOUNT</code> (MAIN / DBCC / FMCC).",
    ])


def keep_other_accounts_alive(alerts: list[str]) -> None:
    """Use the saved DBCC / FMCC sessions once (only the monthly return analysis needs them) and
    save the cookies the portal renews: a session left unused runs out within a day."""
    from ..portals import myntra as mp
    for account in (a for a in mp.ACCOUNTS if a != "MAIN"):
        text = mp.from_worker(env, account)
        if not text:
            continue
        try:
            portal = mp.MyntraPortal(mp.parse_session(text))
            portal.check()
            mp.save_to_worker(env, portal.cookies(), account)
            log.info("Myntra %s session renewed", account)
        except mp.SessionExpired as exc:
            alerts.append(f"Myntra {account} session expired ({exc})")
        except Exception as exc:  # noqa: BLE001 - never stops the sale report
            log.warning("Myntra %s session not checked: %s", account, exc)


# ------------------------------------------------------------------ telegram

def _notes(notes: list[str]) -> list[str]:
    return ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)] if notes else []


def _sale_table(rows: list[tuple[str, int | None, int | None]], partial: dict[str, list[date]] | None = None) -> str:
    """Channel | Gross | Cancel, 23 characters wide (fits a phone). None is not known: "-" and out of the Total, named
    under the table; partial: channel -> the days a month-to-date figure leaves out (marked *, named)."""
    partial = {k: v for k, v in (partial or {}).items() if v}
    cell = lambda v: "-" if v is None else str(v)  # noqa: E731 - a known 0 is 0
    lines = [f"{'Channel':<11}{'Gross':>6}{'Cncl':>6}"]
    lines += [f"{name[:11]:<11}{cell(g) + ('*' if name in partial else ''):>6}{cell(c):>6}" for name, g, c in rows]
    unknown = [name for name, g, _ in rows if g is None]
    lines.append(f"{'Total*' if unknown or partial else 'Total':<11}{sum(g for _, g, _ in rows if g is not None):>6}")
    out = "<pre>" + telegram.esc("\n".join(lines)) + "</pre>"
    if unknown:
        out += "\n" + telegram.esc(f"* without {', '.join(unknown)} (not known)")
    if partial:
        out += "\n" + telegram.esc("* not known, left out: " + "; ".join(
            f"{name} {', '.join(f'{d:%d %b}' for d in days)}" for name, days in partial.items()))
    return out


def telegram_report(book: SaleWorkbook, day: date, notes: list[str]) -> str:
    layout = book.layout(book.month_sheet(day.year, day.month))[0]
    order = [b for b in in_order(b for b in layout if b not in {"TOTAL", "SNAPDEAL"}) if b in layout]   # the sheet's blocks
    rows = [(SHORT.get(b, b.title()), book.read(day, b, "GROSS"), book.read(day, b, "CANCEL")) for b in order]
    month = {b: book.month_sum(day, b, "GROSS") for b in order}
    mrows = [(SHORT.get(b, b.title()), month[b][0], None) for b in order]
    partial = {SHORT.get(b, b.title()): month[b][1] for b in order}
    return "\n".join([
        f"📈 <b>Daily Sale · {day:%d %b %Y}</b>",
        "",
        f"<b>📅 {day:%d %b}</b>",
        _sale_table(rows),
        "",
        f"<b>🗓 {day:%B} 1-{day.day}</b>",
        _sale_table(mrows, partial),
        *_notes(notes),
    ])


def today_report(counts: dict[str, int | None], cancels: dict[str, int | None], notes: list[str]) -> str:
    rows = [(SHORT.get(b, b.title()), counts[b], cancels.get(b)) for b in in_order(counts, TODAY_ORDER) if b in counts]
    return "\n".join([
        f"📊 <b>Today's Sale · {datetime.now():%d %b, %I:%M %p}</b>",
        "<i>so far today, by order time</i>",
        "",
        _sale_table(rows),
        *_notes(notes),
    ])


def dashboard_data(book: SaleWorkbook, day: date, notes: list[str]) -> dict:
    """Day-wise GROSS / Cancel per channel for the report day's month and the month before; None (null): not known."""
    first = day.replace(day=1)
    prev = (first - timedelta(days=1)).replace(day=1)
    days = []
    sheets = dict(book._month_sheets())
    orders = {key: [b for b in in_order(lay) if b in lay]
              for key, ws in sheets.items() if key in {(prev.year, prev.month), (day.year, day.month)}
              for lay in [[b for b in book.layout(ws)[0] if b not in {"TOTAL", "SNAPDEAL"}]]}
    channels = in_order(b for order in orders.values() for b in order)
    for d in (prev + timedelta(days=i) for i in range((day - prev).days + 1)):
        order = orders.get((d.year, d.month))
        if not order:
            continue
        try:
            gross = {SHORT.get(b, b.title()): book.read(d, b, "GROSS") for b in order}
            cancel = {SHORT.get(b, b.title()): book.read(d, b, "CANCEL") for b in order}
        except Exception:   # noqa: BLE001 - a month without a sheet is just left out
            continue
        days.append({"date": d, "gross": gross, "cancel": cancel})
    return {"day": day, "channels": [SHORT.get(b, b.title()) for b in channels], "days": days, "notes": notes}


def myntra_live(client, today: date, units: Counter, cancel: Counter, names: dict[str, str],
                notes: list[str]) -> tuple[Counter, Counter]:
    """MYNTRA so far today per block (a new account has its own): (GROSS, Cancel). The Seller API is the main source (owner, 23 Nov 2026): its open lines
    created today, live, per account, plus OMSGuru's cancelled units (the API holds no cancelled order; GROSS keeps
    cancellations, as always). An account whose API call fails, and a Myntra channel with no account in the API,
    count OMSGuru's GROSS (named). The API and OMSGuru agreed line for line on 23 Nov (open = GROSS - cancelled)."""
    from ..portals.myntra_api import MyntraApi, channels
    account_of = {cid: acc for acc, cid in channels().items()}
    gross: Counter = Counter()
    canc: Counter = Counter()
    for (day, chid), qty in units.items():
        if day != today or "myntra" not in names.get(chid, "").casefold():
            continue
        cancelled = cancel[(day, chid)]
        block = block_for(names[chid])
        canc[block] += cancelled
        acc = account_of.get(chid)
        if not acc:
            gross[block] += qty
            notes.append(f"Myntra {names.get(chid, chid)}: OMSGuru (no Seller API account)")
            continue
        try:
            lines = MyntraApi.for_account(acc, client).open_lines(today, today + timedelta(days=1))
            open_units = sum(int(x["quantity"] or 1) for x in lines if x["createdOn"] and x["createdOn"].date() == today)
        except Exception as exc:  # noqa: BLE001 - the backup still counts
            log.warning("Myntra %s Seller API failed, OMSGuru used: %s", acc, exc)
            gross[block] += qty
            notes.append(f"Myntra {acc}: Seller API failed, OMSGuru used ({str(exc)[:60]})")
            continue
        if open_units != qty - cancelled:
            notes.append(f"Myntra {acc}: Seller API {open_units} open, OMSGuru {qty - cancelled} (live orders since)")
        gross[block] += open_units + cancelled
    return gross, canc


def run_today(args) -> int:
    """Today so far, channel-wise, Telegram only - the workbook is not touched."""
    from edots.portals.omsguru_orders import units_by_channel
    today = date.today()
    notes: list[str] = []
    client = clients.omsguru()
    units, cancel, names = units_by_channel(client, [today])
    gross, unmapped = blocks_of(units, names)
    counts = {b: gross[(today, b)] for b in report_blocks(names)}
    cancels: dict[str, int] = {}
    try:
        live, live_cancel = myntra_live(client, today, units, cancel, names, notes)
        for block in [b for b in counts if b.startswith("MYNTRA")]:
            counts[block], cancels[block] = live[block], live_cancel[block]
    except Exception as exc:  # noqa: BLE001 - OMSGuru's MYNTRA stays
        log.warning("Myntra live count failed, OMSGuru kept: %s", exc)
        notes.append(f"Myntra live count failed, OMSGuru used ({str(exc)[:60]})")
    if unmapped:
        notes.append("unmapped OMS channels: " + ", ".join(f"{k} {v}" for k, v in unmapped.items()))
    try:
        fg, fc = fbf_source([today])
        counts["FBF"], cancels["FBF"] = (fg[today], fc[today]) if today in fg else (None, None)
        if today not in fg:
            notes.append("FBF not published by Flipkart yet for today (not in the total)")
    except Exception as exc:
        log.warning("FBF skipped: %s", exc)
        notes.append(f"FBF skipped ({str(exc)[:80]})")
        counts["FBF"], cancels["FBF"] = None, None          # not known: "-", out of the Total, never 0
    log.info("Today's GROSS: %s", counts)
    text = today_report(counts, cancels, notes)
    print(text) if args.no_telegram else telegram.send(text)
    order = [b for b in in_order(counts, TODAY_ORDER) if b in counts]
    dashboard.publish("sale_today", {"at": datetime.now(), "notes": notes,
                                     "gross": {SHORT.get(b, b.title()): counts.get(b) for b in order},   # None: not known
                                     "cancel": {SHORT.get(b, b.title()): cancels.get(b) for b in order}})
    return 0


def snapshot_month(value: str, default: date) -> tuple[int, int]:
    """'current' -> default's month, 'YYYY-MM' -> that month."""
    if value and value != "current":
        y, m = datetime.strptime(value, "%Y-%m").timetuple()[:2]
        return y, m
    return default.year, default.month


BOT_COPY = "SALE REPORT (last bot save).xlsx"


def _backup_folder(drive: DriveFile):
    from ..core.drive import DriveFolder
    parents = (drive.http.get(f"https://www.googleapis.com/drive/v3/files/{drive.file_id}", timeout=60,
                              params={"fields": "parents", "supportsAllDrives": "true"}).json().get("parents") or [])
    return DriveFolder(parents[0], drive.http).subfolder("BACKUP", create=True) if parents else None


def last_bot_copy(drive: DriveFile | None) -> Path | None:
    """The workbook as the bot last saved it (BACKUP/BOT_COPY). On 14 Nov 2026 a copy of the file
    from 7 Nov, open in Excel, was saved over the Drive file and wiped 7-11 Nov; cells blank now but
    filled in this copy are filled again. Never fails the run."""
    if not drive:
        return None
    try:
        folder = _backup_folder(drive)
        return folder.download(BOT_COPY, Path(tempfile.mkdtemp(prefix="sale_copy_")) / BOT_COPY) if folder else None
    except Exception as exc:  # noqa: BLE001
        log.warning("Bot copy of the sale report not read: %s", exc)
        return None


def keep_bot_copy(drive: DriveFile, path: Path) -> None:
    try:
        folder = _backup_folder(drive)
        if folder:
            tmp = Path(tempfile.mkdtemp(prefix="sale_keep_")) / BOT_COPY
            tmp.write_bytes(path.read_bytes())
            folder.put(tmp, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    except Exception as exc:  # noqa: BLE001
        log.warning("Bot copy of the sale report not kept: %s", exc)


def open_book(args) -> tuple[DriveFile | None, Path]:
    """The one workbook: the Drive file (worked on in a temp folder) or, with --no-drive, SALE_XLSX_PATH."""
    if env("SALE_DRIVE_FILE_ID") and not args.no_drive:
        drive = DriveFile(env("SALE_DRIVE_FILE_ID"))
        return drive, drive.download(Path(tempfile.mkdtemp(prefix="sale_")) / BOOK_NAME, need_edit=True)
    if not env("SALE_XLSX_PATH"):
        raise RuntimeError("Set SALE_DRIVE_FILE_ID, or SALE_XLSX_PATH for a --no-drive run")
    path = Path(env("SALE_XLSX_PATH"))
    if not path.exists():
        raise RuntimeError(f"Workbook not found: {path}")
    return None, path


def run_snapshot(args) -> int:
    """Picture of a whole month sheet, sent to Telegram - the workbook is not changed."""
    from ..core.snapshot import sheet_png
    year, month = snapshot_month(args.snapshot, date.today() - timedelta(days=1))
    _, path = open_book(args)
    sheets = dict(SaleWorkbook(path)._month_sheets())
    ws = sheets.get((year, month))
    if ws is None:
        raise RuntimeError(f"No sheet for {month:02d}-{year} in {BOOK_NAME}")
    png = sheet_png(path, ws.title, output_dir("sale"))
    log.info("Sheet picture: %s", png)
    if not args.no_telegram:
        caption = f"<b>📊 Sale Report · {telegram.esc(ws.title)}</b>"
        telegram.send_file(png, caption)
    return 0


# ------------------------------------------------------------------ Rust shadow (rust/docs/shadows.md)

def cancel_row(r: dict) -> dict:
    """An ERP row as fill_cancels reads it."""
    voucher = r.get("Voucher Date")
    return {"stock": str(r.get("Stock Type") or ""), "remarks": str(r.get("Trans. Remarks") or ""),
            "remarks_shown": f"{r.get('Trans. Remarks')}", "voucher_no": f"{r.get('Voucher No.')}",
            "voucher_day": voucher.date() if hasattr(voucher, "date") else None,
            "portal": str(r.get("Order Portal Name") or ""), "firm": str(r.get("Order Firm Name") or ""),
            "qty": r.get("Qty (Pcs.)")}


def record_report(shadow, book: SaleWorkbook, day: date, notes: list[str], text: str) -> None:
    """The report month's GROSS / CANCEL cells as saved, the sheet's blocks, the notes and the Telegram text."""
    if not shadow.on:
        return
    try:
        ws = book.month_sheet(day.year, day.month)
        layout, rows, _ = book.layout(ws)
        shadow.put("report", {"day": day, "blocks": list(layout), "notes": notes, "text": text,
                              "cells": [[b, {m: [[d, ws.cell(r, ms[m]).value] for d, r in sorted(rows.items())]
                                             for m in ("GROSS", "CANCEL") if m in ms}] for b, ms in layout.items()]})
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Sale shadow: report not recorded: %s", exc)
    shadow.save()


def snap(book: SaleWorkbook, days) -> list:
    """The GROSS / RETURN / CANCEL cells of the days as they are now, block by block in sheet order; [day, None] for a
    day its sheet has no row (or no sheet) for."""
    sheets = dict(book._month_sheets())
    out = []
    for d in days:
        ws = sheets.get((d.year, d.month))
        layout, rows, _ = book.layout(ws) if ws is not None else ({}, {}, None)
        if d not in rows:
            out.append([d, None])
            continue
        out.append([d, [[b, {m: ws.cell(rows[d], c).value for m, c in ms.items() if m in ("GROSS", "RETURN", "CANCEL")}]
                        for b, ms in layout.items()]])
    return out


def record_sjit(shadow, files: list[tuple[str, bytes]], result) -> None:
    """The SJIT report lines (only the columns sjit.parse and data_stamp read) and what parse made of them."""
    if not (shadow.on and shadow.bot == "sale"):
        return
    import csv
    import io
    from ..portals.myntra import STAMP_COLUMNS
    from .sjit import _csv_texts
    cols = sorted({*STAMP_COLUMNS, "po_type", "order line id", "order status"})
    try:
        texts = [[{c: row.get(c) for c in cols}
                  for raw in csv.DictReader(io.StringIO(t))
                  for row in [{(k or "").strip().casefold(): v for k, v in raw.items()}]]
                 for name, data in files for t in _csv_texts(name, data)]
        gross, cancel, covered = result
        shadow.put("sjit", {"today": date.today(), "texts": texts, "gross": sorted([d, n] for d, n in gross.items()),
                            "cancel": sorted([d, n] for d, n in cancel.items()), "covered": sorted(covered)})
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Sale shadow: SJIT not recorded: %s", exc)


# ------------------------------------------------------------------ main

def run(args) -> int:
    if args.snapshot:
        return run_snapshot(args)
    if args.today:
        return run_today(args)
    if args.sjit_request:
        return run_sjit_request(args)
    shadow = rust_shadow.start("sale")            # Rust shadow of the rules (rust/docs/shadows.md)
    days = report_days(args)
    log.info("Report days: %s", ", ".join(f"{d}" for d in days))
    drive, path = open_book(args)
    book = SaleWorkbook(path)
    notes: list[str] = []
    failed: set[str] = set()                       # blocks whose source failed: no 0 for them
    copy = last_bot_copy(drive)
    if copy:
        restored = book.refill_from(SaleWorkbook(copy), date.today() - timedelta(days=1))
        if restored:
            notes.append(f"{len(restored)} cells were blank but filled in the bot's last save (an older copy of the "
                         f"file was saved over it): filled again ({', '.join(restored[:6])}"
                         + (" ..." if len(restored) > 6 else "") + ")")

    # OMSGuru: required - without it there is no report
    gross, unmapped, blocks = oms_source(days)
    if not sum(gross.values()):
        raise RuntimeError(f"OMSGuru returned no orders for {days[0]} - {days[-1]}; workbook left unchanged")
    for year, month in sorted({(d.year, d.month) for d in days}):
        book.ensure_blocks(book.month_sheet(year, month), [b for b in blocks if b not in OMS_BLOCKS])
    written = []
    for d in days:
        values = {block: gross[(d, block)] for block in blocks}
        if not book.has_block(d, "COCOBLU"):        # sheets from before Oct 2026: Cocoblu sat inside Amazon
            values["AZ/FX/FBA"] += values.pop("COCOBLU", 0)
        for block, value in values.items():
            book.write(d, block, "GROSS", value)
        written.append([d, rust_shadow.pairs(values)])
    shadow.put("oms_written", {"cocoblu": [d for d in days if book.has_block(d, "COCOBLU")], "written": written})
    log.info("OMS GROSS written: %s", {f"{d}": {b: gross[(d, b)] for b in blocks} for d in days})
    if unmapped:
        notes.append("unmapped OMS channels: " + ", ".join(f"{k} {v}" for k, v in unmapped.items()))

    # Flipkart FBF: optional; a day Flipkart has not published yet stays blank and is named
    fbf_late: list[date] = []
    try:
        fg, fc = fbf_source(days)
        fbf_late = [d for d in days if d not in fg]
        for d in fbf_late:
            book.clear_zero(d, "FBF", ("GROSS", "CANCEL"))      # a 0 an earlier run wrote for it is not a sale of 0
        if fbf_late:
            notes.append("FBF not published by Flipkart yet for " + ", ".join(f"{d:%d %b}" for d in fbf_late)
                         + " (left blank, not in the totals; the next run fills it)")
        for d in (d for d in days if d in fg):
            book.write(d, "FBF", "GROSS", fg[d])
            book.write(d, "FBF", "CANCEL", fc[d])
    except Exception as exc:
        log.warning("FBF skipped: %s", exc)
        notes.append(f"FBF skipped ({str(exc)[:80]})")
        failed.add("FBF")

    # Slikk: optional (owner, 5 Dec 2026): a failed login or no OTP skips it, named; the report still goes out
    try:
        su = slikk_source(days)
        for ws in {book.month_sheet(d.year, d.month) for d in days
                   if su[d] or book.has_block(d, "SLIKK")}:   # an old month without Slikk sales keeps its layout
            book.ensure_blocks(ws, ["SLIKK"])
        for d in days:
            if book.has_block(d, "SLIKK"):
                book.write(d, "SLIKK", "GROSS", su[d])
    except Exception as exc:
        log.warning("Slikk skipped: %s", exc)
        notes.append(f"Slikk skipped, its cells left blank ({str(exc)[:100]})")
        failed.add("SLIKK")

    # Myntra SJIT: optional, its cells stay blank and the day is named when the report is missing
    alerts: list[str] = []
    try:
        # the daily run never asks Myntra: the 9 AM reports batch made the 30-day orders report (owner, 14 Dec
        # 2026); a run by hand for older days (--from) asks for what no report covers
        sg, sc, covered = sjit_source(days, notes, alerts, ask=bool(args.from_date))
    except Exception as exc:
        sg, sc, covered = Counter(), Counter(), set()
        log.warning("SJIT report not available: %s", exc)
    keep_other_accounts_alive(alerts)
    missing = [d for d in days if d not in covered]
    shadow.put("sjit_run", {"covered": sorted(covered), "missing": missing})
    for d in days:
        if d in covered:
            book.write(d, "SJIT", "GROSS", sg[d])
            book.write(d, "SJIT", "CANCEL", sc[d])
    if alerts:
        notes += alerts
        print(session_alert(alerts)) if args.no_telegram else telegram.send(session_alert(alerts))
    if missing:
        notes.append("SJIT report not ready for " + ", ".join(f"{d:%d %b}" for d in missing) + " (left blank, not in the totals)")

    # RETURN: optional, from the team's Daily OTP sheet into blank RETURN cells only
    returns_read, pending = True, set()
    try:
        rows = otp_rows()
        before = snap(book, days) if shadow.on else None
        got = fill_returns(book, days, rows=rows, pending=pending)
        notes += got
        shadow.put("returns", {"days": days, "rows": [[str(v) for v in r[:5]] for r in rows], "before": before,
                               "after": snap(book, days) if shadow.on else None, "notes": got,
                               "pending": sorted([d, b] for d, b in pending)})
    except Exception as exc:
        returns_read = False
        log.warning("RETURN not filled: %s", exc)
        notes.append(f"RETURN not filled from the Daily OTP sheet ({type(exc).__name__} {str(exc)[:80]})")

    # CANCEL: the ERP's cancelled pieces, by the date in Trans. Remarks (owner, 9 Dec 2026), into the OMSGuru
    # blocks; the month before too (when its sheet exists), so a cancel booked days later lands on its own day
    cancels_read = True
    first = days[0].replace(day=1)
    prev = (first - timedelta(days=1)).replace(day=1)
    cancel_days = sorted(set(days) | ({prev + timedelta(days=i) for i in range((first - prev).days)}
                                      if book.has_month(prev.year, prev.month) else set()))
    try:
        rows = erp_rows() if any(d >= ERP_FROM for d in cancel_days) else []
        before = snap(book, cancel_days) if shadow.on else None
        got = fill_cancels(book, cancel_days, rows)
        notes += got
        if shadow.on:
            shadow.put("cancels", {"days": cancel_days, "before": before, "after": snap(book, cancel_days), "notes": got,
                                   "rows": [cancel_row(r) for r in rows if str(r.get("Stock Type") or "").strip()]})
    except Exception as exc:
        cancels_read = False
        log.warning("CANCEL not filled from the ERP: %s", exc)
        notes.append(f"CANCEL not filled from the ERP, left blank ({type(exc).__name__} {str(exc)[:80]})")

    # ZERO FILL: a cell still blank for a report day had no data that day -> 0, unless its source failed
    def keep_blank(d: date, block: str, metric: str) -> bool:
        if metric == "RETURN":
            return not returns_read or (d, block) in pending
        if metric == "CANCEL" and block not in NOT_ERP:
            return not cancels_read
        return block in failed or (block == "SJIT" and d not in covered) or (block == "FBF" and d in fbf_late)
    before = snap(book, days) if shadow.on else None
    zeros = book.zero_fill(days, keep_blank)
    log.info("Blank cells of the report days filled with 0: %d", zeros)
    shadow.put("zero", {"days": days, "before": before, "after": snap(book, days) if shadow.on else None, "zeros": zeros,
                        "failed": sorted(failed), "covered": sorted(covered), "returns_read": returns_read,
                        "pending": sorted([d, b] for d, b in pending), "cancels_read": cancels_read})

    for ws in {book.month_sheet(d.year, d.month) for d in days}:
        book.repair_formulas(ws)
    replace_atomically(book.save, path)
    if drive:
        drive.upload(path)
        keep_bot_copy(drive, path)
    log.info("Sale report saved (%s)", "Drive" if drive else path)

    saved = SaleWorkbook(path)
    text = telegram_report(saved, days[-1], notes)
    record_report(shadow, saved, days[-1], notes, text)
    print(text) if args.no_telegram else telegram.send(text)
    dashboard.publish("sale", dashboard_data(saved, days[-1], notes))
    for n in notes:
        log.warning(n)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py sale", description="Daily sale report")
    p.add_argument("--days", type=int, default=num("SALE_REPORT_DAYS", 0),
                   help="report days ending yesterday (default 0 = from the 1st of the month)")
    p.add_argument("--from", dest="from_date", help="first day to refresh, YYYY-MM-DD (back-fill)")
    p.add_argument("--to", dest="to_date", help="last day to refresh, YYYY-MM-DD (default yesterday)")
    p.add_argument("--today", action="store_true",
                   help="today so far, channel-wise, Telegram only (workbook not touched)")
    p.add_argument("--sjit-request", action="store_true",
                   help="only ask the Myntra partner portal for the SJIT report of the report days")
    p.add_argument("--snapshot", nargs="?", const="current", metavar="YYYY-MM",
                   help="send a picture of a month sheet to Telegram (default: yesterday's month)")
    p.add_argument("--no-drive", action="store_true", help="use SALE_XLSX_PATH instead of the Drive file")
    p.add_argument("--no-telegram", action="store_true", help="do not send the Telegram message")
    return run_bot("Daily Sale report", p, run, argv, key="sale")
