"""Monthly sale vs return analysis: Myntra MAIN / DBCC / FMCC, Ajio, Flipkart -> Drive -> Telegram.

On the 10th at 9:50 AM and the 15th at 1 PM IST (worker cron) for the month before: sale = that month, returns =
its 1st to the 14th of this month. Fresh portal returns are archived in PORTAL REPORTS, then the
same order-line builders as Business Reporting count them (reconciled.py). The legacy engine renders
RETURN ANALYSIS: Output/<MON-YY>/ (reports) and Template/ (flat CSVs). A portal whose input
cannot be fetched is left out and named on Telegram; --saved-reports (legacy --drive-input)
uses existing PORTAL REPORTS without refreshing portals. --request (7:00 AM on the 10th/15th) only asks the
portals for the slow reports, so that day's report run finds them ready.
"""
from __future__ import annotations

from ..portals.myntra import ACCOUNTS as _MYNTRA_ACCOUNTS  # the one account list
import argparse
import logging
import shutil
import tempfile
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import dashboard, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, num, output_dir
from ..core.drive import DriveFolder
from . import sources

log = logging.getLogger("bindal.returns")

MYNTRA_ACCOUNTS = list(_MYNTRA_ACCOUNTS)
SHORT = {"MYNTRA MAIN": "Myn MAIN", "MYNTRA DBCC": "Myn DBCC", "MYNTRA FMCC": "Myn FMCC", "AJIO": "Ajio",
         "FLIPKART": "Flipkart", "MYNTRA COMBINED": "Myntra", "ALL PORTAL": "ALL"}
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


def report_month(value: str, today: date) -> date:
    """First day of the report month: YYYY-MM, else the month before today."""
    if value:
        return datetime.strptime(value, "%Y-%m").date()
    first = today.replace(day=1)
    return (first.replace(year=first.year - 1, month=12) if first.month == 1
            else first.replace(month=first.month - 1))


def _short_error(exc: Exception) -> str:
    return f"{type(exc).__name__}: {str(exc)[:120]}" if not str(exc).strip() else str(exc)[:150]


# ------------------------------------------------------------------ inputs

def fetch_inputs(inputs: Path, sale, ret, parts, notes: list[str], alerts: list[str]) -> dict[str, list[Path]]:
    """Every portal into inputs/, side by side. A failed portal leaves no folder (engine skips it).
    Returns portal -> the files fetched, the sale report first (for PORTAL REPORTS)."""
    from ..portals import myntra as mp
    wait = num("RETURNS_WAIT_MINUTES", 45)
    folders = {f"MYNTRA {a}": inputs / "Myntra" / a for a in MYNTRA_ACCOUNTS}
    folders.update(AJIO=inputs / "Ajio", FLIPKART=inputs / "Flipkart")
    tasks = {f"MYNTRA {a}": (sources.fetch_myntra, (a, sale, parts, folders[f"MYNTRA {a}"], wait))
             for a in MYNTRA_ACCOUNTS}
    tasks["AJIO"] = (sources.fetch_ajio, (sale, ret, folders["AJIO"]))
    tasks["FLIPKART"] = (sources.fetch_flipkart, (sale, ret, folders["FLIPKART"], wait))
    with ThreadPoolExecutor(max_workers=len(tasks)) as pool:
        futures = {name: pool.submit(fn, *args) for name, (fn, args) in tasks.items()}
    got = {}
    for name, fut in futures.items():
        folder = folders[name]
        try:
            names = fut.result()
            log.info("%s inputs: %s", name, names)
            got[name] = [folder / n for n in names]
        except mp.SessionExpired as exc:
            alerts.append(f"Myntra {name.split()[-1]} session expired ({exc})")
            notes.append(f"{name} left out: session expired")
            shutil.rmtree(folder, ignore_errors=True)
        except Exception as exc:  # noqa: BLE001 - one portal never stops the others
            log.exception("%s inputs failed", name)
            notes.append(f"{name} left out: {_short_error(exc)}")
            shutil.rmtree(folder, ignore_errors=True)
    return got


