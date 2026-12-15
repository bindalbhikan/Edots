"""Portal reports (the 2nd of every month): last month's order and payment reports of every portal,
1st to last day, into Drive AGENT WORK/PORTAL REPORTS/<PORTAL>/<YYYY>/<Mon-YY>/ as
"<PORTAL> [<ACCOUNT>] ORDER REPORT <MON-YY>" / "... PAYMENT REPORT <MON-YY>" (core/portal_reports.py).
The month's return reports follow on the 10th (and the fresh second try on the 15th) from the
return analysis, when the month's returns have come in.

  * Myntra MAIN / DBCC / FMCC: Seller_Orders_Report (report 4) for exactly the month (a job already
    on the portal for those dates is reused, else one is asked for: owner's rule, 1 Nov 2026), and
    the payments of the month (every payout and its line rows, myntra_spf/payments.py).
  * AJIO: the Dropship order report of the month, its RTV report (the returns), and the SRM statement
    of accounts (the AJIO ledger: G4 payments, IC reversals) of the month.
  * Flipkart: the report centre's "Orders" report (Fulfilment Reports) and "Settled Transactions"
    (Payment Reports) of the month.

A part that fails is named on Telegram and the others are saved; a run again replaces the files.
--fresh (the 15th, owner, 16 Nov 2026): last month again with reports made today, not the 2nd's
(Myntra / Flipkart jobs from before today are not reused); business reporting follows the run.

With RUST_SHADOW=1 the run records what its rules read and decided (output/shadow/portal-reports/bundle.json) for
the Rust shadow (rust/docs/shadows.md): the months and parts, the reports asked, each part's file and row count,
the names saved and the Telegram text. Downloads and Drive uploads are recorded, never redone.
"""
from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import polars as pl

from ..portals.myntra import ACCOUNTS as _MYNTRA_ACCOUNTS  # the one account list
import argparse
import calendar
import logging
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from datetime import date, timedelta
from pathlib import Path

from ..core import portal_reports as pr
from ..core import rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, num

log = logging.getLogger("bindal.portal_reports")

MYNTRA_ACCOUNTS = list(_MYNTRA_ACCOUNTS)
FRESH_FROM: date | None = None     # --fresh: only report jobs made from this day on are reused
_SHADOW_LOCK = threading.Lock()    # the parts record from their threads


def _note(section: str, key: str, value, append: bool = False) -> None:
    """Record `value` under section/key for the Rust shadow (one key per part, so the threads never share a list);
    never stops the run."""
    rec = rust_shadow.rec()
    if not rec.on:
        return
    try:
        with _SHADOW_LOCK:
            part = rec.data.setdefault(section, {})
            if append:
                part.setdefault(key, []).append(rust_shadow.encode(value))
            else:
                part[key] = rust_shadow.encode(value)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow bundle: %s not recorded (%s)", section, exc)


def _order_dates(path: Path) -> list | None:
    """What flipkart_orders_end reads, for the Rust shadow: the order_date texts once each, sorted; None when the
    file has no Orders sheet or no order_date column (an extra read, only when recording)."""
    if not rust_shadow.rec().on:
        return None
    try:
        from ..core.tables import read_excel_text
        o = read_excel_text(path, "Orders")
        if "order_date" not in o.columns:
            return None
        return sorted({v if v is None else str(v) for v in o["order_date"].to_list()},
                      key=lambda v: (v is None, v or ""))
    except Exception:  # noqa: BLE001 - no Orders sheet (flipkart_orders_end: None), or not recorded
        return None


def myntra_job(portal, report_id: int, first: date, last: date) -> dict:
    """A job of the report for exactly first..last: any one on the portal, or with --fresh only one
    made today (the return analysis's fresh 7 AM request on the 15th), else a new request."""
    from ..portals import myntra as mp
    if not FRESH_FROM:
        return portal.ensure(report_id, first, last)
    jobs = [j for j in portal.jobs(100) if (mp._ts(j.get("createdOn")) or date.min) >= FRESH_FROM]
    job = mp.exact_job(jobs, report_id, first, last)
    if job:
        log.info("Report %s %s..%s made today: job %s", report_id, first, last, job.get("id"))
        return job
    return portal.schedule(first, last, report_id)


def report_month(value: str, today: date) -> date:
    """YYYY-MM, else last month."""
    if value:
        y, m = value.split("-")
        return date(int(y), int(m), 1)
    return (today.replace(day=1) - timedelta(days=1)).replace(day=1)


