"""Evening summary (8 PM): what the bots did today, today's sale so far against the same weekday
last week, the orders still due today and not ready to ship, and a few lines from the agent's
free model on what to watch tomorrow. Telegram only, nothing written.
"""
from __future__ import annotations

import argparse
import logging
from collections import Counter
from datetime import date, datetime, timedelta

from ultron.integrations import github
from ultron.core.style import MOBILE, tidy

from ..core import telegram
from ..core.app import run_bot
from ..core.config import num
from ..morning.pipeline import channel_line, change_cell
from ..sale.oms_sales import CANCELLED, order_lines
from ..sla.pipeline import at_risk
from ..core import clients, rust_shadow

log = logging.getLogger("bindal.evening")

# workflow file -> what the summary calls it; the order they are listed in
BOTS = {"morning.yml": "Morning report", "stock.yml": "Stock-out alert", "sla.yml": "SLA warning",
        "sale.yml": "Sale report", "vms.yml": "Myntra VMS", "ajio-tat.yml": "AJIO TAT",
        "labels.yml": "Label check", "ajio-spf.yml": "AJIO SPF", "myntra-spf.yml": "Myntra SPF",
        "returns.yml": "Return analysis", "ajio-ads.yml": "AJIO ads", "inv-push.yml": "Inventory push", "stock-update.yml": "Stock update",
        "myntra-reports.yml": "Myntra reports", "reports.yml": "Morning reports", "flipkart-tat.yml": "Flipkart TAT", "myntra-tat.yml": "Myntra courier scorecard",
        "myntra-otp.yml": "Myntra OTP", "myntra-zero-td.yml": "Myntra zero TD", "myntra-grouping.yml": "Myntra grouping",
        "ticket-followup.yml": "Ticket follow-up", "erp-oms-return.yml": "ERP to OMSGuru returns", "portal-sale.yml": "Portal sale",
        "portal-reports.yml": "Portal reports", "business-report.yml": "Business reporting", "listings.yml": "Listing health",
        "deadstock.yml": "Dead stock", "rating-review.yml": "Rating review master", "weekly.yml": "Weekly review", "mis.yml": "Monthly MIS", "sms-catchup.yml": "Returns SMS catch-up",
        "agent-watch.yml": "Agent checks"}

COMMENT = """You are the e-commerce manager of Bindal Exports (women's apparel on Myntra, AJIO,
Flipkart, Amazon, Meesho, Nykaa). Below is today's evening summary: how the automated reports ran,
today's sale so far against the same weekday last week, and orders still due today. Write 2 to 4
lines: what went well or badly today and the one or two things to watch tomorrow. Say only what the
data shows.""" + MOBILE


def runs_today(today: date, rec: rust_shadow.Recorder | None = None) -> list[tuple[str, int, int, list[str]]]:
    """(bot, runs today, failed, failed run links) for every bot that ran today."""
    out = []
    for wf, name in BOTS.items():
        got = None
        try:
            got = github.runs(wf, 30)
            runs = [r for r in got if _local_day(r["started"]) == today]
        except Exception as exc:  # noqa: BLE001 - a workflow not there yet
            log.warning("%s: runs not read (%s)", wf, exc)
            continue
        finally:
            _record_runs(rec, wf, got)
        done = [r for r in runs if r["status"] == "completed"]
        failed = [r for r in done if r["conclusion"] not in ("success", "skipped", "cancelled")]
        if done:
            out.append((name, len(done), len(failed), [r["url"] for r in failed]))
    return out


RUN_FIELDS = ("started", "status", "conclusion", "url")
LINE_FIELDS = ("day", "ordered", "channel", "order", "qty", "status", "sla")


def _record_runs(rec: rust_shadow.Recorder | None, wf: str, got) -> None:
    """GitHub's answer for one workflow as the summary read it (None: not read), for the Rust shadow."""
    if rec is None or not rec.on:
        return
    try:
        rec.add("github", [wf, None if got is None else [{k: r.get(k) for k in RUN_FIELDS} for r in got]])
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow bundle: runs of %s not recorded (%s)", wf, exc)


def record(rec: rust_shadow.Recorder, now: datetime, days: list[date], lines: list[dict], names: dict[str, str],
           table: str, total: int, cancel: int, risk: list[dict]) -> None:
    """The run's inputs and answers for the Rust shadow (core/rust_shadow.py, rust/docs/shadows.md). The channel
    names as the seller calls them come from the config, so they are recorded, not recomputed; so is the order of
    channels with equal units (a Python set's order)."""
    if not rec.on:
        return
    try:
        rec.settings("SLA_ORDER_DAYS")
        rec.put("bots", rust_shadow.pairs(BOTS))   # the workflows watched: a list kept in step by hand, not a rule
        rec.put("now", now)
        rec.put("days", days)
        rec.put("lines", [{k: r.get(k) for k in LINE_FIELDS} for r in lines])
        rec.put("chans", {str(r["channel"]): channel_line(names.get(r["channel"], r["channel"])) for r in lines})
        rec.put("table", table)
        rec.put("total", total)
        rec.put("cancel", cancel)
        rec.put("risk", [{k: r.get(k) for k in LINE_FIELDS} for r in risk])
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow bundle not recorded: %s", exc)
        rec.on = False