def archive_reports(month: date, got: dict[str, list[Path]], notes: list[str]) -> set[str]:
    """The downloaded reports into Drive AGENT WORK/PORTAL REPORTS/<PORTAL>/<YYYY>/<Mon-YY>/ as
    "<PORTAL> [<ACCOUNT>] ORDER / RETURN REPORT <MON-YY>", one calendar month each (1st to last
    day); the business reporting reads them from there:
    * order report = the first file of each portal (asked for exactly the month), only when the
      2nd's run (portal-reports) did not save it already;
    * return report (the 10th, replaced by the 15th's fresh reports): this month's rows are saved
      as its return report; next month's tail is saved as PARTIAL unless a whole report exists.
    Return the successfully archived portal/account names. A failure is named and that source
    is excluded from the analysis, so an older return snapshot cannot silently replace it."""
    import tempfile
    from ..core import portal_reports as pr
    from ..core.tables import pajio_date as parse_ajio_date   # Polars (month_slice is Polars)
    tmp = Path(tempfile.mkdtemp(prefix="portal_reports_"))
    saved = set()
    for name, files in got.items():
        portal, _, account = name.partition(" ")
        try:
            if portal != "FLIPKART":   # its sale file here is the Tax Sales Report, not the Orders report
                pr.save(portal, month, "sale", files[0] if files else None, account, keep_existing=True)
            if portal == "MYNTRA":
                ret = files[1] if len(files) > 1 else None
            elif portal == "AJIO":
                cut = pr.month_slice(files[1:], month, ["Return Created Date"], tmp / "ajio_rtv.xlsx",
                                     parse=parse_ajio_date)
                ret = cut[0] if cut else None
            else:
                cut = pr.month_slice(files[1:], month, ["return_approval_date", "return_requested_date"],
                                     tmp / "flipkart_returns.xlsx", sheet="Returns", key=["return_id", "order_item_id"])
                ret = cut[0] if cut else None
            if ret is None:
                raise RuntimeError("no calendar-month return report could be archived")
            pr.save(portal, month, "return", ret, account)
            # the next month's 1st to 14th, the returns window's tail (owner, 16 Nov 2026: returns of a month's
            # orders = that month + the next 1st to 14th): kept as the next month's PARTIAL return report, read by
            # the business report; that month's own whole report replaces it later
            nxt = (month.replace(day=28) + timedelta(days=4)).replace(day=1)
            if portal == "MYNTRA":
                tail = files[2] if len(files) > 2 else None
            elif portal == "AJIO":
                next_cut = pr.month_slice(files[1:], nxt, ["Return Created Date"], tmp / "ajio_rtv_next.xlsx",
                                          parse=parse_ajio_date)
                tail = next_cut[0] if next_cut else None
            else:
                next_cut = pr.month_slice(files[1:], nxt, ["return_approval_date", "return_requested_date"],
                                          tmp / "flipkart_returns_next.xlsx", sheet="Returns",
                                          key=["return_id", "order_item_id"])
                tail = next_cut[0] if next_cut else None
            pr.save_partial(portal, nxt, "return", tail, account)
            saved.add(name)
        except Exception as exc:  # noqa: BLE001
            log.exception("%s reports not saved to PORTAL REPORTS", name)
            notes.append(f"{name} reports not saved to PORTAL REPORTS: {_short_error(exc)}")
    return saved


def drive_inputs(root: DriveFolder, inputs: Path) -> None:
    """The Drive folder's Input/ tree (files dropped by hand) into inputs/."""
    src = root.subfolder("Input")
    if not src:
        raise RuntimeError("the Drive folder has no Input folder")
    for portal, subs in [("Myntra", MYNTRA_ACCOUNTS), ("Ajio", [None]), ("Flipkart", [None])]:
        folder = src.subfolder(portal)
        for sub in subs:
            part = folder.subfolder(sub) if folder and sub else folder
            if part:
                part.download_all(inputs / portal / sub if sub else inputs / portal)


