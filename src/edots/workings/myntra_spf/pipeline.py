"""Myntra SPF master, every day at 10 AM (on the report jobs the 9 AM reports batch asks for): returns of Myntra MAIN / DBCC / FMCC with claim aging, tickets,
payouts and ERP receipts, in Drive AGENT WORK/SPF CLAIMS/MYNTRA SPF MASTER.xlsx (the hand inputs
in SPF/MYNTRA/input).

The rules are those of the hand-run tool (engine.py, unchanged). The bot builds its input/
folder in a work folder:
  * Myntra partner portal, per account (saved sessions): Seller_Returns_Report and
    Return_Delivery_Report for the last RETURN_DAYS, Seller_Orders_Report for the last
    ORDER_DAYS (one month per job; the same report again only after the 15-minute cooldown)
  * ERP: GR GRN report and the dispatch (packing) report
  * Myntra payments of each account for the last MYNTRA_SPF_PAY_DAYS (150): every payout with its
    line rows, as the QUIRY payment export tool gets them (payments.py)
  * Drive SPF/MYNTRA/input: what is still dropped by hand - each account's Ticket1 and older
    payment exports, MANUAL RETURN and LEGACY MASTER
  * Myntra SPF tickets of each account (portal API), read as one more ticket report
  * SJIT_Customer_Returns_Report of the in-transit claim window (SJIT / FBM items' core_item_id) and the
    account's SJIT claims, for the SJIT / FBM in-transit claims (kept out of the engine's input/)
The SJIT / FBM returns and their claims go into their own file, MYNTRA SJIT SPF MASTER.xlsx (sjit_master.py).
After the first engine run the SPF claims due by the policy timelines are raised (tickets.py,
only with MYNTRA_SPF_TICKETS=1, SJIT / FBM ones with MYNTRA_SPF_SJIT_TICKETS=1; otherwise they are only
counted in the report).
The previous master (from Drive) is the base, so a run only adds and updates rows. The new
master replaces the Drive file in place (Drive keeps the old versions).
"""
from __future__ import annotations

from ..portals.myntra import ACCOUNTS as MYNTRA_ACCOUNTS  # the one account list
import argparse
import logging
import os
import shutil
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from datetime import date, timedelta
from pathlib import Path


from ..core import dashboard, myntra_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, flag, num, output_dir
from ..core.drive import DriveFile, DriveFolder
from . import payments, tickets

log = logging.getLogger("bindal.myntra_spf")
BOT = "myntra-spf"

MASTER_NAME = "MYNTRA SPF MASTER.xlsx"
DATA_NAME = "MYNTRA SPF BOT DATA.xlsx"        # the bot's TICKETS + INPUT LOG, next to the master (9 Dec 2026)
ACCOUNTS = list(MYNTRA_ACCOUNTS)
DELIVERY_REPORT_ID = 84            # Return_Delivery_Report


@dataclass(frozen=True)
class Posting:
    """What this run may post on the Myntra portal, decided once in run() and passed down: the repo switches, and
    nothing at all on a test run (--no-upload: its master with any new ticket id is never uploaded)."""
    claims: bool = False        # MYNTRA_SPF_TICKETS: PPMP bulk claims
    sjit: bool = False          # MYNTRA_SPF_SJIT_TICKETS: SJIT / FBM bulk claims
    disputes: bool = False      # MYNTRA_SPF_DISPUTE: disputes on rejected claims (PPMP and SJIT)
    replies: bool = False       # MYNTRA_SPF_REPLY: replies to claims waiting on us

    @classmethod
    def decide(cls, test_run: bool) -> "Posting":
        if test_run:
            return cls()
        return cls(flag("MYNTRA_SPF_TICKETS"), flag("MYNTRA_SPF_SJIT_TICKETS"), flag("MYNTRA_SPF_DISPUTE"),
                   flag("MYNTRA_SPF_REPLY"))


# ------------------------------------------------------------------ Myntra portal

def _windows(today: date) -> dict[int, list[tuple[date, date]]]:
    """report id -> date ranges of at most 30 days, ending yesterday; the SJIT returns report's
    cover the SJIT in-transit claim window (returns / RTOs created 63 to 120 days ago)."""
    from ..portals import myntra as mp

    def split(days: int, end: date = today - timedelta(days=1)) -> list[tuple[date, date]]:
        out, stop = [], end
        while len(out) * 30 < days:
            start = max(stop - timedelta(days=29), end - timedelta(days=days - 1))
            out.append((start, stop))
            stop = start - timedelta(days=1)
        return list(reversed(out))
    returns = split(num("MYNTRA_SPF_RETURN_DAYS", 30))
    # the report gives the items their core id; an item once seen stays on the SJIT master and is claimed from
    # there up to its own window (tickets.sjit_window / sjit_grn_window), so the report stays at 63-120 days
    lo = num("MYNTRA_SPF_SJIT_AFTER_DAYS", num("MYNTRA_SPF_DELAY_AFTER_DAYS", 63))
    hi = num("MYNTRA_SPF_SJIT_REPORT_MAX_DAYS", num("MYNTRA_SPF_DELAY_MAX_DAYS", 120))
    return {mp.RETURNS_REPORT_ID: returns, DELIVERY_REPORT_ID: returns,
            mp.REPORT_ID: split(num("MYNTRA_SPF_ORDER_DAYS", 60)),
            mp.SJIT_RETURNS_REPORT_ID: split(hi - lo + 1, today - timedelta(days=lo))}


