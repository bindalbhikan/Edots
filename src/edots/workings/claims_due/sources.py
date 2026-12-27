"""What the daily claim list reads: the months saved in PORTAL REPORTS, and for the days after them the settlements of the portal
itself with the order and return reports of the 9 AM batch. The files are given to the business report's own builders
(business_report/pipeline.py), so a line's status and money are the monthly report's; only a return counts here whenever it came (all_returns),
or an order returned after the next month's 14th would be claimed as not paid."""
from __future__ import annotations

import io
import logging
import zipfile
from datetime import date, timedelta
from pathlib import Path

import polars as pl

from ..business_report import pipeline as report
from ..business_report.workbook import add_months
from ..core import daily_reports
from ..core.config import env, num
from ..core.tables import read_text_csv

log = logging.getLogger("bindal.claims_due")

MONTHS = 4                  # order months before this one: a settlement comes 2 to 4 weeks after the order, a return's later
ORDER_DAYS = 60             # what the 9 AM batch holds of Myntra's orders
STALE_DAYS = 3              # a report whose data ends longer ago does not say what was delivered or returned


def month_start(day: date) -> date:
    return day.replace(day=1)


def first_month(today: date) -> date:
    return add_months(month_start(today), -MONTHS)


def entry(path: Path, month: date, kind: str, account: str, today: date) -> dict:
    """A file as business_report.pipeline.portal_files lists one."""
    return {"path": path, "month": month, "kind": kind, "account": account, "partial": False, "name": path.name, "saved": today}


def open_periods(files: list[dict], account: str, today: date, last: date) -> list[tuple[date, date]]:
    """The months, from the one after the account's newest saved PAYMENT report to today's, whose settlements are read from the
    portal: (first day, last day to read), up to `last`. No day is in a saved report and read again. An account with none saved
    yet: from first_month on."""
    saved = [f["month"] for f in files if f["kind"] == "PAYMENT" and f["account"] == account]
    month, out = add_months(max(saved), 1) if saved else first_month(today), []
    while month <= last:
        after = add_months(month, 1)
        out.append((month, min(after - timedelta(days=1), last)))
        month = after
    return out


def _csv(data: bytes) -> pl.DataFrame:
    if data[:2] == b"PK":
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            data = z.read(next(n for n in z.namelist() if n.lower().endswith(".csv")))
    return read_text_csv(data, na_words=True)


def _once(frames: list[pl.DataFrame], key: list[str], path: Path) -> Path:
    """The frames (newest first) as one CSV, each line of `key` once: the newest."""
    pl.concat(frames, how="diagonal_relaxed").unique(key, keep="first", maintain_order=True).write_csv(path)
    return path


def myntra_account(account: str, files: list[dict], today: date, dest: Path, notes: list[str]) -> list[dict]:
    """The account's live files. No order or return report of the batch: an error, as a returned order would look unpaid."""
    from ..myntra_spf.payments import account_payments
    from ..portals import myntra as mp
    from ..return_analysis.sources import myntra_portal
    portal, out, this = myntra_portal(account), [], month_start(today)
    yesterday = today - timedelta(days=1)
    wait = int(num("CLAIMS_DUE_WAIT_MINUTES", 3))
    days = [today - timedelta(days=i) for i in range(ORDER_DAYS, 0, -1)]
    got, covered = portal.reports(days, wait_minutes=wait, ask=False)
    if not got or max(covered, default=date.min) < yesterday - timedelta(days=STALE_DAYS):
        raise RuntimeError("no fresh order report of the 9 AM batch")
    out.append(entry(_once([_csv(data) for _, data in got], ["order line id"], dest / f"{account}_orders.csv"), this, "ORDER", account, today))
    jobs = [(r, j) for j in portal.jobs(100) if (r := mp.job_range(j, mp.RETURNS_REPORT_ID)) and r[1] >= yesterday - timedelta(days=STALE_DAYS)]
    if not jobs:
        raise RuntimeError("no fresh return report of the 9 AM batch")
    _, job = max(jobs, key=lambda x: (x[0][1], x[1].get("createdOn") or 0))
    returns = dest / f"{account}_returns.csv"
    _csv(portal.collect(job, wait_minutes=wait)[1]).write_csv(returns)
    out.append(entry(returns, this, "RETURN", account, today))
    for a, b in open_periods(files, account, today, today):
        path = dest / f"{account}_payments_{a:%Y-%m}.csv"
        counts = account_payments(portal, a, b, path)
        if counts["without_lines"]:
            notes.append(f"Myntra {account}: {counts['without_lines']} of {counts['payouts']} payouts of {a:%b} came without their orders "
                         f"(₹{counts['missing_amount']:,}), so an order in them may be listed as not paid")
        if counts["payouts"]:
            out.append(entry(path, a, "PAYMENT", account, today))
    mp.save_to_worker(env, portal.cookies(), account)
    return out