# ------------------------------------------------------------------ telegram

def summary_text(results: list[dict], sale, ret, notes: list[str]) -> str:
    lines = [f"{'Portal':<9}{'Sale':>6}{'Ret':>5}{'%':>5}"]
    for r in results:
        if r["portal"] == "MYNTRA COMBINED" or r["portal"] == "ALL PORTAL":
            lines.append("-" * 25)
        lines.append(f"{SHORT.get(r['portal'], r['portal'])[:9]:<9}{r['sold']:>6}{r['returned']:>5}{r['rate']:>5.1f}")
    tag = results[0]["month"] if results else f"{sale[0]:%b-%y}".upper()
    out = [f"📦 <b>Return Analysis · {telegram.esc(tag)}</b>",
           f"<i>sale {sale[0]:%d %b} - {sale[1]:%d %b} · returns {ret[0]:%d %b} - {ret[1]:%d %b}</i>", "",
           "<pre>" + telegram.esc("\n".join(lines)) + "</pre>", "",
           f"📁 Drive: RETURN ANALYSIS / Output / {telegram.esc(tag)}"]
    if notes:
        out += ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    return "\n".join(out)


def yearly_text(results: list[dict], year: int, notes: list[str], heading: str = "") -> str:
    """The year's table for Telegram (same layout as the monthly one)."""
    lines = [f"{'Portal':<9}{'Sale':>6}{'Ret':>5}{'%':>5}"]
    for r in results:
        if r["portal"] in ("MYNTRA COMBINED", "ALL PORTAL"):
            lines.append("-" * 25)
        lines.append(f"{SHORT.get(r['portal'], r['portal'])[:9]:<9}{r['sold']:>6}{r['returned']:>5}{r['rate']:>5.1f}")
    months = results[0].get("months", []) if results else []
    span = (f"{datetime.strptime(months[0], '%m-%Y'):%b} - {datetime.strptime(months[-1], '%m-%Y'):%b %Y}"
            if months else f"{year}")
    out = [f"📅 <b>{heading or 'Yearly Return Analysis'} · {year}</b>", f"<i>{span} ({len(months)} months)</i>", "",
           "<pre>" + telegram.esc("\n".join(lines)) + "</pre>", "",
           f"📁 Drive: RETURN ANALYSIS / Output / {year}"]
    if notes:
        out += ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    return "\n".join(out)


def send_yearly(args, results: list[dict], year: int, notes: list[str], heading: str = "") -> None:
    text = yearly_text(results, year, notes, heading)
    all_portal = next((r["report"] for r in results if r["portal"] == "ALL PORTAL"), None)
    if args.no_telegram:
        print(text)
        return
    telegram.send(text)
    if all_portal:
        telegram.send_document(all_portal, f"<b>{telegram.esc(Path(all_portal).stem)}</b>")


def run_backfill(args, root: DriveFolder, work: Path) -> int:
    """One-time build of a year's report: every month of the year whose returns window is over is
    fetched and built (its data kept for the yearly report), then the year is built."""
    from . import yearly
    year = int(args.backfill_year)
    notes: list[str] = []
    portals = {x.strip() for x in (args.backfill_portals or "").split(",") if x.strip()} or None
    filled, results = yearly.backfill(root, year, work / "Supporting", work, date.today(), notes, portals)
    if not results:
        raise RuntimeError(f"yearly report {year} could not be built: " + "; ".join(notes[:10]))
    keep = output_dir("returns")
    for r in results:
        shutil.copy2(r["report"], keep)
    notes.insert(0, "months built now: " + ", ".join(f"{m:%b}" for m in filled))
    send_yearly(args, results, year, notes, "Yearly Return Analysis (first build)")
    publish_year(year, results, notes)
    return 0


