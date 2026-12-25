"""Daily Myntra VMS report: OMSGuru (SLA-date orders) -> VMS packing scans -> month sheet -> Telegram.

For each SLA date:
  ORDER COUNT = Myntra orders of that channel whose SLA date is that day and that have an AWB
  VMS COUNT   = those orders whose Myntra AWB has a scan in VMS
"""
from __future__ import annotations

import argparse
import logging
import re
import tempfile
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import env, num, output_dir
from ..core.drive import DriveFile
from ..core.files import replace_atomically
from .myntra import MYNTRA_AWB, list_rows, myntra_awbs
from .vms import VmsClient
from .workbook import VmsWorkbook, erp_sheet_name, sheet_month
from ..core import clients

BOOK_NAME = "MYNTRA ORDER ID WISE VMS.xlsx"
log = logging.getLogger("bindal.vms")


def channels(client) -> dict[str, str]:
    """OMSGuru channel id -> report code: MYNTRA_CHANNELS, and every other active Myntra channel of OMSGuru with a login
    of its own (a new account, owner 3 Dec 2026) under its name there: MYNTRA EXIM -> EXIM. One with the login of a
    channel already here (Myntra PPMP, MAIN's) is no new account."""
    pairs = [p.split(":") for p in env("MYNTRA_CHANNELS", "45111:TLPL,47460:MMRJ,49234:BOAT,64106:EXIM").split(",") if ":" in p]
    out = {k.strip(): v.strip() for k, v in pairs}
    try:
        listed = client.channels()
    except Exception as exc:  # noqa: BLE001 - the known accounts still count; a new one's parcels show as OTHER
        log.warning("OMSGuru channel list not read, only MYNTRA_CHANNELS used: %s", exc)
        return out
    logins = {c["account"].casefold() for c in listed if c["id"] in out and c["account"]}
    for c in listed:
        name = c["channel"].upper()
        if "MYNTRA" not in name or c["id"] in out or c["account"].casefold() in logins:
            continue
        code = next(iter(re.findall(r"[A-Z0-9]+", name.replace("MYNTRA", " "))), "")[:5]
        out[c["id"]] = code if code and code not in (*out.values(), "OTHER", "TOTAL") else c["id"]
        log.info("New Myntra account in OMSGuru: channel %s = %s", c["id"], out[c["id"]])
    return out


def report_dates(args) -> list[date]:
    today = date.today()
    if args.from_date:
        start = datetime.strptime(args.from_date, "%Y-%m-%d").date()
        end = datetime.strptime(args.to_date, "%Y-%m-%d").date() if args.to_date else today
    else:
        start, end = today - timedelta(days=args.days), today
    return [start + timedelta(days=i) for i in range((end - start).days + 1)]


# ------------------------------------------------------------------ data

def collect(dates: list[date], awb_cache: dict[str, str], chans: dict[str, str]):
    """Per-order frame for the report dates, plus new order -> Myntra AWB pairs and warnings."""
    if not chans:
        raise RuntimeError("MYNTRA_CHANNELS has no channel id:code pairs")
    lookback = num("SLA_LOOKBACK_DAYS", 10)
    client = clients.omsguru()
    start = datetime.combine(min(dates) - timedelta(days=lookback), datetime.min.time())
    end = datetime.combine(max(dates) + timedelta(days=1), datetime.min.time())
    log.info("Listing Myntra orders with order date %s -> %s", start.date(), end.date())
    rows = list_rows(client, start, end, list(chans))

    df = rows.filter(pl.col("SLA Date").is_in(dates) & pl.col("Channel Id").is_in(list(chans)) & (pl.col("AWB") != ""))
    df = df.with_columns(Code=pl.col("Channel Id").replace_strict(chans, default=None))
    log.info("%d orders with an AWB on the report SLA dates", df.height)

    # Shadowfax / Delhivery orders: the Myntra AWB is only on the shipping label
    awb_of = dict(zip(df["Order Id"].to_list(), df["AWB"].to_list()))
    todo = [o for o, a in awb_of.items() if not MYNTRA_AWB.match(a) and o not in awb_cache]
    found, errors = myntra_awbs(client, todo) if todo else ({}, [])
    new_pairs = [(oid, awb_of[oid], awb) for oid, awb in found.items()]
    mapped = {**awb_cache, **found}
    df = df.with_columns(pl.Series("Myntra AWB", [mapped.get(o, a) for o, a in zip(df["Order Id"], df["AWB"])], dtype=pl.Utf8))

    vms = VmsClient(env("VMS_USERNAME"), env("VMS_PASSWORD"))
    if not vms.username or not vms.password:
        raise RuntimeError("VMS_USERNAME / VMS_PASSWORD not set")
    vms.login()
    scanned = vms.scanned_awbs(min(dates) - timedelta(days=lookback), date.today())
    df = df.with_columns((pl.col("Myntra AWB").is_in(list(scanned)) | pl.col("AWB").is_in(list(scanned))).alias("In VMS"))
    return df, new_pairs, errors