def fetch_account(account: str, today: date, dest: Path, notes: list[str],
                  old_orders: list[tuple[date, date]] | None = None,
                  ticketed: dict[str, set[str]] | None = None, cached: dict | None = None,
                  details: dict | None = None, pay_from: date | None = None,
                  sjit: dict[str, list[dict]] | None = None, post: Posting = Posting()) -> None:
    """The account's returns, delivery and order reports into dest. The 9 AM reports batch asks for every
    window (myntra_reports.ask_spf_windows) and every older order month; nothing is asked of Myntra here
    (owner, 14 Dec 2026). A window the batch did not ask for is named and left out.

    old_orders: older order-report months for returns that still have no ORDER AMOUNT. A finished job
    on the portal is downloaded; the others are named (the batch asks for them, a later run reads them).

    ticketed: filled with the order lines that have an SPF ticket on the portal (the tickets are
    also written into dest as a ticket report). Left out when they could not be read, so no
    claim is raised for the account. sjit: the same for the SJIT claims (the account's SJIT tickets);
    the SJIT returns report goes to <work>/sjit/<account>, not into the engine's input. post: what may be posted
    (the replies to claims waiting on us)."""
    from ..return_analysis.sources import myntra_portal
    from ..portals import myntra as mp
    portal = myntra_portal(account)
    dest.mkdir(parents=True, exist_ok=True)
    sjit_dir = dest.parent.parent / "sjit" / account

    def save(job: dict, name: str, data: bytes) -> None:
        folder = sjit_dir if job.get("reportId") == mp.SJIT_RETURNS_REPORT_ID else dest
        folder.mkdir(parents=True, exist_ok=True)
        (folder / name).write_bytes(data)
    left: list[str] = []
    listed = portal.jobs(100)
    for a, b in old_orders or []:
        job = mp.exact_job(listed, mp.REPORT_ID, a, b)
        status = str((job or {}).get("status") or "").upper()
        if job and status == "COMPLETED" and job.get("successFile"):
            try:
                name, data = portal.download(job)
                (dest / name).write_bytes(data)
                continue
            except Exception as exc:  # noqa: BLE001 - the 9 AM batch asks for it again
                log.warning("%s old order report %s..%s not downloaded: %s", account, a, b, exc)
        left.append(f"{a:%b %Y}")        # asked for by the 9 AM reports batch; downloaded by a later run
    # every window was asked for by the 9 AM reports batch (myntra_reports.ask_spf_windows): only read here,
    # nothing is asked of Myntra (owner, 14 Dec 2026); a window the batch did not ask for is named and left out
    jobs = []
    for rid, ranges in _windows(today).items():
        for a, b in ranges:
            job = mp.exact_job(listed, rid, a, b)
            if job:
                jobs.append(job)
            elif rid == mp.SJIT_RETURNS_REPORT_ID:     # SJIT claims only: never holds up the run
                notes.append(f"{account} SJIT returns report {a}..{b}: not made by the 9 AM reports batch, "
                             "no SJIT claim from it today")
            else:
                notes.append(f"{account} report {rid} {a:%d %b}..{b:%d %b}: not made by the 9 AM reports batch, "
                             "left out")
    for job in jobs:
        try:
            name, data = portal.collect(job, wait_minutes=num("MYNTRA_SPF_WAIT_MINUTES", 45))
            save(job, name, data)
        except Exception as exc:  # noqa: BLE001
            notes.append(f"{account} report job {job.get('id')}: {str(exc)[:80]}")
    if left:
        notes.append(f"{account}: older order reports still to fetch (the 9 AM reports batch asks for them): "
                     f"{', '.join(left)}")
    if ticketed is not None:
        try:
            ticketed[account] = tickets.portal_tickets(portal, account, dest.parent, cached, details, notes,
                                                       reply=post.replies)
        except Exception as exc:  # noqa: BLE001 - no claims for this account then
            log.exception("%s SPF tickets not read", account)
            notes.append(f"{account} SPF tickets not read, no claims raised: {str(exc)[:80]}")
    if sjit is not None:
        try:
            sjit[account] = portal.spf_tickets(model="SJIT")
        except Exception as exc:  # noqa: BLE001 - no SJIT claims for this account then
            log.exception("%s SJIT SPF tickets not read", account)
            notes.append(f"{account} SJIT SPF tickets not read, no SJIT claims raised: {str(exc)[:80]}")
    # the payments (SPF paid, return charges, order settlements): no longer dropped by hand
    try:
        # from the oldest return still open (its payout can come any day), at least the last
        # MYNTRA_SPF_PAY_DAYS (150), at most MYNTRA_SPF_PAY_MAX_DAYS (400)
        start = max(min(today - timedelta(days=num("MYNTRA_SPF_PAY_DAYS", 150)), pay_from or today),
                    today - timedelta(days=num("MYNTRA_SPF_PAY_MAX_DAYS", 400)))
        got = payments.account_payments(portal, start, today,
                                        dest / f"myntra-payments-TOTAL-{start}_to_{today}-{account}.csv")
        if got["without_lines"]:
            notes.append(f"{account} payments: {got['without_lines']} of {got['payouts']} payouts without line rows "
                         f"(Rs {got['missing_amount']:,}, Myntra link defect)")
    except Exception as exc:  # noqa: BLE001 - the hand-dropped payment exports still count
        log.exception("%s payments not downloaded", account)
        notes.append(f"{account} payments not downloaded: {str(exc)[:80]}")
    mp.save_to_worker(env, portal.cookies(), account)


def request_reports(today: date) -> list[str]:
    """By hand only (--request; the 7 AM run was dropped on 16 Nov 2026, the 9 AM reports batch
    asks for these jobs): ask every account for its returns and delivery reports. The order reports are left to the 9 AM run: at 7 AM the SJIT request asks MAIN
    for an order report, and the same report twice within 15 minutes is refused."""
    from ..return_analysis.sources import myntra_portal
    from ..portals import myntra as mp
    windows = _windows(today)
    done = []
    for account in ACCOUNTS:
        try:
            portal = myntra_portal(account)
            for rid in (mp.RETURNS_REPORT_ID, DELIVERY_REPORT_ID):
                for a, b in windows[rid][:1]:
                    job = portal.ensure(rid, a, b)
                    done.append(f"{account} report {rid} {a}..{b}: job {job.get('id')} {job.get('status')}")
            mp.save_to_worker(env, portal.cookies(), account)
        except Exception as exc:  # noqa: BLE001 - the 9 AM run asks again
            done.append(f"{account}: {str(exc)[:100]}")
    return done