def _local_day(started: str | None) -> date | None:
    """GitHub times are UTC; the day in IST."""
    if not started:
        return None
    return (datetime.fromisoformat(started.replace("Z", "+00:00")) + timedelta(hours=5, minutes=30)).date()


def sale_table(lines: list[dict], names: dict[str, str], today: date, before: date, until: datetime) -> tuple[str, int, int]:
    """Today's units so far per channel against the same weekday last week up to the same time."""
    cut = until.time()
    units: Counter = Counter()
    cancel = 0
    for l in lines:
        if l["day"] not in (today, before) or l["ordered"].time() > cut:
            continue
        units[(channel_line(names.get(l["channel"], l["channel"])), l["day"])] += l["qty"]
        if l["day"] == today and CANCELLED.match(l["status"]):
            cancel += l["qty"]
    chans = sorted({c for c, _ in units}, key=lambda c: -units[(c, today)])
    rows = [f"{'Channel':<11}{format(today, '%d%b'):>6}{format(before, '%d%b'):>6}{'±':>5}"]   # 28 wide: a phone
    t_now = t_before = 0
    for c in chans:
        now, prev = units[(c, today)], units[(c, before)]
        t_now, t_before = t_now + now, t_before + prev
        rows.append(f"{c[:11]:<11}{now:>6}{prev:>6}{change_cell(now, prev):>5}")
    rows.append(f"{'Total':<11}{t_now:>6}{t_before:>6}{change_cell(t_now, t_before):>5}")
    return "\n".join(rows), t_now, cancel


def run(args) -> int:
    rec = rust_shadow.start("evening")
    now = datetime.now()
    today, before = now.date(), now.date() - timedelta(days=7)
    client = clients.omsguru()
    days = sorted({today - timedelta(days=i) for i in range(int(num("SLA_ORDER_DAYS", 8)))} | {before})
    lines, names = order_lines(client, days)
    table, total, cancel = sale_table(lines, names, today, before, now)
    risk = at_risk(lines, now)
    over = sum(1 for r in risk if r["sla"] < now)
    record(rec, now, days, lines, names, table, total, cancel, risk)

    bots = runs_today(today, rec)
    bot_lines = [f"{'❌' if f else '✅'} {telegram.esc(n)}: {k} run{'s' if k != 1 else ''}"
                 + (f", {f} failed" if f else "") for n, k, f, _ in bots]
    failed_links = [u for _, _, f, urls in bots for u in urls]

    out = [f"🌙 <b>Evening summary · {today:%a %d %b}</b>", "",
           f"<b>Sale so far</b> (units by {now:%I:%M %p}, against last {before:%a} at the same time)",
           "<pre>" + telegram.esc(table) + "</pre>",
           f"Cancelled today: {cancel}" + (f" ({cancel * 100 // total}%)" if total else ""), "",
           f"<b>Due today, not ready to ship:</b> {len(risk)} (SLA passed {over})", "",
           "<b>Bots today</b>", *(bot_lines or ["no runs found"]),
           *([f'<a href="{u}">failed run</a>' for u in failed_links[:5]])]
    note = ""
    try:
        from ultron.core import llm
        facts = (f"Sale so far today vs last week same time:\n{table}\nCancelled today {cancel}\n"
                 f"Due today not ready to ship {len(risk)}, SLA passed {over}\n"
                 f"Bots: {len(bots)} bots, {sum(k for _, k, _, _ in bots)} runs in all, "
                 f"{sum(f for _, _, f, _ in bots)} failed\n"
                 + "\n".join(f"{n}: {k} runs, {f} failed" for n, k, f, _ in bots))
        rec.put("facts", facts)
        note = tidy(llm.chat([{"role": "system", "content": COMMENT}, {"role": "user", "content": facts}],
                             max_tokens=1500)["choices"][0]["message"].get("content") or "")
        if note:
            out += ["", "🧠 <b>Ultron's take</b>\n" + telegram.md(note)]
    except Exception as exc:  # noqa: BLE001 - the summary goes out without the lines
        log.warning("No comment: %s", exc)
    text = "\n".join(out)
    rec.put("note_html", telegram.md(note) if note else "")
    rec.put("text", text)
    rec.save()
    log.info("Evening: %d units today, %d due not RTS, %d bots, %d failed runs", total, len(risk), len(bots), len(failed_links))
    print(text) if args.no_telegram else telegram.send(text)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py evening", description="8 PM summary of the day")
    p.add_argument("--no-telegram", action="store_true", help="print the summary instead of sending it")
    return run_bot("Evening summary", p, run, argv)