def myntra_orders(account: str, first: date, last: date, dest: Path) -> Path:
    from ..portals import myntra as mp
    from ..return_analysis.sources import myntra_portal
    portal = myntra_portal(account)
    job = myntra_job(portal, mp.REPORT_ID, first, last)
    name, data = portal.collect_or_regenerate(job, int(num("RETURNS_WAIT_MINUTES", 45)))
    mp.save_to_worker(env, portal.cookies(), account)
    path = dest / f"{account}_orders{Path(name).suffix or '.csv'}"
    path.write_bytes(data)
    return path


def myntra_payments(account: str, first: date, last: date, dest: Path) -> Path:
    from ..myntra_spf.payments import account_payments
    from ..portals import myntra as mp
    from ..return_analysis.sources import myntra_portal
    portal = myntra_portal(account)
    path = dest / f"{account}_payments.csv"
    got = account_payments(portal, first, last, path)
    mp.save_to_worker(env, portal.cookies(), account)
    log.info("Myntra %s payments %s..%s: %s", account, first, last, got)
    return path


def ajio_orders(first: date, last: date, dest: Path) -> Path:
    from ..core import clients
    ajio = clients.ajio()
    path = dest / "ajio_orders.xlsx"
    path.write_bytes(ajio.order_report(first, last))
    return path


def ajio_payments(first: date, last: date, dest: Path) -> Path:
    from ..ajio_spf.inputs import write_xlsx
    from ..core import clients
    from ..portals.srm import PAYMENT_COLUMNS, payment_rows
    rows = payment_rows(clients.srm().statement(first, last))
    if not rows:
        raise RuntimeError(f"SRM statement {first}..{last} has no lines")
    path = dest / "ajio_payments.xlsx"
    write_xlsx(path, {"Sheet1": (list(PAYMENT_COLUMNS), rows)})
    return path


OMS_CHANNELS = {"AJIO": {"ajio", "ajio api"}, "FLIPKART": {"flipkart"}}


def flipkart_report(report: str, first: date, last: date, dest: Path) -> Path:
    """A report centre report for exactly the month: "Orders" (Fulfilment Reports, the order
    report the owner downloads by hand) or "Settled Transactions" (Payment Reports: every
    transaction settled in the range - orders, SPF, TDS, storage, recall)."""
    from ..return_analysis.sources import flipkart_client
    fk = flipkart_client()
    # A closed month's request from before its last day had settled is not reused: the one made at
    # 10:31 PM on 1 Nov 2026 still had no order of 31 Oct.
    made_from = FRESH_FROM or last + timedelta(days=2)
    _note("flipkart_asks", f"{first:%Y-%m} {report}", [first, last, made_from], append=True)
    name, data = fk.report(report, first, last, int(num("RETURNS_WAIT_MINUTES", 45)), made_from=made_from)
    path = dest / f"flipkart_{report.lower().replace(' ', '_')}{Path(name).suffix or '.xlsx'}"
    path.write_bytes(data)
    if report == "Orders":
        end = flipkart_orders_end(path)
        _note("flipkart_month_file", f"{first:%Y-%m}", _order_dates(path))
        if end and end < last:
            flipkart_orders_in_parts(fk, first, last, dest, path)
    return path


def month_parts(first: date, last: date, days: int = 11) -> list[tuple[date, date]]:
    """The month as date ranges of at most `days` days."""
    parts, start = [], first
    while start <= last:
        parts.append((start, min(start + timedelta(days=days - 1), last)))
        start = parts[-1][1] + timedelta(days=1)
    return parts


def merge_order_parts(month: "pl.DataFrame", parts: list["pl.DataFrame"], first: date, last: date) -> "pl.DataFrame":
    """The parts' order lines of this month, each line once; the month's own file when the parts hold fewer."""
    import polars as pl
    merged = pl.concat(parts, how="diagonal_relaxed").unique(keep="first", maintain_order=True)
    day = _order_day(pl.col("order_date"))
    merged = merged.filter(day.is_between(first, last))
    return merged if merged.height >= month.height else month


def _order_day(e: "pl.Expr") -> "pl.Expr":
    """The day of Flipkart's order_date ("2026-10-31 23:10:05", or a date alone)."""
    import polars as pl
    s = e.str.strip_chars().str.slice(0, 19)
    return pl.coalesce(s.str.to_datetime("%Y-%m-%d %H:%M:%S", strict=False), s.str.to_datetime("%Y-%m-%dT%H:%M:%S", strict=False),
                       s.str.to_date("%Y-%m-%d", strict=False).cast(pl.Datetime("us"))).dt.date()