# ------------------------------------------------------------------ ERP

def fetch_erp(dest: Path) -> list[str]:
    """GR GRN report and dispatch report as the xlsx files the engine recognises by their headers."""
    from ..portals.erp import Erp
    erp = Erp.from_env()
    erp.login()
    dest.mkdir(parents=True, exist_ok=True)
    out = []
    for name, rows in [("GR GRN Report.xlsx", erp.grn()), ("Dispatch.xlsx", erp.dispatch())]:
        from ..core.xlsx import write_sheets
        headers = list(dict.fromkeys(k for row in rows for k in row))     # every key, in the order first seen
        write_sheets(dest / name, {"Sheet1": (headers, rows)}, bold_header=True)
        out.append(f"{name}: {len(rows)} rows")
    return out


# ------------------------------------------------------------------ Drive

# The courier POD sheet (PICKUP POD / RETURN POD), kept up to date in Drive AGENT WORK/RETURN PODS
# (owner, 9 Dec 2026: this sheet, not a copy dropped in SPF/MYNTRA/input)
POD_FOLDER, POD_FILE = "RETURN PODS", "MYNTRA RETURN PICKUP POD.xlsx"


def pod_sheet(dest: Path) -> bool:
    """AGENT WORK/RETURN PODS/MYNTRA RETURN PICKUP POD.xlsx into dest; False when it is not there."""
    from ..core.drive import agent_folder
    folder = agent_folder(POD_FOLDER)
    return bool(folder and folder.download(POD_FILE, dest / POD_FILE))


def hand_inputs(folder: DriveFolder, dest: Path) -> list[str]:
    """From Drive SPF/MYNTRA/input: the files still dropped by hand (tickets, payments, manual
    returns, legacy master). The portal report folders are fetched fresh instead, the courier POD
    sheet comes from AGENT WORK (pod_sheet)."""
    src = folder.subfolder("input")
    if not src:
        return []
    got = []
    for name, item in src.children().items():
        if item["mimeType"] != DriveFolder.FOLDER:
            continue
        sub = DriveFolder(item["id"], folder.http)
        if name in ACCOUNTS:
            for fname, f in sub.children().items():     # Ticket1 / payment files at the account root
                if f["mimeType"] != DriveFolder.FOLDER and fname.lower().endswith((".xlsx", ".csv")):
                    sub.download(fname, dest / name / fname)
                    got.append(f"{name}/{fname}")
        elif name in ("MANUAL RETURN", "LEGACY MASTER"):
            for p in sub.download_all(dest / name):
                got.append(f"{name}/{p.name}")
    return got


# ------------------------------------------------------------------ OMSGuru (after the ERP, before the manual sheet)

def _num(v):
    try:
        return float(v) if v not in (None, "") else None
    except (TypeError, ValueError):
        return None


def final_status(r: dict) -> str:
    """FINAL RETURN STATUS as the master's formula computes it (engine.build_formulas)."""
    from .engine import SPF_ACCEPTED_STATUSES
    if str(r.get("SPF PAID") or "").strip():
        return "SPF Paid"
    if (str(r.get("STATUS") or "").strip().upper() in SPF_ACCEPTED_STATUSES
            and str(r.get("TICKET ID") or "").strip()):
        return "SPF Accepted"
    oms, man = str(r.get("OMSGURU STATUS") or "").upper(), str(r.get("MANUAL RETURN STATUS") or "").upper()
    if "RECEIVED" in oms or "RECEIVED" in man or "PICKUP NOT DONE" in man:
        return "Return Received"
    if (_num(r.get("ORDER SETTLEMENT")) is not None and not str(r.get("RETURN DEBIT") or "").strip()
            and not str(r.get("RETURN CHARGE") or "").strip()):
        return "Payment Received"
    return ""


def resolved(r: dict) -> bool:
    """True when the return needs no claim: received, or SPF paid / accepted. "Payment Received"
    (the order was paid out, no return debit yet) is no return result: such a return is still
    checked in OMSGuru, claimed and disputed (owner, 24 Nov 2026)."""
    return final_status(r) not in ("", "Payment Received")


def not_worked(r: dict) -> bool:
    """SJIT and FBM orders are not worked for SPF (engine.NOT_WORKED_MODELS)."""
    from .engine import NOT_WORKED_MODELS
    return str(r.get("model") or "").strip().upper() in NOT_WORKED_MODELS


def missing_order_months(path: Path, today: date) -> dict[str, list[tuple[date, date]]]:
    """Account -> calendar months of order reports still needed: for every worked return with no
    ORDER AMOUNT, the months from MYNTRA_SPF_ORDER_LOOKBACK days (default 45) before it was
    created up to its creation. Months the daily order window already covers are left out."""
    from openpyxl import load_workbook
    from .engine import master_rows
    lookback = timedelta(days=num("MYNTRA_SPF_ORDER_LOOKBACK", 45))
    daily_from = today - timedelta(days=num("MYNTRA_SPF_ORDER_DAYS", 60))
    yesterday = today - timedelta(days=1)
    wb = load_workbook(path, read_only=True)
    out = {}
    for name in ACCOUNTS:
        months = set()
        for r in master_rows(wb, name):
            if not_worked(r) or _num(r.get("ORDER AMOUNT")) is not None:
                continue
            created = r.get("return_created_date")
            if not hasattr(created, "date"):
                continue
            m, last = (created.date() - lookback).replace(day=1), created.date().replace(day=1)
            while m <= last:
                months.add(m)
                m = (m + timedelta(days=32)).replace(day=1)
        ranges = []
        for m in sorted(months):
            if m < daily_from:               # the daily window covers the rest
                end = min((m + timedelta(days=32)).replace(day=1) - timedelta(days=1), yesterday)
                ranges.append((m, end))
        if ranges:
            out[name] = ranges
    return out