def day_counts(df: "pl.DataFrame", day: date, codes: list[str]) -> dict[str, tuple[int, int]]:
    part = df.filter(pl.col("SLA Date") == day)
    return {c: (part.filter(pl.col("Code") == c).height, part.filter((pl.col("Code") == c) & pl.col("In VMS")).height)
            for c in codes}


# ------------------------------------------------------------------ telegram

def _table(counts: dict[str, tuple[int, int]]) -> str:
    """Code | Orders | VMS | %, 24 characters wide (fits a phone)."""
    lines = [f"{'Code':<5} {'Order':>5} {'VMS':>5} {'%':>6}"]
    to = tv = 0
    for c, (o, v) in counts.items():
        to, tv = to + o, tv + v
        lines.append(f"{c:<5} {o:>5} {v:>5} {(v / o * 100 if o else 0):>5.1f}%")
    lines.append(f"{'Total':<5} {to:>5} {tv:>5} {(tv / to * 100 if to else 0):>5.1f}%")
    return "<pre>" + telegram.esc("\n".join(lines)) + "</pre>"


def telegram_report(per_day: dict[date, dict], month: dict[str, tuple[int, int]], today: date) -> str:
    lines = [f"📹 <b>Myntra VMS · {today:%d %b %Y}</b>", "<i>orders with a packing video, by SLA date</i>"]
    for d, counts in per_day.items():
        lines += ["", f"<b>📅 SLA {d:%d %b}</b>", _table(counts)]
    lines += ["", f"<b>🗓 {today:%B} 1-{today.day}</b>", _table(month)]
    return "\n".join(lines)


def open_book(args) -> tuple[DriveFile | None, Path]:
    """The one workbook: the Drive file (worked on in a temp folder, uploaded in place, Drive keeps
    its version history) or, with --no-drive, the local file at VMS_XLSX_PATH."""
    if env("VMS_DRIVE_FILE_ID") and not args.no_drive:
        drive = DriveFile(env("VMS_DRIVE_FILE_ID"))
        return drive, drive.download(Path(tempfile.mkdtemp(prefix="vms_")) / BOOK_NAME, need_edit=True)
    if not env("VMS_XLSX_PATH"):
        raise RuntimeError("Set VMS_DRIVE_FILE_ID, or VMS_XLSX_PATH for a --no-drive run")
    path = Path(env("VMS_XLSX_PATH"))
    if not path.exists():
        raise RuntimeError(f"Workbook not found: {path}")
    return None, path


def run_snapshot(args) -> int:
    """Picture of a whole month sheet (with --erp-only the ERP VS VMS one), sent to Telegram -
    the workbook is not changed."""
    from ..core.snapshot import sheet_png
    if args.snapshot and args.snapshot != "current":
        year, month = datetime.strptime(args.snapshot, "%Y-%m").timetuple()[:2]
    else:
        year, month = date.today().year, date.today().month
    _, path = open_book(args)
    sheets = VmsWorkbook(path).wb.sheetnames
    if args.erp_only:
        title = erp_sheet_name(year, month) if erp_sheet_name(year, month) in sheets else None
    else:
        title = next((t for t in sheets if sheet_month(t) == (year, month)), None)
    if title is None:
        kind = "ERP VS VMS sheet" if args.erp_only else "sheet"
        raise RuntimeError(f"No {kind} for {month:02d}-{year} in {BOOK_NAME}")
    png = sheet_png(path, title, output_dir("vms"))
    log.info("Sheet picture: %s", png)
    if not args.no_telegram:
        icon = "🏭" if args.erp_only else "📊"
        telegram.send_file(png, f"<b>{icon} Myntra VMS · {telegram.esc(title)}</b>")
    return 0


# ------------------------------------------------------------------ main

def _erp_table(codes: list[str], counts: dict) -> str:
    lines = [f"{'Code':<5} {'Pack':>5} {'VMS':>5} {'%':>6}"]
    to = tv = 0
    for c in codes:
        o, v = counts.get(c, [0, 0])
        if c == "OTHER" and not o:
            continue
        to, tv = to + o, tv + v
        lines.append(f"{c:<5} {o:>5} {v:>5} {(v / o * 100 if o else 0):>5.1f}%")
    lines.append(f"{'Total':<5} {to:>5} {tv:>5} {(tv / to * 100 if to else 0):>5.1f}%")
    return "<pre>" + telegram.esc("\n".join(lines)) + "</pre>"