def flipkart_orders_in_parts(fk, first: date, last: date, dest: Path, path: Path) -> None:
    """A month's Orders file can stop short while the same days come whole in a smaller range, and Flipkart
    refuses the same range again while its link is active (4 Nov 2026: Oct-26 had no 31 Oct, a 10-day
    range had 300 orders of it). Ask for the month in parts and replace the file when that holds more."""
    from ..core.tables import read_excel_text, sheet_names
    from ..core.xlsx import write_sheets
    wait = int(num("RETURNS_WAIT_MINUTES", 45))
    frames = []
    for i, (a, b) in enumerate(month_parts(first, last)):
        _note("flipkart_asks", f"{first:%Y-%m} Orders", [a, b, FRESH_FROM or last + timedelta(days=2)], append=True)
        _, data = fk.report("Orders", a, b, wait, made_from=FRESH_FROM or last + timedelta(days=2))
        part = dest / f"flipkart_orders_part{i}.xlsx"
        part.write_bytes(data)
        frames.append(read_excel_text(part, "Orders"))
    book = {s: read_excel_text(path, s) for s in sheet_names(path)}
    merged = merge_order_parts(book["Orders"], frames, first, last)
    log.info("Flipkart Orders %s..%s: month file %d lines, in parts %d", first, last, book["Orders"].height, merged.height)
    book["Orders"] = merged
    write_sheets(path, [(s, df.columns, df.rows()) for s, df in book.items()], bold_header=True)


def myntra_returns(account: str, first: date, last: date, dest: Path) -> Path:
    """Seller_Returns_Report (12) of the month - for a back-fill; the monthly return report is the
    return analysis's (the 10th / 15th)."""
    from ..portals import myntra as mp
    from ..return_analysis.sources import myntra_portal
    portal = myntra_portal(account)
    job = myntra_job(portal, mp.RETURNS_REPORT_ID, first, last)
    name, data = portal.collect_or_regenerate(job, int(num("RETURNS_WAIT_MINUTES", 45)))
    mp.save_to_worker(env, portal.cookies(), account)
    path = dest / f"{account}_returns{Path(name).suffix or '.csv'}"
    path.write_bytes(data)
    return path


def ajio_returns(first: date, last: date, dest: Path) -> Path:
    """The Dropship RTV report of the month (by return created date), AJIO's return report: on the 2nd
    and in a back-fill; the return analysis replaces it on the 10th / 15th with a newer one."""
    from ..core import clients
    ajio = clients.ajio()
    path = dest / "ajio_rtv.xlsx"
    path.write_bytes(ajio.rtv_report(first, last))
    return path


OMS_LOCK = threading.Lock()        # one OMSGuru session at a time


def oms_lines(portal: str, first: date, last: date, dest: Path) -> Path:
    """OMSGuru's order lines of the portal's channels ordered in the month (AJIO: both Ajio and Ajio Api), read only."""
    from ultron.portals.omsguru_orders import channel_names, order_lines_range
    from ..business_report.oms import rows_of, write
    from ..core import clients
    with OMS_LOCK:
        client = clients.omsguru(warehouse=True)
        names = channel_names(client)
        wanted = [k for k, v in names.items() if v.rsplit(" - ", 1)[-1].lower() in OMS_CHANNELS[portal]]
        _note("oms", f"{first:%Y-%m} {portal}", {"names": rust_shadow.pairs(names), "wanted": wanted})
        if not wanted:
            raise RuntimeError(f"no OMSGuru channel for {portal}")
        lines = order_lines_range(client, first, last, wanted)
    path = dest / f"{portal.lower()}_omsguru.xlsx"
    write(path, rows_of(lines, names))
    return path


def data_rows(path: Path) -> int:
    """Rows below the header (an empty report is a header only: never saved as a month's data)."""
    if path.suffix.lower() == ".csv":
        with path.open(encoding="utf-8", errors="ignore") as f:
            return max(sum(1 for line in f if line.strip()) - 1, 0)
    from openpyxl import load_workbook
    wb = load_workbook(path, read_only=True, data_only=True)
    n = 0
    for ws in wb.worksheets:
        if ws.title.lower() == "help":
            continue
        ws.reset_dimensions()
        n = max(n, sum(1 for r in ws.iter_rows(min_row=2, values_only=True) if any(v not in (None, "") for v in r)))
    return n