def myntra(today: date, dest: Path, notes: list[str], failed: dict[str, str]) -> pl.DataFrame:
    """RAW DATA of the accounts that could be read; the others are in `failed` and none of their lines is judged."""
    from ..portals import myntra as mp
    files = report.portal_files("MYNTRA", first_month(today), add_months(month_start(today), -1), kinds={"ORDER", "RETURN", "PAYMENT"})
    use: list[dict] = []
    for account in mp.ACCOUNTS:
        try:
            live = myntra_account(account, files, today, dest, notes)
            use += [f for f in files if f["account"] == account] + live
        except Exception as exc:  # noqa: BLE001 - the other accounts still count
            log.exception("Myntra %s not read", account)
            failed[f"MYNTRA {account}"] = (str(exc).splitlines() or [type(exc).__name__])[0][:120]
    if not use:
        raise RuntimeError("no account could be read")
    rep, _ = report.build_myntra(sorted(use, key=lambda f: (f["month"], f["kind"], f["account"])), report.master_sheet(), all_returns=True)
    return rep.raw


def batch(portal: str, files: list[dict], today: date, dest: Path, notes: list[str]) -> list[dict]:
    """The order and return reports of the 9 AM batch of Flipkart or AJIO. All days the batch holds are read, not only the ones after the
    saved months: a month saved early misses what the portal did later (returns and credit notes AJIO gave since, a return Flipkart
    cancelled since), and the newer copy of a line counts. None fresh: an error, as a returned order would look unpaid."""
    this, yesterday, out = month_start(today), today - timedelta(days=1), []
    name_of = {"FLIPKART": "Flipkart"}.get(portal, portal)
    for kind, name in (("orders", "ORDER"), ("returns", "RETURN")):
        saved = [f["month"] for f in files if f["kind"] == name and not f["partial"]]
        start = add_months(max(saved), 1) if saved else this
        got = daily_reports.read(portal, kind, min(start, today - timedelta(days=daily_reports.BATCH_DAYS)), today, dest / kind)
        if got.through is None or got.through < yesterday - timedelta(days=STALE_DAYS):
            raise RuntimeError(f"no fresh {name.lower()} report of the 9 AM batch")
        if got.through < yesterday:
            notes.append(f"{name_of} {kind}: the saved report ends on {got.through:%d %b}")
        if early := [d for d in got.missing if start <= d < got.through]:
            notes.append(f"{name_of} {kind}: no saved report for {daily_reports.missing_text(early)}")
        out += [entry(f.path, this, name, "", today) for f in reversed(got.files) if f.path.stat().st_size]       # oldest first
    return out


def flipkart_settled(files: list[dict], today: date, dest: Path, failed: dict[date, Exception] | None = None) -> list[dict]:
    """Flipkart's settlements of the months after the saved ones, from its report centre: one of its 20 requests a day for each. With
    `failed`, a month that cannot be read is put there and the others are still read; without it, it is an error."""
    from ..return_analysis.sources import flipkart_client
    client, out = None, []
    for a, b in open_periods(files, "", today, today - timedelta(days=1)):
        try:
            client = client or flipkart_client()
            _, data = client.report("Settled Transactions", a, b, int(num("RETURNS_WAIT_MINUTES", 45)), made_from=today)
        except Exception as exc:  # noqa: BLE001 - the caller names it
            if failed is None:
                raise
            log.exception("Flipkart settlements of %s not read", a)
            failed[a] = exc
            continue
        path = dest / f"flipkart_settled_{a:%Y-%m}.xlsx"
        path.write_bytes(data)
        out.append(entry(path, a, "PAYMENT", "", today))
    return out


def flipkart_live(files: list[dict], today: date, dest: Path, notes: list[str]) -> list[dict]:
    """Flipkart's files for the days after the saved months: the batch's reports and the month so far of its settlements."""
    return batch("FLIPKART", files, today, dest, notes) + flipkart_settled(files, today, dest)


def flipkart(today: date, dest: Path, notes: list[str]) -> pl.DataFrame:
    start = max(first_month(today), report.START["FLIPKART"])
    files = report.portal_files("FLIPKART", start, add_months(month_start(today), -1))
    files = sorted(files + flipkart_live(files, today, dest, notes), key=lambda f: (f["month"], f["kind"]))
    return report.build_flipkart(files, report.master_sheet(), {}, start, include_earn_more=False, all_returns=True).raw