def erp_text(e: dict) -> str:
    """ERP vs VMS for Telegram: parcels packed yesterday and today, 24 characters wide, fits a phone."""
    out = ["🏭 <b>ERP vs VMS</b>", "<i>parcels packed in the ERP, with a VMS video</i>"]
    for r, label in zip(e["days"][-2:], ("Yesterday", "Today")):
        out += ["", f"<b>📅 {label} · {r['date']:%d %b}</b>", _erp_table(e["codes"], r["codes"])]
    notes = []
    if e["missing"]:
        notes.append(f"{len(e['missing'])} packed parcels have no VMS (sheet: ERP NO VMS)")
    if e["unknown_channel"]:
        notes.append(f"{e['unknown_channel']} parcels not found in OMSGuru (counted as OTHER)")
    if notes:
        out += ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    return "\n".join(out)


def run_erp(book, chans: dict[str, str], first: date | None = None) -> tuple[dict | None, str]:
    """ERP vs VMS for yesterday and today (from `first` on a back-fill); a failure is reported, it never stops the VMS report."""
    from . import erp_vms
    try:
        return erp_vms.run(book, date.today(), book.codes, chans, first), ""
    except Exception as exc:  # noqa: BLE001
        log.error("ERP vs VMS failed: %s", exc, exc_info=True)
        return None, str(exc)


def probe() -> int:
    """Temporary: what VMS itself holds for the days without a scan."""
    from collections import Counter

    from edots.core import http
    from .vms import BASE, VmsClient
    v = VmsClient(env("VMS_USERNAME"), env("VMS_PASSWORD"))
    v.login()
    for active in (True, False, None):
        for d in ("2026-12-18", "2026-12-19", "2026-12-21", "2026-12-23", "2026-12-24", "2026-12-25"):
            rows, page = [], 0
            while True:
                r = v.s.post(f"{BASE}/api/awb/scans", timeout=60, json={"page": page, "pageSize": 500, "active": active, "orgId": None, "sellerId": None,
                    "feedId": None, "fromDate": d, "fromTime": "00:00:00", "toDate": d, "toTime": "23:59:59", "awb": None, "scanType": None})
                got = http.json_of(r).get("list") or [] if http.ok(r) else []
                rows += got
                page += 1
                if not got or not http.json_of(r).get("hasNext"):
                    break
            kinds = Counter(str({k: x.get(k) for k in x if k in ("scanType", "active", "status", "feedName", "videoStatus")}) for x in rows)
            log.info("PROBE active=%s %s: HTTP %s, %d scans, %s", active, d, r.status_code, len(rows), dict(kinds.most_common(8)))
            if rows and active is True and d == "2026-12-18":
                log.info("PROBE keys: %s", {k: type(x).__name__ for k, x in rows[0].items()})
                log.info("PROBE times: %s", {k: str(x)[:25] for k, x in rows[0].items() if any(w in k.lower() for w in ("time", "date", "creat"))})
    return 0


def run(args) -> int:
    try:
        return probe()
    except Exception as exc:  # noqa: BLE001
        log.info("PROBE failed: %s", exc)
        return 0
    if args.snapshot:
        return run_snapshot(args)
    return _run(args)