def publish_year(year: int, results: list[dict], notes: list[str]) -> None:
    from . import dash
    frames = next((r["frames"] for r in results if r.get("frames")), {})
    payload = {"year": year, "notes": notes,
               "portals": [{k: r[k] for k in ("portal", "sold", "returned", "rate")} for r in results],
               "details": dash.details(frames)}
    rust_shadow.rec().put("dash_year", payload)
    dashboard.publish("returns_year", payload)


# ------------------------------------------------------------------ runs

def run_request(args, sale, ret, parts) -> int:
    """7:00 AM on the 10th and the 15th: ask Myntra (orders + first returns report per account) and
    Flipkart for the reports, so that day's report run only collects them. --fresh (the 15th): new reports
    even where the 10th's exist for the same dates, so the second try reads the latest data (the
    1 PM run then takes the newest). Telegram hears only about trouble."""
    from ..portals import myntra as mp
    from ..sale.pipeline import session_alert
    problems, alerts = [], []
    rec = rust_shadow.rec()
    for account in MYNTRA_ACCOUNTS:
        try:
            for line in sources.request_myntra(account, sale, parts, fresh=args.fresh):
                log.info(line)
                rec.add("requested", line)
        except mp.SessionExpired as exc:
            alerts.append(f"Myntra {account} session expired ({exc})")
        except Exception as exc:  # noqa: BLE001
            log.exception("Myntra %s request failed", account)
            problems.append(f"Myntra {account}: {_short_error(exc)}")
    try:
        for line in sources.request_flipkart(sale, ret, fresh=args.fresh):
            log.info(line)
            rec.add("requested", line)
    except Exception as exc:  # noqa: BLE001
        log.exception("Flipkart request failed")
        problems.append(f"Flipkart: {_short_error(exc)}")
    msgs = [session_alert(alerts)] if alerts else []
    if problems:
        msgs.append("📦 <b>Return Analysis · report request</b>\n<i>the report run will try again</i>\n\n"
                    + "\n".join(f"• {telegram.esc(p)}" for p in problems))
    rec.put("problems", problems)
    rec.put("alerts", alerts)
    rec.put("messages", msgs)
    for m in msgs:
        print(m) if args.no_telegram else telegram.send(m)
    return 0


def run(args) -> int:
    rec = rust_shadow.start("returns")
    if args.backfill_year:
        rec.on = False          # the one-time yearly build is not compared (rust/docs/shadows.md)
    try:
        return _run(args, rec)
    except Exception as exc:
        rec.put("error", str(exc))
        raise
    finally:
        rec.save()


def _put(rec, key: str, make) -> None:
    """rec.put(key, make()) when recording; a failure only turns recording off (the run goes on as before)."""
    if not rec.on:
        return
    try:
        rec.put(key, make())
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: %s not recorded (%s)", key, exc)
        rec.on = False


def record_reports(rec, reports: dict, months: set) -> None:
    """The canonical order lines the analysis reads (reconciled.template_source), only the order months the run used
    and the two statuses it counts, with each portal's months not known yet (rust/docs/shadows.md)."""
    if not rec.on:
        return
    try:
        from .reconciled import template_source
        import polars as pl
        firsts = [datetime(m.year, m.month, 1) for m in months]
        out = []
        for portal, rep in reports.items():
            src = template_source(rep)
            src = src.filter(pl.col("ORDER MONTH").is_in(firsts)
                             & pl.col("FINAL STATUS").is_in(["Delivered", "Customer Return"]))
            out.append({"portal": portal, "value": rep.value, "tq": sorted(rep.unknown.get("tq", set())),
                        "waiting": sorted(rep.returns_waiting), "source": src})
        rec.put("reports", out)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: canonical lines not recorded (%s)", exc)
        rec.on = False