def flipkart_orders_end(path: Path) -> date | None:
    """The last order date in Flipkart's Orders report; None when it cannot be told."""
    from ..core.tables import read_excel_text
    try:
        o = read_excel_text(path, "Orders")
    except ValueError:
        return None
    if "order_date" not in o.columns:
        return None
    import polars as pl
    return o.select(_order_day(pl.col("order_date")).max()).item() if o.height else None


def months_of(args, today: date) -> list[date]:
    if args.from_month:
        start, end = report_month(args.from_month, today), report_month(args.to_month or args.from_month, today)
        out, m = [], start
        while m <= end:
            out.append(m)
            m = (m.replace(day=28) + timedelta(days=4)).replace(day=1)
        return out
    return [report_month(args.month, today)]


def tasks_of(first: date, last: date, kinds: set[str], back_fill: bool) -> dict:
    """(portal, account, kind) -> (function, arguments)"""
    tasks = {}
    for a in MYNTRA_ACCOUNTS:
        tasks[("MYNTRA", a, "sale")] = (myntra_orders, (a, first, last))
        tasks[("MYNTRA", a, "payment")] = (myntra_payments, (a, first, last))
        if back_fill:
            tasks[("MYNTRA", a, "return")] = (myntra_returns, (a, first, last))
    tasks[("AJIO", "", "sale")] = (ajio_orders, (first, last))
    tasks[("AJIO", "", "payment")] = (ajio_payments, (first, last))
    tasks[("AJIO", "", "return")] = (ajio_returns, (first, last))
    tasks[("FLIPKART", "", "sale")] = (flipkart_report, ("Orders", first, last))
    tasks[("FLIPKART", "", "payment")] = (flipkart_report, ("Settled Transactions", first, last))
    tasks[("FLIPKART", "", "sales")] = (flipkart_sales, (first, last))
    tasks[("AJIO", "", "omsguru")] = (oms_lines, ("AJIO", first, last))
    tasks[("FLIPKART", "", "omsguru")] = (oms_lines, ("FLIPKART", first, last))
    return {k: v for k, v in tasks.items() if not kinds or k[2] in kinds}


def flipkart_sales(first: date, last: date, dest: Path) -> Path:
    """The tax "Sales Report" of the month (every sale, return and cancellation event with its
    invoice value); for months Flipkart has moved out of it, "Sales Report Archived"."""
    try:
        path = flipkart_report("Sales Report", first, last, dest)
        rows = data_rows(path)
        _note("flipkart_sales", f"{first:%Y-%m}", {"rows": rows})
        if rows:
            return path
    except Exception as exc:  # noqa: BLE001 - Flipkart refuses some old months (HTTP 500): try the archive
        _note("flipkart_sales", f"{first:%Y-%m}", {"error": str(exc)})
        log.warning("Flipkart Sales Report %s..%s not got (%s): asking Sales Report Archived", first, last,
                    str(exc).splitlines()[0][:120])
    return flipkart_report("Sales Report Archived", first, last, dest)


def run(args) -> int:
    rec = rust_shadow.start("portal-reports")
    try:
        code = _run(args, rec)
        rec.put("exit", code)
        return code
    except Exception as exc:
        rec.put("crash", f"{type(exc).__name__}: {exc}")
        raise
    finally:
        rec.save()