def claim_status(r: dict, age) -> str:
    """CLAIM STATUS as the master's formula computes it (SPF POLICY v5)."""
    if str(r.get("TICKET ID") or "").strip():
        return "CLAIM DONE"
    if not_worked(r) or age is None or resolved(r):
        return "NON ELIGIBLE"
    if r.get("deliver_to_seller_date"):
        return "ELIGIBLE" if age <= 7 else "EXPIRED"
    return "UPCOMING CLAIM" if age < 60 else "ELIGIBLE" if age <= 120 else "EXPIRED"


AGE_BUCKETS = ((30, "0-30"), (60, "31-60"), (120, "61-120"), (None, "120+"))


def master_stats(path: Path, today: date, months: int = 6) -> dict:
    """Dashboard numbers of the master (SJIT / FBM rows only counted as not_worked), per account
    and in total: final status, where the
    received ones were found, claim status with order value, open returns by age, and returns
    per month (last `months`). Same rules as the master's own formulas."""
    from openpyxl import load_workbook
    from .engine import master_rows
    wb = load_workbook(path, read_only=True)
    first_month = (today.replace(day=1) - timedelta(days=31 * (months - 1))).strftime("%Y-%m")
    out = {}
    for name in ACCOUNTS:
        a = {"rows": 0, "final": {}, "received_by": {"ERP": 0, "OMSGuru": 0, "Manual": 0},
             "claims": {}, "open_age": {label: {"count": 0, "value": 0.0} for _, label in AGE_BUCKETS},
             "months": {}}
        for r in master_rows(wb, name):
            if not_worked(r):
                a["not_worked"] = a.get("not_worked", 0) + 1
                continue
            a["rows"] += 1
            final = final_status(r) or "Open"
            a["final"][final] = a["final"].get(final, 0) + 1
            if final == "Return Received":
                oms = str(r.get("OMSGURU STATUS") or "").upper()
                src = "ERP" if "ERP" in oms else "OMSGuru" if "RECEIVED" in oms else "Manual"
                a["received_by"][src] += 1
            start = r.get("deliver_to_seller_date") or r.get("return_created_date")
            age = max(0, (today - start.date()).days) if hasattr(start, "date") else None
            value = _num(r.get("ORDER AMOUNT")) or 0.0
            claim = claim_status(r, age)
            c = a["claims"].setdefault(claim, {"count": 0, "value": 0.0, "valued": 0})
            c["count"] += 1
            c["value"] += value
            c["valued"] += value > 0          # rows whose ORDER AMOUNT is known
            if final == "Open" and age is not None:
                label = next(lb for lim, lb in AGE_BUCKETS if lim is None or age <= lim)
                a["open_age"][label]["count"] += 1
                a["open_age"][label]["value"] += value
            created = r.get("return_created_date")
            if hasattr(created, "strftime"):
                m = created.strftime("%Y-%m")
                if m >= first_month:
                    mm = a["months"].setdefault(m, {"returns": 0, "open": 0, "received": 0})
                    mm["returns"] += 1
                    mm["open"] += final == "Open"
                    mm["received"] += final == "Return Received"
        for c in a["claims"].values():
            c["value"] = round(c["value"])
        for b in a["open_age"].values():
            b["value"] = round(b["value"])
        a["months"] = [{"month": k, **v} for k, v in sorted(a["months"].items())]
        out[name] = a
    return out


def oldest_open(path: Path) -> dict[str, date]:
    """account -> the created day of its oldest return still open (FINAL RETURN STATUS blank,
    account and in-transit sheets): payments are downloaded from there, so no payout is missed."""
    from openpyxl import load_workbook
    from .engine import master_rows
    wb = load_workbook(path, read_only=True)
    out = {}
    for name in ACCOUNTS:
        for r in master_rows(wb, name):
            if final_status(r) or not_worked(r):
                continue
            created = r.get("return_created_date")
            created = created.date() if hasattr(created, "date") else None
            if created and (name not in out or created < out[name]):
                out[name] = created
    wb.close()
    return out


def open_returns(path: Path, since: date) -> dict[tuple, dict]:
    """(order_line_id, return_id) -> lookup terms for every row not resolved yet (FINAL RETURN
    STATUS blank or Payment Received), created since `since`. Only these are looked up in OMSGuru."""
    from openpyxl import load_workbook
    from .engine import master_rows, norm
    wb = load_workbook(path, read_only=True)
    out = {}
    for name in ACCOUNTS:      # the account sheets and the RETURN IN TRANSIT sheet
        for r in master_rows(wb, name):
            if resolved(r) or not_worked(r):
                continue
            created = r.get("return_created_date")
            created = created.date() if hasattr(created, "date") else None
            if created is None or created < since:
                continue
            out[(norm(r.get("order_line_id")), norm(r.get("return_id")))] = {
                "forward_awb": str(r.get("forward_tracking_number") or "").strip(),
                "return_awb": str(r.get("return_tracking_number") or "").strip(),
                "order_id": str(r.get("STORE ORDER ID") or "").strip(), "sku": "",
            }
    return out


def oms_statuses(wanted: dict[tuple, dict], notes: list[str], unread: set[tuple]) -> dict[tuple, str]:
    """OMSGuru status of each open return: "Return Received OMSGuru" when the warehouse logged
    it in OMSGuru, else its current return status. The Myntra master has no SKU, so an order is
    matched on its AWBs / store order id and any returned item of it counts. unread gets the keys
    of the returns whose lookup failed."""
    from ..portals.omsguru_returns import ReturnLookup

    class MyntraLookup(ReturnLookup):
        def lookup(self, ret):
            ids = []
            for term, kind in ((ret["forward_awb"], "AWB"), (ret["return_awb"], "AWB"), (ret["order_id"], "order")):
                if term:
                    ids = self.search(term, kind)
                    if ids:
                        break
            status = ""
            for oid in ids:
                items, order = self.order(oid)
                for item in items:
                    if item["log"]:
                        return {"status": "Return Received OMSGuru", "received_row": True}
                    status = status or item["status"] or order["latest"]
            return {"status": status, "received_row": None} if ids else None

    if not wanted:
        return {}
    client = MyntraLookup.from_env()
    keys = list(wanted)
    found, failed = client.lookup_many([dict(wanted[k], key=k) for k in keys])
    if failed:
        unread.update(ret["key"] for ret in failed)
        notes.append(f"OMSGuru: {len(failed)} of {len(keys)} lookups failed: no SPF claim on those returns today")
    return {ret["key"]: res["status"] for ret, res in found if res.get("status")}


