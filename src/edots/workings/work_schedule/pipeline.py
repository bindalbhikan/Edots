"""Agent work schedule: Drive AGENT WORK/AGENT REPORT WORK SCHEDULE REPORT.xlsx.

SCHEDULE: every scheduled bot task, portal A to Z then task A to Z, with filter buttons (SR, PORTAL,
TASK NAME, TIME, DAILY/WEEKLY, WORK = what it does),
the same list as SCHEDULE in worker/src/worker.js. One sheet a month (OCT-26): the same columns, a
column per day of the month and WORK last, with a check box on the days the task is due: ☑ once the task's GitHub workflow ran
successfully for that slot, ☐ while it has not (red once the day is over).

Filled from the GitHub Actions run history, not by the bots themselves: agent-watch.yml (its schedule job) runs after
every bot run (workflow_run) and rebuilds this month's sheet (and last month's, for the runs after
midnight) from the successful runs (no box before a workflow's first run: the task did not exist yet), so the bots never write the file at the same time and a missed
update is caught by the next one. A run counts for the latest slot of its workflow at or before
its start, up to SLOT_HOURS (12) later (a re-run by hand after a failure counts too).
"""
from __future__ import annotations

import argparse
import logging
import subprocess
import tempfile
from dataclasses import dataclass, replace
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path

import httpx

from edots.core import http
from edots.core.retry import backoff, retry_call

from ..core.app import run_bot
from ..core.config import env, num

log = logging.getLogger("bindal.work_schedule")

WORKBOOK = "AGENT REPORT WORK SCHEDULE REPORT.xlsx"
IST = timezone(timedelta(hours=5, minutes=30))
DONE, DUE = "☑", "☐"
COLUMNS = ["SR", "PORTAL", "TASK NAME", "TIME", "DAILY/WEEKLY"]   # then the days, then WORK
DAYS = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"]