def _run(args, rec) -> int:
    today = date.today()
    month = report_month(args.month, today)
    sale, ret, parts = sources.windows(month, today) if not args.backfill_year else (None, None, None)
    rec.put("today", today)
    rec.put("month_arg", args.month)
    rec.put("mode", "request" if args.request else "report")
    rec.put("fresh", bool(args.fresh))
    rec.put("windows", {"sale": sale, "returns": ret, "parts": parts})
    if args.backfill_year:
        log.info("Backfill of the yearly report %s", args.backfill_year)
    else:
        log.info("Report month %s: sale %s..%s, returns %s..%s (%d returns job(s) per Myntra account)",
                 f"{month:%b %Y}", *sale, *ret, len(parts))
    if args.request:
        return run_request(args, sale, ret, parts)

    work = Path(tempfile.mkdtemp(prefix="returns_"))
    if not env("RETURN_DRIVE_FOLDER_ID"):
        raise RuntimeError("RETURN_DRIVE_FOLDER_ID (Drive folder BINDAL EXPORTS/RETURN ANALYSIS) not set")
    root = DriveFolder(env("RETURN_DRIVE_FOLDER_ID"))
    supporting = root.subfolder("Supporting")
    # the Supporting files from the shared cache: downloaded again only when they changed on Drive
    shared = output_dir("cache") / "return_supporting"
    from ..core import master_sheet as ms
    master = ms.download(shared)            # the one SKU master: AGENT WORK/MASTER SHEET (core/master_sheet.py)
    cost = supporting.cached("Cost Sheet.xlsx", shared)                                  # optional
    (work / "Supporting").mkdir(parents=True, exist_ok=True)
    for f in (master, cost):
        if f:
            shutil.copy2(f, work / "Supporting" / f.name)
    if args.backfill_year:
        return run_backfill(args, root, work)

    notes, alerts = [], []
    inputs = work / "Input"
    allowed = None
    if args.drive_input or args.no_upload:
        notes.append("inputs taken from saved PORTAL REPORTS, using Business Reporting's order lines")
    else:
        got = fetch_inputs(inputs, sale, ret, parts, notes, alerts)
        allowed = archive_reports(month, got, notes)
    rec.put("notes_in", list(notes))
    rec.put("alerts", list(alerts))
    rec.put("allowed", sorted(allowed) if allowed is not None else None)
    rec.put("no_upload", bool(args.no_upload))

    from .reconciled import load_context, load_reports
    context = load_context(work / "Supporting")
    _put(rec, "cost", lambda: rust_shadow.pairs(context[3]))
    reports, report_skipped = load_reports(month, context[0], work / "canonical", allowed=allowed)
    rec.put("report_skipped", report_skipped)
    try:
        return _report(args, rec, root, work, inputs, month, sale, ret, notes, alerts, allowed, context, reports,
                       report_skipped)
    finally:
        # the SKU sheets' last 12 months read these order months too
        from .engine import last_months
        last = {m.date() for m in last_months(month)}
        record_reports(rec, reports, {month, *last, *getattr(rec, "months_used", set())})