def raise_due_claims(work: Path, today: date, ticketed: dict[str, set[str]], oms: dict,
                     notes: list[str], details: dict | None = None, paused: list[str] | None = None,
                     unread: set[tuple] = frozenset(), sjit: dict[str, list[dict]] | None = None,
                     sjit_out: dict[str, dict] | None = None, post: Posting = Posting()) -> list[str]:
    """SPF claims due today per account (tickets.candidates), raised when post.claims (MYNTRA_SPF_TICKETS),
    else only counted. Accounts whose portal reports or tickets could not be read are skipped. paused:
    sources not read, so a received return could look lost: no claim at all, as in AJIO SPF. unread:
    returns whose OMSGuru lookup failed, not claimed. sjit: account -> its SJIT tickets (accounts whose SJIT
    claims were read): their SJIT / FBM in-transit claims, raised when post.sjit; sjit_out
    (when given): account -> {reasons: core id -> why not a candidate, results: raise_sjit_claims' results},
    for the SJIT master. The lines for the report; they also go to notes."""
    if paused:
        line = f"SPF claims not raised today: {', '.join(paused)} not read"
        log.warning(line)
        notes.insert(0, line)
        return []
    from ..return_analysis.sources import myntra_portal
    from ..portals import myntra as mp
    received = {k for k, v in oms.items() if "RECEIVED" in str(v).upper()}
    blocked: dict[str, set[str]] = {}
    transit: dict[str, set[str]] = {}       # SJIT claims only on returns still in transit
    try:
        due = tickets.candidates(work / MASTER_NAME, today, ticketed, received | set(unread), blocked, transit)
    except Exception as exc:  # noqa: BLE001 - the master still goes out
        log.exception("SPF claims not worked out")
        notes.append(f"SPF claims not worked out: {str(exc)[:100]}")
        return []
    live = post.claims
    lines: list[str] = []
    _record("due", due)
    for account in ACCOUNTS:
        if account not in ticketed:
            continue
        wanted = due.get(account) or {}
        if not any(wanted.values()):
            continue
        try:
            portal = myntra_portal(account) if live else None
            lines += tickets.raise_claims(portal, account, wanted, work / "input", live,
                                          seller=mp.ACCOUNTS.get(account),
                                          details=None if details is None else details.setdefault(account, []))
            if portal:
                mp.save_to_worker(env, portal.cookies(), account)
        except Exception as exc:  # noqa: BLE001 - the other accounts still go
            log.exception("%s SPF claims failed", account)
            lines.append(f"{account} SPF claims failed: {str(exc)[:80]}")
    sjit_live = post.sjit
    from . import sjit_master
    try:
        seen = sjit_master.previous_items(work)
    except Exception as exc:  # noqa: BLE001 - today's report items still go
        log.exception("previous SJIT master not read")
        lines.append(f"SJIT: items of the previous SJIT master not read, today's report only: {str(exc)[:80]}")
        seen = {}
    for account, sjit_tickets in (sjit or {}).items():
        try:
            claimed = tickets.sjit_ticketed(sjit_tickets)
            master = blocked.get(account, set()) | ticketed.get(account, set())
            items = tickets.sjit_returns(work / "sjit" / account)
            known = {r["core_item_id"] for r in items}
            items += [r for r in seen.get(account, []) if r["core_item_id"] not in known]
            moving = transit.get(account, set())
            try:
                lines += tickets.sjit_tat_disputes(myntra_portal(account), account, sjit_tickets,
                                                   post.disputes, today)
            except Exception as exc:  # noqa: BLE001 - the new claims still go
                log.exception("%s SJIT disputes failed", account)
                lines.append(f"{account} SJIT disputes failed: {str(exc)[:80]}")
            out = {"reasons": {r["core_item_id"]: tickets.sjit_reason(r, today, claimed, master, moving)
                               for r in items},
                   "results": {}}
            if sjit_out is not None:
                sjit_out[account] = out
            rows = [r for r in items if not out["reasons"][r["core_item_id"]]]
            if not rows:
                continue
            portal = myntra_portal(account)          # the items are checked on the portal even when only counted
            lines += tickets.raise_sjit_claims(portal, account, rows, sjit_live, out["results"])
            mp.save_to_worker(env, portal.cookies(), account)
        except Exception as exc:  # noqa: BLE001 - the other accounts still go
            log.exception("%s SJIT SPF claims failed", account)
            lines.append(f"{account} SJIT SPF claims failed: {str(exc)[:80]}")
    if not lines:
        lines = ["SPF claims: none due today"]
    _record("claim_lines", lines)
    _record("sjit_out", sjit_out)
    for line in lines:
        log.info(line)
    notes[:0] = lines
    return [line for line in lines if " raised (" in line]


