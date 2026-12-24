"""SLA warning (12 PM and 3 PM): orders on every channel whose dispatch SLA is today or already
passed and that are still not ready to ship (OMSGuru status New / Pending / Processing / Packed).
Myntra (MAIN, DBCC, FMCC, EXIM) from the Seller API since 23 Nov 2026 (WP lines, SLA = pack-by time), OMSGuru the backup.

Telegram only, and only when there are such orders; nothing is written. Every order is listed in
the message when it fits in one, otherwise they come in an attached Excel.
"""
from __future__ import annotations

import argparse
import logging
from collections import Counter
from datetime import date, datetime, timedelta

from edots.portals.omsguru_orders import OPEN, at_risk  # noqa: F401

from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import num
from ..morning.pipeline import channel_line
from ..sale.oms_sales import CANCELLED, order_lines
from ..core import clients

log = logging.getLogger("bindal.sla")


def myntra_from_api(client, lines: list[dict], since: date, now: datetime, notes: list[str]) -> list[dict]:
    """The Myntra accounts' lines from the Seller API instead of OMSGuru (owner, 23 Nov 2026: the API is the main
    source, OMSGuru the backup): its WP lines (to pack, OMSGuru's "New") with Myntra's own pack-by time as the SLA.
    Checked live on 23 Nov 2026: OMSGuru's 285 open Myntra lines were the API's 285 WP lines, each SLA = packByTime
    (and "Ready to ship" = PK). An account whose API call fails keeps OMSGuru's lines and is named."""
    from ..portals.myntra_api import MyntraApi, channels
    out = list(lines)
    for account, cid in channels().items():
        try:
            api = MyntraApi.for_account(account, client).open_lines(since, now.date() + timedelta(days=1),
                                                                   statuses=("WP",))
        except Exception as exc:  # noqa: BLE001 - OMSGuru's lines of the account stay
            log.warning("SLA: Myntra %s Seller API failed, OMSGuru used: %s", account, exc)
            notes.append(f"Myntra {account}: Seller API failed, OMSGuru used ({str(exc)[:60]})")
            continue
        out = [r for r in out if r["channel"] != cid]
        out += [{"channel": cid, "order": x["sellerOrderId"], "awb": "", "status": "New", "sla": x["packByTime"],
                 "day": x["createdOn"].date() if x["createdOn"] else None, "ordered": x["createdOn"],
                 "qty": int(x["quantity"] or 1), "skus": x["sku"] or "", "value": x["lineFinalAmount"]}
                for x in api if x["status_code"] == "WP"]
    return out


def message(risk: list[dict], names: dict[str, str], now: datetime, notes: list[str] | None = None) -> list:
    """Counts per channel (overdue / due later today), then the orders channel by channel
    (a telegram report: the orders inline when they fit in one message, else in an Excel)."""
    def chan(r):
        return channel_line(names.get(r["channel"], r["channel"]))

    over = [r for r in risk if r["sla"] < now]
    per = Counter((chan(r), r["sla"] < now) for r in risk)
    # by count, ties by name (a plain set's order changes from run to run)
    chans = sorted(sorted({c for c, _ in per}), key=lambda c: -(per[(c, True)] + per[(c, False)]))
    table = [f"{'Channel':<12}{'Over':>6}{'Today':>7}",
             *[f"{c[:12]:<12}{per[(c, True)]:>6}{per[(c, False)]:>7}" for c in chans],
             f"{'Total':<12}{len(over):>6}{len(risk) - len(over):>7}"]
    listed, rows = [], []
    for c in chans:
        mine = [r for r in risk if chan(r) == c]
        listed += ["", f"<b>{telegram.esc(c)}</b>"]
        listed += [f"• {telegram.esc(r['order'])} · {telegram.esc(r['status'])} · "
                   + ("<b>OVER</b>" if r["sla"] < now else f"due {r['sla']:%I:%M %p}") for r in mine]
        rows += [{"Channel": c, "Order": r["order"], "AWB": r.get("awb") or "", "Status": r["status"],
                  "SLA": r["sla"], "Over": "OVER" if r["sla"] < now else "today"} for r in mine]
    return [
        f"⏰ <b>SLA warning · {now:%d %b, %I:%M %p}</b>",
        f"<i>{len(risk)} order{'s' if len(risk) != 1 else ''} due today or overdue, not ready to ship yet</i>",
        "<pre>" + telegram.esc("\n".join(table)) + "</pre>",
        telegram.Listing("", listed, rows, "SLA orders"),
        "",
        *[f"<i>{telegram.esc(n)}</i>" for n in notes or []],
        "<i>Over = SLA already passed; Today = due later today. Pack them and mark them ready to ship first.</i>"]


def so_far(lines: list[dict], names: dict[str, str], today: date, before: date, until: datetime) -> dict:
    """Units per channel ordered today up to `until`, and on `before` up to the same time; today's cancelled units.
    OMSGuru's channels only: Flipkart FBF and Myntra SJIT are known the next day."""
    cut, units, cancelled = until.time(), Counter(), 0
    for l in lines:
        if l["day"] not in (today, before) or l["ordered"].time() > cut:
            continue
        units[(channel_line(names.get(l["channel"], l["channel"])), l["day"])] += l["qty"]
        if l["day"] == today and CANCELLED.match(l["status"]):
            cancelled += l["qty"]
    chans = sorted({c for c, _ in units}, key=lambda c: (-units[(c, today)], c))
    return {"against": before, "cancelled": cancelled,
            "rows": [{"channel": c, "now": units[(c, today)], "before": units[(c, before)]} for c in chans]}


def publish_day(lines: list[dict], risk: list[dict], names: dict[str, str], now: datetime, notes: list[str]) -> bool:
    """The day so far for the dashboard's first page (key `day`): the sale up to now and the orders due today.
    lines: OMSGuru's order lines of at least the last 8 days, before the Seller API took over the Myntra ones."""
    per = Counter((channel_line(names.get(r["channel"], r["channel"])), r["sla"] < now) for r in risk)
    chans = sorted({c for c, _ in per}, key=lambda c: (-(per[(c, True)] + per[(c, False)]), c))
    return dashboard.publish("day", {
        "at": now, "sale": so_far(lines, names, now.date(), now.date() - timedelta(days=7), now),
        "due": [{"channel": c, "over": per[(c, True)], "today": per[(c, False)]} for c in chans], "notes": notes})


def run(args) -> int:
    now = datetime.now()
    days = [now.date() - timedelta(days=i) for i in range(int(num("SLA_ORDER_DAYS", 8)))]
    client = clients.omsguru()
    lines, names = order_lines(client, days)
    notes: list[str] = []
    oms = lines
    lines = myntra_from_api(client, lines, days[-1], now, notes)
    risk = at_risk(lines, now)
    sent = args.no_telegram or publish_day(oms, risk, names, now, notes)
    if args.refresh:                                    # the page's Refresh button: its figures only, no message
        return 0 if sent else 1
    log.info("SLA: %d order lines read, %d due today or overdue and not ready to ship", len(lines), len(risk))
    report = message(risk, names, now, notes) if risk else []
    if not risk:
        log.info("Nothing at risk: nothing sent")
        return 0
    telegram.send_report(report, "SLA_orders", dry=args.no_telegram)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py sla", description="Orders due today that are not ready to ship")
    p.add_argument("--no-telegram", action="store_true", help="print the warning instead of sending it")
    p.add_argument("--refresh", action="store_true", help="only the dashboard's day so far, no Telegram message")
    return run_bot("SLA warning", p, run, argv)