def _run(args, rec: rust_shadow.Recorder) -> int:
    """The run; `rec` keeps what the Rust shadow redoes (months, parts, reports asked, names, the Telegram text)
    and each part's answer (its file, rows, order dates, error), never the downloads or uploads."""
    global FRESH_FROM
    today = date.today()
    rec.put("args", {k: getattr(args, k, None) for k in ("month", "from_month", "to_month", "portals", "kinds",
                                                         "fresh", "no_upload", "no_telegram")})
    rec.put("today", today)
    rec.put("myntra_accounts", MYNTRA_ACCOUNTS)
    FRESH_FROM = today if args.fresh else None
    months = months_of(args, today)
    only = {p.strip().upper() for p in (args.portals or "").split(",") if p.strip()}
    kinds = {k.strip().lower() for k in (args.kinds or "").split(",") if k.strip()}
    back_fill = bool(args.from_month)
    lines, any_saved, any_failed = [], False, False
    for month in months:
        first, last = month, month.replace(day=calendar.monthrange(month.year, month.month)[1])
        if last >= today:
            raise ValueError(f"{pr.label(month)} is not over yet: its reports come on the 2nd of the next month")
        log.info("Portal reports %s: %s..%s", pr.label(month), first, last)
        tasks = {k: v for k, v in tasks_of(first, last, kinds, back_fill).items() if not only or k[0] in only}
        rec.add("months", {"month": month, "tasks": [[*k, fn.__name__, list(a), "_".join(p for p in k if p)]
                                                       for k, (fn, a) in tasks.items()]})
        work = Path(tempfile.mkdtemp(prefix="portal_reports_"))
        with ThreadPoolExecutor(max_workers=6) as pool:
            futures = {}
            for key, (fn, a) in tasks.items():
                dest = work / "_".join(p for p in key if p)
                dest.mkdir(parents=True, exist_ok=True)
                futures[key] = pool.submit(fn, *a, dest)
        saved, empty, failed = [], [], []
        for (portal, account, kind), fut in futures.items():
            what = f"{portal} {account} {pr.KINDS[kind]}".replace("  ", " ")
            seen: dict = {"key": [portal, account, kind]}
            try:
                path = fut.result()
                seen["file"] = path.name
                rows = data_rows(path)
                seen["rows"] = rows
                if not rows:
                    empty.append(what)       # the portal no longer keeps that month, or there was none
                    continue
                # a whole day without one order does not happen here: the report stopped short
                end = flipkart_orders_end(path) if (portal, kind) == ("FLIPKART", "sale") else None
                if (portal, kind) == ("FLIPKART", "sale"):
                    seen["dates"] = _order_dates(path)
                partial = bool(end and end < last)
                name = path.name if args.no_upload else pr.save(portal, month, kind, path, account, partial=partial)
                seen["saved"] = name
                saved.append((name or what) + (f": stops at {end:%d %b}, marked PARTIAL, run it again later" if partial else ""))
            except Exception as exc:  # noqa: BLE001 - one part never stops the others
                seen["error"], seen["type"] = str(exc), type(exc).__name__
                log.exception("%s %s failed", what, pr.label(month))
                failed.append((what, (str(exc).splitlines() or [type(exc).__name__])[0][:150]))
            finally:
                rec.add("outcomes", seen)
        any_saved |= bool(saved)
        any_failed |= bool(failed)
        if back_fill:
            lines.append(f"<b>{pr.label(month)}</b>: {len(saved)} saved" + (f", no data: {', '.join(empty)}" if empty else "")
                         + "".join(f"\n❌ {telegram.esc(n)}: {telegram.esc(why)}" for n, why in failed))
        else:
            lines += [f"🗂 <b>Portal reports {pr.label(month)}</b>" + (" · fresh" if args.fresh else ""),
                      f"<i>{first:%d %b} to {last:%d %b %Y}, Drive AGENT WORK/PORTAL REPORTS</i>", ""]
            lines += [f"✅ {telegram.esc(n)}" for n in saved]
            lines += [f"⚪ {telegram.esc(n)}: no data in the report" for n in empty]
            lines += [f"❌ {telegram.esc(n)}: {telegram.esc(why)}" for n, why in failed]
    if back_fill:
        lines.insert(0, f"🗂 <b>Portal reports back-fill {pr.label(months[0])} to {pr.label(months[-1])}</b>"
                        f"\n<i>{telegram.esc(', '.join(sorted(only)) or 'all portals')}; "
                        f"{telegram.esc(', '.join(sorted(kinds)) or 'all reports')}</i>\n")
    if args.no_upload:
        lines.append("<i>test run: Drive not changed</i>")
    text = "\n".join(lines)
    rec.put("text", text)
    print(text) if args.no_telegram else telegram.send(text)
    return 1 if any_failed and not any_saved else 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py portal-reports", description=__doc__.splitlines()[0])
    p.add_argument("--month", default="", help="YYYY-MM (default: last month)")
    p.add_argument("--from", dest="from_month", default="", metavar="YYYY-MM",
                   help="back-fill: every month from this one (with --to); the return reports too (Myntra, AJIO)")
    p.add_argument("--to", dest="to_month", default="", metavar="YYYY-MM", help="back-fill: the last month")
    p.add_argument("--portals", default="", help="only these, e.g. MYNTRA,AJIO (default: all)")
    p.add_argument("--kinds", default="", help="only these reports: sale, return, payment, sales (default: all)")
    p.add_argument("--fresh", action="store_true",
                   help="reports made today only (the 15th): the 2nd's Myntra / Flipkart jobs are not reused")
    p.add_argument("--no-upload", action="store_true", help="download only, Drive not changed (test run)")
    return run_bot("Portal reports", p, run, argv)