def dispute_rejected(work: Path, today: date, oms: dict, notes: list[str], details: dict,
                     paused: list[str] | None = None, unread: set[tuple] = frozenset(),
                     post: Posting = Posting()) -> bool:
    """Disputes on rejected claims of returns still not received (tickets.disputes), opened when
    post.disputes (MYNTRA_SPF_DISPUTE), else counted; "not picked by Myntra" rejections by the courier's tracking
    (tickets.check_pickups). Never when a source was not read: a received return could look lost.
    True when a TICKETS row got a PICKUP CHECK (the master is then built again)."""
    if paused:
        return False
    from ..return_analysis.sources import myntra_portal
    from ..portals import myntra as mp
    from .tickets import PICKUP_CHECK
    received = {k for k, v in oms.items() if "RECEIVED" in str(v).upper()}
    live = post.disputes
    try:
        due, pick = tickets.disputes(work / MASTER_NAME, today, details, received | set(unread))
    except Exception as exc:  # noqa: BLE001 - the master still goes out
        log.exception("SPF disputes not worked out")
        notes.append(f"SPF disputes not worked out: {str(exc)[:100]}")
        return False
    marked = False
    _record("disputes", {"due": due, "pick": {a: [d.get("TICKET ID") for d in rows] for a, rows in pick.items()}})
    for account in dict.fromkeys([*due, *pick]):
        try:
            # the pickup check reads the claim (its AWB) even when disputes are off
            portal = myntra_portal(account) if live or pick.get(account) else None
            if due.get(account):
                notes[:0] = tickets.open_disputes(portal, account, due[account], live)
            if pick.get(account):
                notes[:0] = tickets.check_pickups(portal, account, pick[account], live)
                marked = marked or any(d.get(PICKUP_CHECK) for d in pick[account])
            if portal:
                mp.save_to_worker(env, portal.cookies(), account)
        except Exception as exc:  # noqa: BLE001 - the other accounts still go
            log.exception("%s SPF disputes failed", account)
            notes.append(f"{account} SPF disputes failed: {str(exc)[:80]}")
    return marked


def run_engine(work: Path, oms: dict | None = None, details: dict | None = None) -> None:
    """The engine's main() inside the work folder, with OMSGuru results when given and the
    TICKETS sheet's rows (account -> rows, one per ticket id)."""
    import importlib
    os.environ["MYNTRA_SPF_DIR"] = str(work)
    from . import engine
    engine = importlib.reload(engine)             # picks up MYNTRA_SPF_DIR
    engine.backup = lambda: None                  # Drive keeps the versions
    engine.OMS_RESULTS = oms or {}
    engine.TICKET_DETAILS = list({d["TICKET ID"]: d for rows in (details or {}).values() for d in rows}.values())
    _shadow(engine)
    # young in-transit returns stay off the sheets (parked on a hidden sheet until 60 days)
    argv, sys.argv = sys.argv, ["myntra_spf", "--in-transit", "n"]
    try:
        engine.main()
    finally:
        sys.argv = argv


# The fields engine.row_values and the summary read off a row (rust/docs/myntra.md).
SHADOW_FIELDS = ("order_line_id", "return_created_date", "deliver_to_seller_date", "SPF PAID", "TICKET ID", "STATUS", "OMSGURU STATUS",
                 "MANUAL RETURN STATUS", "ORDER SETTLEMENT", "RETURN DEBIT", "RETURN CHARGE", "status", "type",
                 "return_tracking_number", "model", "ORDER AMOUNT")


def _typed(v):
    """A cell for the Rust shadow with its Python type: [kind, value] (a text that reads like a date stays text)."""
    from datetime import datetime
    if v is None:
        return None
    if isinstance(v, datetime):
        return ["datetime", v.strftime("%Y-%m-%d %H:%M:%S.%f")]
    if isinstance(v, date):
        return ["date", v.isoformat()]
    if isinstance(v, bool):
        return ["bool", v]
    if isinstance(v, (int, float)):
        return ["int" if isinstance(v, int) else "float", v]
    return ["str", str(v)]


def _today() -> date:
    """The day engine.row_values counts AGE to."""
    return date.today()


def _shadow(engine) -> None:
    """Rust shadow (rust/docs/myntra.md): every master row's inputs with the formula values Python saved with it
    (engine.row_values) and the SUMMARY sheet's cells, recorded as the engine writes them. A run that writes the
    master again (upload_master) records the last one."""
    rec = myntra_shadow.rec(BOT)
    if not rec.on:
        return
    write_master, write_summary, put = engine.write_master, engine.write_summary, engine.put

    def master(data):
        rec.put("today", _today())
        # the order lines before engine.drop_duplicates
        rec.put("before", [[name, sheet, [_typed(r.get("order_line_id")) for r in of.get(name, [])]]
                           for sheet, of in (("account", data), ("in transit", engine.PARKED)) for name in engine.SHEETS])
        out = write_master(data)
        rec.put("rows", [[name, sheet, [[[_typed(r.get(h)) for h in SHADOW_FIELDS],
                                         [_typed(r.get(h)) for h in engine.FORMULA_COLS],
                                         sorted(r.get("_locked") or ()),
                                         [_typed(r["_calc"][h]) for h in engine.FORMULA_COLS]] for r in rows]]
                         for sheet, of in (("account", data), ("in transit", engine.PARKED))
                         for name in engine.SHEETS for rows in [of.get(name, [])]])
        return out

    def summary(wb, f, data, title, cols, by_day):
        cells = []

        def cell(ws, row, col, v, fmt=None, value=0):
            cells.append([row, col, value if isinstance(v, str) and v.startswith("=") else _typed(v)])
            return put(ws, row, col, v, fmt, value)
        engine.put = cell
        try:
            out = write_summary(wb, f, data, title, cols, by_day)
        finally:
            engine.put = put
        rec.put("summary", {"title": title, "by_day": by_day, "columns": [c[0] for c in cols], "cells": cells})
        return out

    engine.write_master, engine.write_summary = master, summary


def _files(folder: Path) -> set[Path]:
    """Every file under folder, relative to it."""
    return {p.relative_to(folder) for p in folder.rglob("*") if p.is_file()}


def upload_master(master: DriveFile, work: Path, oms: dict, details: dict,
                  notes: list[str], tries: int = 3) -> None:
    """The new master onto Drive. When someone saved the master on Drive during the run, their
    version is downloaded and the engine runs again on it with the inputs as fetched (plus the
    ticket files of the claims raised in this run, in claim_files/), so their edits are kept; no
    portal fetch and no claim is repeated."""
    from ..core.drive import DriveConflict
    inp = work / "input"
    for attempt in range(1, tries + 1):
        try:
            master.upload(work / MASTER_NAME)
            return
        except DriveConflict as exc:
            if attempt == tries:
                raise
            log.warning("%s Rebuilding on the newer master (try %d).", exc, attempt + 1)
        if attempt == 1:
            notes.append("Master saved on Drive during the run: rebuilt on that version, edits kept")
        master.download(work / MASTER_NAME, need_edit=True)
        shutil.rmtree(inp)
        shutil.copytree(work / "input_fetched", inp)
        if (work / "claim_files").exists():
            shutil.copytree(work / "claim_files", inp, dirs_exist_ok=True)
        run_engine(work, oms, details)