def _run(args) -> int:
    dates = report_dates(args)
    drive, book_path = open_book(args)
    chans = channels(clients.omsguru())
    codes = list(dict.fromkeys(chans.values()))
    book = VmsWorkbook(book_path, codes)

    errors: list[str] = []
    missing = None
    per_day: dict = {}
    sla_error = ""
    gaps: list[date] = []
    if not args.erp_only and not args.only_no_vms:
        # blank days of this month and the last one (a missed run, a channel added mid-month) are counted again
        upto = dates[-1]
        first = (upto.replace(day=1) - timedelta(days=1)).replace(day=1)
        gaps = [d for d in book.blank_days(first, upto) if d not in dates]
        if gaps:
            log.info("Blank days counted again: %s", ", ".join(f"{d}" for d in gaps))
    if not args.erp_only:
        # ERP vs VMS needs no SLA date: this part failing must not stop it (it is reported at the end).
        try:
            df, new_pairs, errors = collect(sorted({*dates, *gaps}), book.awb_cache(), chans)
            if df.height == 0:
                # Never overwrite the sheet with zeros: no Myntra order at all means a listing problem.
                raise RuntimeError(f"No Myntra orders found for SLA {dates[0]} - {dates[-1]}; month sheet left unchanged")
        except Exception as exc:  # noqa: BLE001
            log.error("VMS report by SLA date failed: %s", exc, exc_info=True)
            sla_error = str(exc)
    sla_ok = not args.erp_only and not sla_error
    if sla_ok:
        per_day = {d: day_counts(df, d, codes) for d in dates}
        if not args.only_no_vms:
            for d, counts in per_day.items():
                book.write_day(d, counts)
                log.info("SLA %s: %s", d, counts)
            for d in gaps:   # blank cells only: what a day already has is kept
                book.write_day(d, day_counts(df, d, codes), only_blank=True)
                log.info("SLA %s (blank cells): %s", d, day_counts(df, d, codes))
        missing = df.filter(~pl.col("In VMS") & pl.col("SLA Date").is_in(dates)).sort(["SLA Date", "Code", "Myntra AWB"], maintain_order=True)
        book.write_no_vms(dates, list(missing.select("SLA Date", "Code", "Myntra AWB").iter_rows()))
        log.info("NO VMS: %d orders on %d SLA date(s)", missing.height, len(dates))
        book.save_awb_cache(new_pairs)

    erp, erp_error = (None, "") if args.no_erp else run_erp(book, chans, dates[0] if args.from_date else None)
    if args.erp_only and erp is None:
        raise RuntimeError(f"ERP vs VMS failed: {erp_error}")
    if sla_error and erp is None:   # nothing new to save or send
        raise RuntimeError(f"{sla_error}{f' | ERP vs VMS failed: {erp_error}' if erp_error else ''}")

    replace_atomically(book.save, book_path)
    if drive:
        drive.upload(book_path)
    log.info("Workbook saved: %s", book_path)

    errors_log = output_dir("vms") / "errors.log"
    errors_log.write_text("\n".join(errors), encoding="utf-8")   # emptied on a clean run
    if errors:
        log.warning("%d label warnings, see %s", len(errors), errors_log)

    parts = []
    if sla_error:
        parts.append(f"📹 <b>Myntra VMS by SLA date</b>\n\n⚠️ Not updated: <code>{telegram.esc(sla_error[:300])}</code>")
    if sla_ok:
        month = VmsWorkbook(book_path, codes).month_totals(dates[-1])
        text = telegram_report({d: per_day[d] for d in dates[-2:]}, month, dates[-1])
        if errors:
            text += ("\n\n⚠️ <b>Notes</b>\n"
                     f"• {len(errors)} shipping label(s) not readable: Myntra AWB unknown, counted as NO VMS")
        parts.append(text)
    if erp is not None:
        parts.append(erp_text(erp))
    elif erp_error:
        parts.append(f"🏭 <b>ERP vs VMS</b>\n\n⚠️ Not updated: <code>{telegram.esc(erp_error[:300])}</code>")
    for text in parts:
        print(text) if args.no_telegram else telegram.send(text)

    if sla_ok:
        saved, last = VmsWorkbook(book_path, codes), dates[-1]
        prev = (last.replace(day=1) - timedelta(days=1))
        dashboard.publish("vms", {
            "day": last, "codes": codes,
            "days": saved.month_days(prev.year, prev.month) + saved.month_days(last.year, last.month),
            "no_vms": [{"date": t, "code": c, "awb": a} for t, c, a in
                       zip(missing["SLA Date"], missing["Code"], missing["Myntra AWB"])][-400:],
            "label_errors": len(errors),
        })
    if erp is not None:
        dashboard.publish("vms_erp", {**erp, "missing": erp["missing"][-600:], "missing_count": len(erp["missing"])})
    if sla_error:   # ERP vs VMS went out; the run still counts as failed so the watcher sees it
        raise RuntimeError(sla_error)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py vms", description="Myntra VMS report")
    p.add_argument("--days", type=int, default=num("VMS_REPORT_DAYS", 1),
                   help="SLA dates to refresh: today plus this many previous days (default 1)")
    p.add_argument("--from", dest="from_date", help="first SLA date to refresh, YYYY-MM-DD (back-fill)")
    p.add_argument("--to", dest="to_date", help="last SLA date to refresh, YYYY-MM-DD (default today)")
    p.add_argument("--only-no-vms", action="store_true",
                   help="refresh only the NO VMS sheet, leave the month-sheet counts untouched (for back-fills)")
    p.add_argument("--snapshot", nargs="?", const="current", metavar="YYYY-MM",
                   help="send a picture of a month sheet to Telegram (default: this month; with --erp-only "
                        "the ERP VS VMS sheet)")
    p.add_argument("--erp-only", action="store_true",
                   help="only ERP vs VMS (parcels packed in the ERP yesterday and today vs VMS scans)")
    p.add_argument("--no-erp", action="store_true", help="skip the ERP vs VMS part")
    p.add_argument("--no-drive", action="store_true", help="use the local workbook instead of the Drive file")
    p.add_argument("--no-telegram", action="store_true", help="do not send the Telegram message")
    return run_bot("Myntra VMS report", p, run, argv, key="vms")