@dataclass(frozen=True)
class Task:
    name: str
    workflow: str                     # .github/workflows/<file>
    slots: tuple[int, ...]            # IST minutes after the day's midnight (past 1440 = next day)
    every: str                        # the DAILY/WEEKLY column
    weekdays: tuple[int, ...] = ()    # Python weekday(): 0 = Monday
    day: int = 0                      # day of the month
    days: tuple[int, ...] = ()        # days of the month (every few days)
    when: str = ""                    # the TIME column of a task with several slots
    changes: tuple[dict, ...] = ()    # shared schedule history, never applied retroactively
    # a time changed in the code: (first day of `slots`, the slots before that day), so the days before the
    # change keep the time the task really had (13 Dec 2026: moving stock-out to 10:30 marked Dec 1-13 not done)
    before: tuple[tuple[date, tuple[int, ...]], ...] = ()
    # a task taken out of the schedule: due only on the days before this one (15 Dec 2026: the 9:30 AM
    # Myntra daily reports run became part of the 9 AM reports batch); None = still scheduled
    until: date | None = None

    def due(self, d: date) -> bool:
        return ((self.until is None or d < self.until)
                and (not self.weekdays or d.weekday() in self.weekdays) and (not self.day or d.day == self.day)
                and (not self.days or d.day in self.days))

    def retired_by(self, d: date) -> bool:
        """Taken out of the schedule on or before day d (not listed on the SCHEDULE sheet any more)."""
        return self.until is not None and self.until <= d

    def slots_of_day(self, d: date) -> tuple[int, ...]:
        """The task's slots in the code on day d: an older time before a code change took effect."""
        for since, old in sorted(self.before):
            if d < since:
                return old
        return self.slots

    def slots_on(self, d: date) -> tuple[int, ...]:
        """The starts actually due while each schedule revision was active."""
        if not self.due(d):
            return ()
        slots = set()
        for original in self.slots_of_day(d):
            events = sorted((c for c in self.changes if c["origin"] == original
                             and (not c["day"] or c["day"] == d.day)), key=lambda c: (c["at"], c.get("revision", 0)))
            start, minute, enabled = datetime.min, original, True
            for change in [*events, {"at": datetime.max}]:
                candidate = datetime.combine(d, time()) + timedelta(minutes=minute)
                if enabled and start <= candidate < change["at"]:
                    slots.add(minute)
                if change["at"] == datetime.max:
                    break
                start, minute, enabled = change["at"], change["target"], change["enabled"]
        return tuple(sorted(slots))

    @property
    def time(self) -> str:
        if self.changes:
            return "Changed (app schedule)"
        if len(self.slots) > 1:
            return self.when or "every 3 hours, 6 AM - 3 AM"
        return datetime.combine(date.today(), time(self.slots[0] // 60, self.slots[0] % 60)).strftime(
            "%I:%M %p").lstrip("0")


def _at(h: int, m: int = 0) -> tuple[int, ...]:
    return (h * 60 + m,)


MON_SAT = (0, 1, 2, 3, 4, 5)
MOVED_14_DEC = date(2026, 12, 14)   # the 10 AM OMSGuru runs spaced out and the return analysis moved (13-14 Dec 2026)
# the 9 AM reports batch: it asks the portals for every report, the workings reading them start at 10 AM
MOVED_15_DEC = date(2026, 12, 15)
# SCHEDULE in worker/src/worker.js, by time of day (worker weekdays 0 = Sunday -> here 6)
TASKS = [
    Task("Return analysis report request", "returns.yml", _at(7), "MONTHLY (10th)", day=10),
    Task("Return analysis fresh report request", "returns.yml", _at(7), "MONTHLY (15th)", day=15),
    Task("AJIO SPF (tickets + replies)", "ajio-spf.yml", _at(10), "WEEKLY (WED, SAT)", weekdays=(2, 5),
         before=((MOVED_15_DEC, _at(9)),)),
    Task("AJIO SPF master + disputes due", "ajio-spf.yml", _at(10), "DAILY (not WED, SAT)", weekdays=(0, 1, 3, 4, 6),
         before=((MOVED_15_DEC, _at(9)),)),
    # since 15 Dec 2026 (owner, 14 Dec 2026): every report the workings read
    Task("Morning reports batch", "reports.yml", _at(9), "DAILY", before=((MOVED_15_DEC, ()),)),
    Task("AJIO Ads / TOT gap", "ajio-ads.yml", _at(9), "MONTHLY (3rd)", day=3),
    Task("Myntra monthly payment", "myntra-payment.yml", _at(9), "MONTHLY (3rd)", day=3),
    Task("AJIO Ads / TOT gap (if missed)", "ajio-ads.yml", _at(9), "MONTHLY (5th)", day=5),
    Task("Myntra monthly expense", "myntra-expense.yml", _at(9), "MONTHLY (7th)", day=7),
    # 9:30 AM until 14 Dec 2026; since 15 Dec part of the morning reports batch (by hand only on its own)
    Task("Myntra daily reports", "myntra-reports.yml", _at(9, 30), "DAILY (until 14 Dec 2026)", until=MOVED_15_DEC),
    Task("Morning report", "morning.yml", _at(10), "DAILY", before=((MOVED_15_DEC, _at(9, 30)),)),
    # owner, 14 Dec 2026; was 2:00 PM
    Task("Return analysis", "returns.yml", _at(9, 50), "MONTHLY (10th)", day=10, before=((MOVED_14_DEC, _at(14)),)),
    Task("Return analysis second try", "returns.yml", _at(13), "MONTHLY (15th)", day=15,
         before=((MOVED_14_DEC, _at(14)), (date(2026, 12, 16), _at(9, 50)))),   # 1 PM (owner, 15 Dec 2026)
    Task("Myntra SPF master", "myntra-spf.yml", _at(10), "DAILY"),
    # Myntra zero TD every 2 hours, 7 AM - 7 PM, Monday to Saturday
    *(Task("Myntra zero TD", "myntra-zero-td.yml", _at(h), "MON-SAT", weekdays=MON_SAT) for h in range(7, 20, 2)),
    # and one fixed run every day (Sunday too) at 10 AM
    Task("Myntra zero TD 10 AM", "myntra-zero-td.yml", _at(10), "DAILY"),
    Task("Myntra courier OTP", "myntra-otp.yml", _at(11), "DAILY"),
    Task("Myntra Ads report", "myntra-ads.yml", _at(11), "DAILY"),
    Task("Penalties and notices", "notices.yml", _at(11), "DAILY", before=((date(2026, 12, 25), ()),)),   # new (owner, 24 Dec 2026)
    Task("Stock-out alert", "stock.yml", _at(10, 30), "DAILY", before=((MOVED_14_DEC, _at(10)),)),
    Task("Stock update", "stock-update.yml", _at(10), "DAILY"),
    Task("Ready stock orders", "ready-stock-orders.yml", _at(10, 1), "DAILY", before=((MOVED_14_DEC, _at(10)),)),
    Task("Weekly review", "weekly.yml", _at(10, 15), "WEEKLY (MON)", weekdays=(0,)),
    Task("Myntra courier OTP retry", "myntra-otp.yml", _at(11, 40), "DAILY"),
    # new on 15 Dec 2026, the 14th of every month (owner); first scheduled run on 14 Jan 2027
    Task("Rating review master", "rating-review.yml", _at(9), "MONTHLY (14th)", day=14,
         before=((date(2026, 12, 16), ()),)),
    Task("Dead stock report", "deadstock.yml", _at(11), "MONTHLY (1st)", day=1),
    Task("Reorder list", "reorder.yml", _at(11), "WEEKLY (MON)", weekdays=(0,), before=((date(2026, 12, 25), ()),)),   # new on 25 Dec 2026
    # new (owner, 24 Dec 2026): made on the 7th, updated on the 8th after 3 PM
    Task("GST, TCS and TDS", "gst.yml", _at(11), "MONTHLY (7th)", day=7, before=((date(2026, 12, 25), ()),)),
    Task("GST, TCS and TDS update", "gst.yml", _at(15, 30), "MONTHLY (8th)", day=8, before=((date(2026, 12, 25), ()),)),
    Task("Monthly MIS", "mis.yml", _at(11), "MONTHLY (2nd)", day=2),
    Task("Portal reports", "portal-reports.yml", _at(11), "MONTHLY (2nd)", day=2),
    Task("Portal reports fresh", "portal-reports.yml", _at(11), "MONTHLY (15th)", day=15),
    Task("Portal sale report", "portal-sale.yml", _at(17, 30), "DAILY"),
    Task("Flipkart calculator", "flipkart-calc.yml", _at(7), "WEEKLY (MON)", weekdays=(0,)),
    Task("Login check", "login-check.yml", _at(8), "DAILY"),   # owner, 14 Dec 2026
    # Flipkart Final TP is manual and has no row in the automatic schedule.
    Task("Flipkart listing file", "flipkart-listing-file.yml", _at(11), "DAILY"),
    Task("Listing health", "listings.yml", _at(11, 30), "DAILY"),
    # new (owner, 24 Dec 2026)
    Task("Order reconciliation", "order-recon.yml", _at(11, 30), "DAILY", before=((date(2026, 12, 26), ()),)),
    Task("MasterSheet", "master-sheet.yml", _at(1), "DAILY"),
    Task("Myntra calculator", "myntra-calc.yml", _at(2), "DAILY"),
    Task("SLA warning", "sla.yml", _at(12), "DAILY"),
    Task("Claims to raise in time", "claims-due.yml", _at(12), "DAILY", before=((date(2026, 12, 25), ()),)),    # new (owner, 24 Dec 2026)
    Task("Orders master", "orders-master.yml", _at(13), "DAILY", before=((date(2026, 12, 25), ()),)),    # new (owner, 24 Dec 2026)
    Task("Myntra colour grouping", "myntra-grouping.yml", _at(12), "EVERY 3 DAYS", days=(1, 4, 7, 10, 13, 16, 19, 22, 25, 28)),
    Task("AJIO SLA reminder", "ajio-reminder.yml", _at(14, 30), "DAILY"),
    Task("SLA warning", "sla.yml", _at(15), "DAILY"),
    Task("Daily sale report", "sale.yml", _at(15, 30), "DAILY"),
    Task("Myntra VMS report", "vms.yml", _at(17, 30), "DAILY"),
    Task("AJIO TAT daily update", "ajio-tat.yml", _at(18), "DAILY"),
    Task("Flipkart TAT daily update", "flipkart-tat.yml", _at(18, 0), "DAILY"),
    # two steps of the same AJIO TAT run (ticked with it)
    Task("AJIO pickup tickets (courier-wise)", "ajio-tat.yml", _at(18), "DAILY"),
    Task("AJIO Seller Pickup Issue form", "ajio-tat.yml", _at(18), "DAILY"),
    Task("Label check", "labels.yml", _at(18), "DAILY"),
    Task("Myntra courier scorecard", "myntra-tat.yml", _at(18, 30), "DAILY"),
    Task("Bank match", "bank-match.yml", _at(19), "DAILY", before=((date(2026, 12, 25), ()),)),    # new (owner, 24 Dec 2026)
    Task("Ticket follow-up", "ticket-followup.yml", _at(20), "DAILY"),
    Task("ERP to OMSGuru returns", "erp-oms-return.yml", _at(20), "DAILY"),
    # new on 24 Dec 2026 (owner)
    Task("Return reconciliation", "return-recon.yml", _at(21), "DAILY", before=((date(2026, 12, 25), ()),)),
    Task("Myntra grouping status", "myntra-grouping.yml", _at(20), "DAILY"),
    Task("Evening summary", "evening.yml", _at(20), "DAILY"),
    Task("Returns SMS catch-up", "sms-catchup.yml", tuple(h * 60 for h in (9, 12, 15, 18, 21)), "DAILY (5 times)", when="every 3 hours, 9 AM - 9 PM"),
    Task("OMSGuru failed listing retry", "inv-retry.yml", _at(10, 15) + _at(15), "DAILY (2 times)", when="10:15 AM and 3:00 PM",
         before=((MOVED_14_DEC, _at(10) + _at(15)),)),
    Task("OMSGuru inventory push", "inv-push.yml", tuple(h * 60 for h in range(6, 28, 3)), "DAILY (8 times)"),
]
# the PORTAL column: the portal a task works on (by its workflow; a task of another portal than its
# workflow's by name); ALL CHANNELS = every channel together (OMSGuru / ERP / the sale report)
PORTAL_OF_WORKFLOW = {
    "ajio-spf.yml": "AJIO", "ajio-ads.yml": "AJIO", "ajio-tat.yml": "AJIO", "ajio-reminder.yml": "AJIO", "flipkart-tat.yml": "FLIPKART",
    "myntra-spf.yml": "MYNTRA", "myntra-otp.yml": "MYNTRA", "myntra-reports.yml": "MYNTRA",
    "myntra-zero-td.yml": "MYNTRA", "myntra-ads.yml": "MYNTRA", "myntra-payment.yml": "MYNTRA", "myntra-expense.yml": "MYNTRA", "myntra-tat.yml": "MYNTRA", "myntra-grouping.yml": "MYNTRA", "vms.yml": "MYNTRA", "inv-retry.yml": "OMSGURU", "stock-update.yml": "OMSGURU", "ready-stock-orders.yml": "OMSGURU", "inv-push.yml": "OMSGURU"}
PORTAL_OF_TASK: dict[str, str] = {}   # portal-reports.yml / returns.yml: ALL CHANNELS


def portal(t: Task) -> str:
    return PORTAL_OF_TASK.get(t.name) or PORTAL_OF_WORKFLOW.get(t.workflow, "ALL CHANNELS")


TASKS.sort(key=lambda t: (portal(t), t.name.upper(), t.slots[0]))   # the sheets list them portal A to Z, then task A to Z

# the WORK column: what each task does
WORK = {
    "Stock update": "OMSGuru ready stock rack: the last run's stock removed, then MASTER-SKU.xlsx added; both saved in AGENT WORK/STOCK UPDATE",
    "AJIO Ads / TOT gap": "AJIO statement: G4 ads amount vs TOT marketing charge per month, saved in Ajio Ads Gap Working",
    "AJIO Ads / TOT gap (if missed)": "Same AJIO Ads / TOT gap report, only if the 3rd did not save it",
    "AJIO SPF (tickets + replies)": "AJIO SPF master updated, SPF claim tickets raised and replies posted on AJIO",
    "AJIO SPF master + disputes due": "AJIO SPF master (returns, claims) updated, and the delivery-dispute tickets due on day 6 raised on AJIO (no replies)",
    "AJIO pickup tickets (courier-wise)": "One AJIO 'pickup not done' ticket per courier (its pending orders listed + Excel), never twice for an order; follow-up every 24 h",
    "AJIO Seller Pickup Issue form": "AJIO's Microsoft Form 'Seller Pickup Issue', once a day per courier still not picked up past its deadline",
    "AJIO SLA reminder": "AJIO orders due today and not processed yet, 30 minutes before the 3 PM SLA, on Telegram",
    "AJIO TAT daily update": "AJIO dispatch TAT master (processing / pickup on time), pickup pending list, courier pickup tickets",
    "Flipkart TAT daily update": "Flipkart dispatch TAT master (processing / Ekart pickup vs the SLA) in AGENT WORK/FLIPKART, sheet only: no ticket, no form",
    "Daily sale report": "Gross / return / cancel / net sale per channel into SALE REPORT.xlsx, Telegram day + month table",
    "Dead stock report": "Styles with stock but no sale in 90 days, and slow movers (Telegram)",
    "Reorder list": "What to make, in which size and how many pieces, from sale pace, stock and returns; saved in AGENT WORK/REORDER LIST (Telegram)",
    "GST, TCS and TDS": "Last month's taxable sale, returns, GST, TCS and TDS of every portal, in the owner's GST REPORT layout with a summary; saved in AGENT WORK/GST REPORT, the files still missing named (Telegram, dashboard)",
    "GST, TCS and TDS update": "The 7th's GST file made again with the files put on Drive since, replaced in AGENT WORK/GST REPORT (Telegram, dashboard)",
    "Evening summary": "Today's sale so far vs last week, orders still not ready to ship, today's bot runs (Telegram)",
    "Label check": "ERP label prints checked vs OMSGuru: labels printed for cancelled orders, missing prints (Telegram)",
    "Penalties and notices": "What every portal charged as a penalty, its announcements, and the ratings that fell (Telegram, dashboard)",
    "Order reconciliation": "Every order followed from the portal to OMSGuru, ERP, packing video, pickup and delivery or return; only the ones the couriers' scans show stuck, in ORDER RECON.xlsx, Telegram and the dashboard",
    "Listing health": "Stock not reaching a channel, or listed more than in stock (Telegram)",
    "MasterSheet": "MasterData of AGENT WORK/MASTER SHEET/MasterSheet.xlsx rebuilt from OMSGuru's channel listings, portal ids filled; removed listings kept on REMOVED LISTINGS",
    "Myntra calculator": "One TP / SP calculator workbook per Myntra account (MAIN, DBCC, FMCC, EXIM) in AGENT WORK/MYNTRA/CALCULATOR: portal rate card, GT, anchors, TP events, MasterSheet COST; checked against the portal's live quotes",
    "ERP to OMSGuru returns": "Every return booked in the ERP's GRN accepted in OMSGuru as Good, with the ERP date in the notes and no Putaway; ERP TO OMSGURU RETURN.xlsx updated",
    "Ticket follow-up": "Every portal ticket in TICKET MASTER.xlsx, the open ones in TICKET FOLLOWUP SHEET.xlsx; AJIO tickets no other bot follows get a comment every 24 h",
    "Portal reports": "Last month's order reports (Myntra x3, AJIO, Flipkart) and payment reports (Myntra x3, AJIO), 1st to last day, saved in AGENT WORK/PORTAL REPORTS",
    "Portal reports fresh": "Last month's portal reports again, made anew (not the 2nd's), replaced in AGENT WORK/PORTAL REPORTS; business reporting follows the 1 PM return analysis",
    "Portal sale report": "Real sale per order date (each day's orders with their own returns and cancels) in the SALE REPORT layout, with a monthly summary, into PORTAL SALE REPORT.xlsx, Telegram table",
    "Monthly MIS": "Last month vs the month before per channel: order value, units, cancel % (Telegram)",
    "Morning report": "Yesterday's sale in units per channel vs the same day last week, cancels, orders due today, failed workings (Telegram, dashboard)",
    "Myntra SPF master": "Myntra SPF master (MAIN / DBCC / FMCC returns, claims) updated from the portal reports the 9 AM reports batch asked for",
    "Myntra VMS report": "Myntra orders vs VMS packing scans per SLA date, ERP vs VMS sheets in the VMS workbook",
    "Myntra colour grouping": "Colour groups of the GROUPING SHEET checked on myntra.com in every account; MYNTRA GROUPING MASTER.xlsx and the pending groups' upload files in AGENT WORK/MYNTRA/LISTING GROUPING",
    "Myntra grouping status": "Status of the grouping jobs uploaded by hand, on the sheets of the MYNTRA GROUPING MASTER",
    "Returns SMS catch-up": "Courier SMS of the last 2 days the sheet's script missed or failed on, worked again; Telegram hears only of any still failing",
    "Myntra courier OTP": "Today's Myntra courier pickup / return OTPs of the warehouses (Telegram)",
    "Myntra courier OTP retry": "OTPs again for couriers that had no trip at 11 AM (sent only when a new code came)",
    "Myntra courier scorecard": "Myntra pickups on time per account and courier, last 7 days (Telegram)",
    "Myntra daily reports": "The day's Myntra reports made on the portal (orders, returns, return delivery, listings, inventory), used by the other workings, no file saved; the 30 days of MYNTRA DAILY RETURN DELIVERY REPORT.xlsx written again (blank where Myntra has no data yet)",
    "Morning reports batch": "Every report the workings read, asked for once at 9 AM (owner, 14 Dec 2026): Myntra's daily report jobs (orders, returns, return delivery, listings, inventory, the SPF windows and older order months), Flipkart's Orders report and AJIO's returns, credit note and order reports, saved in AGENT WORK/<PORTAL>/DAILY REPORTS; no working asks a portal again",
    "Myntra zero TD 10 AM": "The fixed daily (Sunday too) Myntra zero TD run: styles of the ZERO TD sheet live on myntra.com at MRP",
    "Myntra zero TD": "Styles of the ZERO TD sheet live on myntra.com with stock and selling at MRP; sheet on Telegram and in MYNTRA ZERO TD SHEETS",
    "OMSGuru failed listing retry": "Retry failed inventory listings in each warehouse",
    "OMSGuru inventory push": "Pushes the inventory to every channel with inventory sync on in OMSGuru",
    "Return analysis": "Monthly + yearly return analysis report of all channels",
    "Return analysis report request": "Asks Myntra and Flipkart for the reports the 9:50 AM return analysis needs",
    "Return analysis fresh report request": "Asks Myntra and Flipkart for new reports (not the 10th's) for the 1 PM second try",
    "Return analysis second try": "The return analysis again with the fresh reports (returns to the 14th); its return reports replace the 10th's in PORTAL REPORTS",
    "Claims to raise in time": "Myntra and Flipkart orders not paid, short paid or charged too much whose 7 days after the settlement are not over, with the last date of each: CLAIMS TO RAISE.xlsx, Telegram and the dashboard. Nothing is sent to a portal",
    "Orders master": "Every order of the financial year on one line, a workbook for each of Myntra, Flipkart and AJIO with a SUMMARY by month: cancelled, RTO, delivered or returned, received back or not, paid or unpaid, ticket and claim, every amount, profit or loss against the cost",
    "Bank match": "What Myntra, Flipkart and AJIO say they paid against the Tally bank files of AGENT WORK/BANK REMIDANCE/INPUT; result in OUTPUT/BANK MATCH.xlsx, Telegram and the dashboard. Says nothing on a day without a new file",
    "Return reconciliation": "Returns every portal calls delivered that the warehouse never booked in (ERP GRN), in AGENT WORK/RETURN RECON/RETURN RECONCILIATION.xlsx, Telegram and the dashboard; reads only, raises no claim",
    "SLA warning": "Orders due today or past their SLA and still not ready to ship, per channel (Telegram)",
    "Stock-out alert": "SKUs out of stock or running out within 3 days at the last 14 days' sale (Telegram)",
    "Weekly review": "This week vs last week per channel, top / falling styles, packers' label prints (Telegram)",
}


BASE_TASKS = tuple(TASKS)


def live_tasks() -> list[Task]:
    """Attach server-recorded schedule revisions without changing historical starts."""
    url, token = env("DASHBOARD_URL").rstrip("/"), env("DASHBOARD_TOKEN")
    if not url or not token:
        if url or token or env('RUN_MODE') == 'github-actions':
            raise RuntimeError('The shared schedule credentials are missing; the work schedule was not published')
        return list(BASE_TASKS)
    response = http.get(f"{url}/api/control/schedule", headers={"Authorization": f"Bearer {token}"}, timeout=60)
    response.raise_for_status()
    data = http.json_of(response)
    if not isinstance(data.get("baseline"), list) or not isinstance(data.get("history"), list):
        raise RuntimeError("The shared schedule is incomplete; the work schedule was not published")
    history = {}
    for event in data["history"]:
        history.setdefault(event["id"], []).append(event)
    out = []
    for task in BASE_TASKS:
        changes = []
        for source in data["baseline"]:
            if source.get("workflow") != task.workflow:
                continue
            weekdays = tuple(sorted((day - 1) % 7 for day in source.get("weekdays", [])))
            if weekdays != tuple(sorted(task.weekdays)):
                continue
            day = int(source.get("day", 0))
            if task.days:
                if day not in task.days:
                    continue
            elif day != task.day:
                continue
            minute, hour = map(int, source["cron"].split()[:2])
            original = (hour * 60 + minute + 330) % 1440
            for slot in task.slots:
                if slot % 1440 != original:
                    continue
                for event in history.get(source["id"], []):
                    m, h = map(int, (event.get("cron") or source["cron"]).split()[:2])
                    changes.append({"origin": slot, "target": (h * 60 + m + 330) % 1440 + slot // 1440 * 1440,
                                    "enabled": bool(event["enabled"]), "day": day, "revision": event["revision"],
                                    "at": datetime.fromtimestamp(event["created_at"] / 1000, IST).replace(tzinfo=None)})
        out.append(replace(task, changes=tuple(changes)))
    return out

# ------------------------------------------------------------------ GitHub run history

def github():
    """(repo, session): GITHUB_REPOSITORY / GITHUB_TOKEN in Actions; locally the origin remote and
    git's stored credential."""
    repo, token = env("GITHUB_REPOSITORY"), env("GITHUB_TOKEN")
    if not repo:
        url = subprocess.run(["git", "remote", "get-url", "origin"], capture_output=True, text=True).stdout
        repo = url.strip().split("github.com")[-1].lstrip(":/").removesuffix(".git")
    if not token:
        out = subprocess.run(["git", "credential", "fill"], input="protocol=https\nhost=github.com\n\n",
                             capture_output=True, text=True).stdout
        token = next((x[9:] for x in out.splitlines() if x.startswith("password=")), "")
    s = http.client()
    s.headers.update({"Accept": "application/vnd.github+json", "Authorization": f"Bearer {token}"})
    return repo, s


def successful_runs(workflow: str, since: date, repo: str, s) -> list[datetime]:
    """Start times (IST) of the workflow's successful runs created from `since`."""
    out, page = [], 1
    while True:
        params = {"status": "success", "created": f">={since}", "per_page": 100, "page": page}

        def get():
            # GitHub's API answers a 502 / 503 now and then (27 Nov 2026 failed the whole run): asked again
            r = s.get(f"https://api.github.com/repos/{repo}/actions/workflows/{workflow}/runs", timeout=60,
                      params=params)
            if r.status_code >= 500:
                raise RuntimeError(f"GitHub API HTTP {r.status_code} for {workflow} runs")
            return r

        r = retry_call(get, tries=4, wait=backoff(10, 60), on=(RuntimeError, OSError, httpx.TransportError), log=log,
                       what=f"GitHub runs of {workflow}")
        if r.status_code == 404:
            log.warning("No workflow %s on GitHub", workflow)
            return out
        r.raise_for_status()
        runs = http.json_of(r).get("workflow_runs") or []
        out += [datetime.fromisoformat((x.get("run_started_at") or x["created_at"]).replace("Z", "+00:00"))
                .astimezone(IST).replace(tzinfo=None) for x in runs]
        if len(runs) < 100:
            return out
        page += 1


def done_slots(first: date, last: date, runs: dict[str, list[datetime]]) -> set[tuple[int, date, int]]:
    """(task index, day, slot) done: a successful run of the task's workflow at or after the slot,
    before the workflow's next slot and within SLOT_HOURS (12)."""
    window = timedelta(hours=num("SLOT_HOURS", 12))
    slots: dict[str, list[tuple[datetime, int, date, int]]] = {}
    d = first - timedelta(days=1)
    while d <= last + timedelta(days=1):
        for i, t in enumerate(TASKS):
            if t.due(d):
                for k, m in enumerate(t.slots_on(d)):
                    slots.setdefault(t.workflow, []).append((datetime.combine(d, time()) + timedelta(minutes=m), i, d, k))
        d += timedelta(days=1)
    done = set()
    for wf, items in slots.items():
        items.sort()
        starts = sorted({at for at, *_ in items})
        for run in runs.get(wf, []):
            past = [at for at in starts if at <= run]
            if past and run - past[-1] <= window:
                done |= {(i, d, k) for at, i, d, k in items if at == past[-1]}
    return done


# ------------------------------------------------------------------ workbook

def month_sheet(month: date) -> str:
    return f"{month:%b-%y}".upper()


def write_schedule(wb) -> None:
    from openpyxl.styles import Alignment, Font, PatternFill
    if "SCHEDULE" in wb.sheetnames:
        del wb["SCHEDULE"]
    for name in ("Sheet1", "Sheet"):
        if name in wb.sheetnames and wb[name].max_row == 1 and wb[name]["A1"].value is None:
            del wb[name]
    ws = wb.create_sheet("SCHEDULE", 0)
    ws.append(COLUMNS + ["WORK"])
    today = datetime.now(IST).date()
    for n, t in enumerate((t for t in TASKS if not t.retired_by(today)), 1):   # the schedule as it is now
        ws.append([n, portal(t), t.name, t.time, t.every, WORK.get(t.name, "")])
    head = PatternFill("solid", fgColor="1F4E78")
    for row in ws.iter_rows():   # all left-aligned (the layout set by hand on 28 Oct 2026)
        for c in row:
            c.alignment = Alignment(horizontal="left")
    for c in ws[1]:
        c.font, c.fill = Font(bold=True, color="FFFFFF"), head
    for col, width in zip("ABCDEF", (3.1, 14, 28.3, 24.7, 20, 110)):
        ws.column_dimensions[col].width = width
    ws.freeze_panes = "A2"
    sort_filter(ws, 1, ws.max_row, ws.max_column)


def write_month(wb, month: date, done: set, now: datetime, since: dict[str, datetime]) -> None:
    from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
    from openpyxl.utils import get_column_letter
    name = month_sheet(month)
    at = sorted([n for n in wb.sheetnames if n != "SCHEDULE"] + [name],
                key=lambda n: datetime.strptime(n.title(), "%b-%y") if n[:3].isalpha() and "-" in n else datetime.max)
    if name in wb.sheetnames:
        del wb[name]
    ws = wb.create_sheet(name, 1 + at.index(name))
    days = [month + timedelta(days=i) for i in range(31) if (month + timedelta(days=i)).month == month.month]
    # header in row 1, weekdays in row 2, tasks from row 3 (no title rows: the layout set by hand on 28 Oct 2026)
    ws.append(COLUMNS + [d.day for d in days] + ["WORK"])
    ws.append([""] * len(COLUMNS) + [DAYS[d.weekday()] for d in days] + [""])
    green, red, grey = (PatternFill("solid", fgColor=c) for c in ("C6EFCE", "FFC7CE", "F2F2F2"))
    sr = 0
    for n, t in enumerate(TASKS):
        if t.retired_by(month):   # taken out of the schedule before this month: no row
            continue
        sr += 1
        row = [sr, portal(t), t.name, t.time, t.every]
        for d in days:
            slots = t.slots_on(d)
            ok = bool(slots) and all((n, d, k) in done for k in range(len(slots)))
            began = bool(slots) and datetime.combine(d, time()) + timedelta(minutes=slots[0]) >= since.get(t.workflow, datetime.max)
            row.append("" if not slots or not (ok or began) else DONE if ok else DUE)
        ws.append(row + [WORK.get(t.name, "")])
        r = ws.max_row
        for j, d in enumerate(days):
            c = ws.cell(r, len(COLUMNS) + 1 + j)
            c.alignment = Alignment(horizontal="center")
            last_slot = datetime.combine(d, time()) + timedelta(minutes=(t.slots_on(d) or t.slots)[-1], hours=num("SLOT_HOURS", 12))
            if c.value == DONE:
                c.fill, c.font = green, Font(color="006100", size=12)
            elif c.value == DUE and now > last_slot:
                c.fill, c.font = red, Font(color="9C0006", size=12)
            elif c.value == "":
                c.fill = grey
    head = PatternFill("solid", fgColor="1F4E78")
    thin = Side(style="thin", color="BFBFBF")
    for r in (1, 2):
        for c in ws[r]:
            c.font, c.fill, c.alignment = Font(bold=True, color="FFFFFF", size=9), head, Alignment(horizontal="center")
    for row in ws.iter_rows(min_row=1, max_row=ws.max_row):
        for c in row:
            c.border = Border(left=thin, right=thin, top=thin, bottom=thin)
    for col, width in zip("ABCDE", (3, 14, 28.3, 24.7, 20)):
        ws.column_dimensions[col].width = width
    for j in range(len(days)):
        ws.column_dimensions[get_column_letter(len(COLUMNS) + 1 + j)].width = 5
    ws.column_dimensions[get_column_letter(len(COLUMNS) + len(days) + 1)].width = 110
    ws.freeze_panes = ws.cell(3, len(COLUMNS) + 1)
    # the fixed columns and WORK span both header rows; the filter sits on row 2, the rows below it
    for j in [*range(1, len(COLUMNS) + 1), ws.max_column]:
        ws.merge_cells(start_row=1, start_column=j, end_row=2, end_column=j)
    sort_filter(ws, 2, ws.max_row, ws.max_column)


def sort_filter(ws, head: int, last: int, cols: int) -> None:
    """Filter buttons on the header row, sorted PORTAL A to Z then TASK NAME A to Z (the rows are
    written in that order; Excel shows both sorts on the filter buttons)."""
    from openpyxl.utils import get_column_letter
    ws.auto_filter.ref = f"A{head}:{get_column_letter(cols)}{max(last, head + 1)}"
    for name in ("PORTAL", "TASK NAME"):
        col = get_column_letter(COLUMNS.index(name) + 1)
        ws.auto_filter.add_sort_condition(f"{col}{head + 1}:{col}{max(last, head + 1)}")


LOGS = "LOGS"   # a tab once here (29 Oct 2026); the run logs stay in Drive AGENT LOGS, not in this sheet


def build(path: Path, months: list[date], now: datetime) -> dict:
    from openpyxl import Workbook, load_workbook
    wb = load_workbook(path) if path.exists() else Workbook()
    global TASKS
    TASKS = live_tasks()
    first, last = min(months), max(months)
    last = (last.replace(day=28) + timedelta(days=4)).replace(day=1) - timedelta(days=1)
    repo, s = github()
    # from further back: a workflow's first run marks when the task began (no box before it)
    runs = {wf: successful_runs(wf, first - timedelta(days=70), repo, s) for wf in {t.workflow for t in TASKS}}
    since = {wf: min(r) for wf, r in runs.items() if r}
    done = done_slots(first, last, runs)
    write_schedule(wb)
    for m in months:
        write_month(wb, m, done, now, since)
    if LOGS in wb.sheetnames:
        del wb[LOGS]
    wb.active = wb.sheetnames.index(month_sheet(max(months)))
    wb.save(path)
    today = now.date()
    due = [(i, k) for i, t in enumerate(TASKS) if t.due(today) for k in range(len(t.slots_on(today)))]
    stats = {"today_due": len(due), "today_done": sum((i, today, k) in done for i, k in due)}
    return stats


def run(args) -> int:
    from ..core.drive import DriveFile, agent_folder
    now = datetime.now(IST).replace(tzinfo=None) if not args.at else datetime.fromisoformat(args.at)
    months = sorted({(now - timedelta(hours=num("SLOT_HOURS", 12) + 18)).date().replace(day=1),
                     now.date().replace(day=1)})
    if args.month:
        months = [date.fromisoformat(args.month + "-01")]
    work = Path(tempfile.mkdtemp(prefix="work_schedule_")) / WORKBOOK
    if args.local:
        work = Path(args.local)
        stats = build(work, months, now)
        print(f"{work}: {', '.join(map(month_sheet, months))}; today {stats['today_done']}/{stats['today_due']} done")
        return 0
    root = agent_folder()
    found = root.children().get(WORKBOOK)
    if not found:
        raise RuntimeError(f"{WORKBOOK} not found in AGENT WORK on Drive")
    drive = DriveFile(found["id"], root.http)
    drive.download(work, need_edit=True)
    stats = build(work, months, now)
    drive.upload(work)
    print(f"{WORKBOOK}: {', '.join(map(month_sheet, months))} updated; today {stats['today_done']}/"
          f"{stats['today_due']} done. {drive.url}")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--month", help="rebuild this month only, YYYY-MM (default this month, and last month "
                                   "early on the 1st)")
    p.add_argument("--at", help="as if now were this IST time, YYYY-MM-DDTHH:MM (tests)")
    p.add_argument("--local", help="write this local xlsx instead of the Drive workbook")
    return run_bot("Agent work schedule", p, run, argv)


if __name__ == "__main__":
    raise SystemExit(main())