def upload_data(folder, work: Path, notes: list[str]) -> None:
    """The bot's data file (TICKETS, INPUT LOG) back to AGENT WORK/SPF CLAIMS; a failure is named, the master
    is already out (the next run then reads the older data file and reads the claims again)."""
    from ..core.drive import XLSX
    if not folder or not (work / DATA_NAME).exists():
        return
    try:
        folder.put(work / DATA_NAME, XLSX)
    except Exception as exc:  # noqa: BLE001
        log.exception("%s not uploaded", DATA_NAME)
        notes.append(f"{DATA_NAME} not uploaded: {str(exc)[:100]}")


# ------------------------------------------------------------------ run

def _record(key: str, value) -> None:
    """One more value for the Rust run's rehearsal (rust/docs/production.md), when the shadow records."""
    rec = myntra_shadow.rec(BOT)
    if rec.on:
        rec.put(key, value)


def _snapshot(src: Path, name: str) -> None:
    """A copy of what this run read (the master and data file as downloaded, input/ as fetched, the SJIT reports,
    the previous SJIT master, the ticket files of the claims raised) for the Rust run's rehearsal, which builds on
    exactly these inputs: output/shadow/myntra-spf/work (inside the run's encrypted output)."""
    rec = myntra_shadow.rec(BOT)
    if not rec.on or not src.exists():
        return
    try:
        from ...core.paths import output_root
        dest = output_root() / "shadow" / BOT / "work" / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        if src.is_dir():
            shutil.copytree(src, dest, dirs_exist_ok=True)
        else:
            shutil.copy2(src, dest)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Rehearsal snapshot %s not saved: %s", name, exc)


def run(args) -> int:
    if args.request:
        return _run(args)
    with myntra_shadow.recording(BOT):
        return _run(args)