def _report(args, rec, root, work, inputs, month, sale, ret, notes, alerts, allowed, context, reports,
            report_skipped) -> int:
    from .reconciled import build_month
    results, skipped = build_month(month, work / "Supporting", work / "out", work / "canonical",
                                   allowed=allowed, context=context, reports_by_portal=reports)
    _put(rec, "results", lambda: [{"portal": r["portal"], "month": r["month"], "sold": r["sold"],
                                   "returned": r["returned"], "rate": r["rate"], "stats": r.get("stats", {}),
                                   "report": str(r["report"]),
                                   "template": str(r["template"]) if r.get("template") else None} for r in results])
    rec.put("skipped", skipped)
    skipped = report_skipped + skipped
    notes += [r["stats"]["not_final"] for r in results if r.get("stats", {}).get("not_final")]
    for portal, reason in skipped:
        if not any(n.startswith(portal) for n in notes):
            notes.append(f"{portal} left out: {reason}")
    if not results:
        raise RuntimeError("no portal could be built: " + "; ".join(notes))

    tag = results[0]["month"]
    keep = output_dir("returns")
    for r in results:
        shutil.copy2(r["report"], keep)
    if args.no_upload:
        notes.append("not uploaded to Drive (test run): output/returns")
    else:
        out_folder = root.subfolder("Output", create=True).subfolder(tag, create=True)
        template_folder = root.subfolder("Template", create=True)
        for r in results:
            out_folder.put(Path(r["report"]), XLSX)
            if r["template"]:
                template_folder.put(Path(r["template"]), "text/csv")
    if inputs.exists():
        shutil.copytree(inputs, keep / "Input", dirs_exist_ok=True)
    log.info("Return analysis %s: %d reports%s", tag, len(results), "" if args.no_upload else " written to Drive")

    from ..sale.pipeline import session_alert
    text = summary_text(results, sale, ret, notes)
    all_portal = next((r["report"] for r in results if r["portal"] == "ALL PORTAL"), None)
    rec.put("notes", list(notes))
    rec.put("text", text)
    rec.put("alert_text", session_alert(alerts) if alerts else None)
    _put(rec, "caption", lambda: f"<b>{telegram.esc(Path(all_portal).stem)}</b>" if all_portal else None)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
        if alerts:
            telegram.send(session_alert(alerts))
        if all_portal:
            telegram.send_document(all_portal, f"<b>{telegram.esc(Path(all_portal).stem)}</b>")
    if not args.no_upload:
        from . import yearly
        try:
            yearly.save_month_data(root, [r for r in results if r.get("df") is not None], work)
            year_results = yearly.rebuild_year(root, month.year, work / "Supporting", work,
                                               context=context, reports_by_portal=reports)
            if year_results:
                year_notes = year_results[0].get("notes", [])
                _put(rec, "yearly", lambda: {
                    "results": [{k: r.get(k) for k in ("portal", "month", "sold", "returned", "rate", "months", "notes")}
                                | {"report": str(r.get("report"))} for r in year_results],
                    "text": yearly_text(year_results, month.year, year_notes)})
                send_yearly(args, year_results, month.year, year_notes)
                publish_year(month.year, year_results, year_notes)
        except Exception as exc:  # noqa: BLE001 - the monthly report is already out
            log.exception("Yearly report not updated")
            msg = f"⚠️ <b>Yearly return analysis {month.year} not updated</b>\n\n<code>{telegram.esc(str(exc)[:300])}</code>"
            rec.put("yearly_error", msg)
            print(msg) if args.no_telegram else telegram.send(msg)
    from . import dash
    payload = {"month": tag, "sale": sale, "returns": ret, "notes": notes,
               "portals": [{k: r[k] for k in ("portal", "sold", "returned", "rate")} for r in results],
               "details": dash.details({r["portal"]: r["df"] for r in results if r.get("df") is not None})}
    rec.put("dash", payload)
    dashboard.publish("returns", payload)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py returns", description="Monthly sale vs return analysis")
    p.add_argument("--month", default="", metavar="YYYY-MM", help="report month (default: last month)")
    p.add_argument("--request", action="store_true",
                   help="only ask the portals for the slow reports (morning of the 15th)")
    p.add_argument("--fresh", action="store_true",
                   help="with --request: new reports even where ones for the same dates exist (the 15th's second try)")
    p.add_argument("--drive-input", "--saved-reports", action="store_true",
                   help="use saved PORTAL REPORTS without refreshing portals (legacy --drive-input alias)")
    p.add_argument("--backfill-year", metavar="YYYY",
                   help="rebuild that year's closed months from saved PORTAL REPORTS, without fresh portal jobs")
    p.add_argument("--backfill-portals", default="", metavar="LIST",
                   help="with --backfill-year: rebuild these portals, e.g. FLIPKART or MYNTRA,AJIO (default all)")
    p.add_argument("--no-upload", action="store_true", help="keep the reports in output/returns only (test run)")
    p.add_argument("--no-telegram", action="store_true", help="print the summary instead of sending it")
    return run_bot("Return analysis", p, run, argv, key="returns")