def _run(args) -> int:
    if args.request:
        for line in request_reports(date.today()):
            log.info(line)
        return 0
    if not env("MYNTRA_SPF_FOLDER_ID"):
        raise RuntimeError("MYNTRA_SPF_FOLDER_ID (Drive folder SPF/MYNTRA) not set")
    from ..core.drive import SPF_CLAIMS, agent_folder, spf_master
    folder = DriveFolder(env("MYNTRA_SPF_FOLDER_ID"))      # the hand inputs (input/)
    master = spf_master(MASTER_NAME)                         # AGENT WORK/SPF CLAIMS
    post = Posting.decide(test_run=args.no_upload)           # the one decision of what may be posted
    log.info("Posting on the portal: %s", post)
    work = Path(tempfile.mkdtemp(prefix="myntra_spf_"))
    inp = work / "input"
    master.download(work / MASTER_NAME, need_edit=not args.no_upload)
    notes: list[str] = []
    data_folder = agent_folder(SPF_CLAIMS)
    if data_folder and not data_folder.download(DATA_NAME, work / DATA_NAME):
        log.info("%s not on Drive yet: TICKETS / INPUT LOG read from the master once", DATA_NAME)
    _snapshot(work / MASTER_NAME, MASTER_NAME)
    _snapshot(work / DATA_NAME, DATA_NAME)
    log.info("Hand inputs from Drive: %s", hand_inputs(folder, inp))
    try:
        pod_ok = pod_sheet(inp)
    except Exception:  # noqa: BLE001 - named below, no claim or dispute without it
        log.exception("POD sheet not read")
        pod_ok = False
    if not pod_ok:
        notes.append(f"POD sheet AGENT WORK/{POD_FOLDER}/{POD_FILE} not read")

    today = date.today()
    try:
        old_orders = missing_order_months(work / MASTER_NAME, today)
        for a, ranges in old_orders.items():
            log.info("%s: returns without ORDER AMOUNT need order reports of %s", a,
                     ", ".join(f"{s:%b %Y}" for s, _ in ranges))
    except Exception:  # noqa: BLE001 - the daily reports still run
        log.exception("Months of missing order amounts not worked out")
        old_orders = {}
    ticketed: dict[str, set[str]] = {}
    sjit: dict[str, list[dict]] = {}
    try:
        cached = tickets.read_details(work / MASTER_NAME)
    except Exception:  # noqa: BLE001 - every recent claim is read again then
        log.exception("Previous TICKETS sheet not read")
        cached = {}
    details: dict[str, list[dict]] = {}
    try:
        pay_from = oldest_open(work / MASTER_NAME)
        log.info("Payments downloaded from the oldest open return: %s", pay_from)
    except Exception:  # noqa: BLE001 - the fixed window then
        log.exception("Oldest open return not worked out")
        pay_from = {}
    tasks = {a: (fetch_account, (a, today, inp / a, notes, old_orders.get(a), ticketed, cached, details,
                                 pay_from.get(a), sjit, post))
             for a in ACCOUNTS}
    with ThreadPoolExecutor(max_workers=len(tasks) + 1) as pool:
        futures = {name: pool.submit(fn, *a) for name, (fn, a) in tasks.items()}
        erp = pool.submit(fetch_erp, inp)
    for name, fut in futures.items():
        try:
            fut.result()
        except Exception as exc:  # noqa: BLE001 - the master is still rebuilt from the rest
            log.exception("Myntra %s reports failed", name)
            notes.append(f"Myntra {name} reports not fetched, no SPF claim for it today: {str(exc)[:100]}")
            ticketed.pop(name, None)
            sjit.pop(name, None)
    paused: list[str] = [] if pod_ok else ["POD sheet"]   # a returned parcel could look lost without it
    try:
        log.info("ERP: %s", erp.result())
    except Exception as exc:  # noqa: BLE001
        log.exception("ERP reports failed")
        notes.append(f"ERP GRN / dispatch not read: {str(exc)[:100]}")
        paused.append("ERP")

    # the engine deletes the inputs it has used: kept as fetched, for a rebuild on a newer master
    inp.mkdir(parents=True, exist_ok=True)
    shutil.copytree(inp, work / "input_fetched")
    _snapshot(inp, "input")
    _record("fetch_notes", list(notes))
    _record("paused", list(paused))
    _record("ticketed", {a: sorted(v) for a, v in ticketed.items()})
    _record("sjit_tickets", sjit)
    _record("details_read", {a: [dict(d) for d in rows] for a, rows in details.items()})
    # 1) ERP (GRN) and the manual sheet: the engine's own run, in the work folder
    run_engine(work, details=details)
    after_engine = _files(inp)
    # 2) OMSGuru for the rows still without a final status, then the engine again with them
    unread: set[tuple] = set()
    try:
        since = today - timedelta(days=num("MYNTRA_SPF_OMS_DAYS", 180))
        wanted = open_returns(work / MASTER_NAME, since)
        log.info("OMSGuru: %d returns with a blank final status since %s", len(wanted), since)
        _record("wanted", sorted([list(k) for k in wanted]))
        oms = oms_statuses(wanted, notes, unread)
        _record("oms", sorted([[k[0], k[1], v] for k, v in oms.items()]))
        _record("unread", sorted([list(k) for k in unread]))
        received = sum(1 for v in oms.values() if "RECEIVED" in v.upper())
        log.info("OMSGuru: %d statuses, %d received", len(oms), received)
        notes.insert(0, f"OMSGuru checked {len(wanted)} open returns: {received} received")
    except Exception as exc:  # noqa: BLE001 - the ERP / manual result still stands
        log.exception("OMSGuru check failed")
        notes.append(f"OMSGuru not checked: {str(exc)[:100]}")
        oms = {}
        paused.append("OMSGuru")
    # 3) SPF claims due today (policy timelines), raised on the portal; shown in the master at once
    sjit_out: dict[str, dict] = {}
    claims = raise_due_claims(work, today, ticketed, oms, notes, details, paused, unread, sjit, sjit_out, post)
    before_disputes = len(notes)
    marked = dispute_rejected(work, today, oms, notes, details, paused, unread, post)
    _record("dispute_lines", notes[:len(notes) - before_disputes])
    for p in _files(inp) - after_engine:          # ticket files of these claims, for a rebuild
        (work / "claim_files" / p).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(inp / p, work / "claim_files" / p)
    _snapshot(work / "claim_files", "claim_files")
    _snapshot(work / "sjit", "sjit")
    _record("details_after", {a: [dict(d) for d in rows] for a, rows in details.items()})
    _record("marked", bool(marked))
    if oms or claims or marked:
        run_engine(work, oms, details)
    # the SJIT / FBM returns and claims: their own file, laid out like the PPMP master (owner, 25 Nov 2026), from
    # its final SJIT / FBM rows
    from . import sjit_master
    sjit_master.publish(work, today, sjit, sjit_out, notes, upload=not args.no_upload,
                        why_not=f"{', '.join(paused)} not read" if paused else "", ppmp=work / MASTER_NAME)
    _snapshot(work / "previous_sjit", "previous_sjit")
    waiting = {a: sum(d.get("NEEDS OUR REPLY") == "YES" for d in rows) for a, rows in details.items()}
    if any(waiting.values()):
        notes.insert(0, "SPF claims awaiting our response (TICKETS in MYNTRA SPF BOT DATA): "
                     + ", ".join(f"{a} {n}" for a, n in waiting.items() if n))
    out = output_dir("myntra_spf")
    shutil.copy2(work / MASTER_NAME, out / MASTER_NAME)
    if (work / DATA_NAME).exists():
        shutil.copy2(work / DATA_NAME, out / DATA_NAME)
    if args.no_upload:
        notes.append("not uploaded to Drive (test run): output/myntra_spf; nothing posted on the portal")
    else:
        upload_master(master, work, oms, details, notes)
        upload_data(data_folder, work, notes)
    text = summary_text(work / MASTER_NAME, notes)
    _record("notes", list(notes))
    _record("text", text)
    print(text) if args.no_telegram else telegram.send(text)
    try:
        accounts = master_stats(work / MASTER_NAME, today)
    except Exception:  # noqa: BLE001 - the master is out; the dashboard only misses details
        log.exception("Master numbers for the dashboard failed")
        accounts = {}
    _record("dashboard", accounts)
    dashboard.publish("myntra_spf", {"day": today, "notes": notes, "accounts": accounts})
    return 0


def summary_text(path: Path, notes: list[str]) -> str:
    """Rows per account sheet of the new master."""
    from openpyxl import load_workbook
    wb = load_workbook(path, read_only=True)
    lines = [f"{'Account':<8}{'Rows':>8}"]
    for name in ACCOUNTS:
        if name in wb.sheetnames:
            lines.append(f"{name:<8}{max(wb[name].max_row - 2, 0):>8}")
    out = ["🧾 <b>Myntra SPF master updated</b>", "<i>returns, tickets, payouts, ERP receipts</i>", "",
           "<pre>" + telegram.esc("\n".join(lines)) + "</pre>", "",
           "📁 Drive: AGENT WORK / SPF CLAIMS / MYNTRA SPF MASTER.xlsx"]
    if notes:
        out += ["", "⚠️ <b>Notes</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    return "\n".join(out)


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py myntra-spf", description="Myntra SPF master")
    p.add_argument("--request", action="store_true",
                   help="only ask Myntra for the returns and delivery reports (the 7 AM run)")
    p.add_argument("--no-upload", action="store_true", help="keep the master in output/myntra_spf only (test run)")
    p.add_argument("--no-telegram", action="store_true", help="print the summary instead of sending it")
    return run_bot("Myntra SPF master", p, run, argv, key="myntra_spf")
