"""Claims to raise in time (12:00 PM, daily): Myntra and Flipkart take a claim only within 7 days of the order's settlement (owner,
24 Dec 2026), so what was not paid, short paid or charged too much is looked for every day, not only with the monthly report.

The settlements up to today are read (sources.py), every order line is judged by the payment reconciliation's own rules
(payment_recon/recon.py), and only the claims whose last date has not passed are listed, the nearest last date first.

An order never paid has no settlement of its own: its last date counts from the payout that paid the other orders delivered the same
day, and the list says so.

A portal or account that cannot be read is named; its orders of the last list stay on it until their last date. Nothing is sent to a portal.

Output: AGENT WORK/CLAIMS TO RAISE/CLAIMS TO RAISE.xlsx (the same file every day: MYNTRA, FLIPKART), Telegram when there is something to
claim, and the dashboard's Payments page.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core.drive import agent_folder
from ..core.tables import pany_date, pnum, read_excel_text
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..payment_recon import recon
from . import sources

log = logging.getLogger("bindal.claims_due")

FOLDER, FILE = "CLAIMS TO RAISE", "CLAIMS TO RAISE.xlsx"
PORTALS = ("MYNTRA", "FLIPKART")
DASH_ROWS = 300             # orders on the dashboard, the nearest last date first; the Excel has every one
SCHEMA = {"LAST DATE": pl.Date, "ACCOUNT": pl.Utf8, "ORDER ID": pl.Utf8, "LINE ID": pl.Utf8, "SKU": pl.Utf8, "ORDER DATE": pl.Date,
          "DELIVERED DATE": pl.Date, "STATUS": pl.Utf8, "PROBLEM": pl.Utf8, "SALE VALUE": pl.Float64, "SHOULD GET": pl.Float64,
          "RECEIVED": pl.Float64, "CLAIM AMOUNT": pl.Float64, "ESTIMATED": pl.Utf8, "LAST DATE FROM": pl.Utf8, "WHAT TO DO": pl.Utf8,
          "FIRST LISTED": pl.Date}
KEY = ["ACCOUNT", "ORDER ID", "LINE ID", "PROBLEM"]
NEAR_DAYS = 2               # last dates this close are named on Telegram


def shape(rows: pl.DataFrame) -> pl.DataFrame:
    """The list's columns and types, whatever of them `rows` has."""
    have = [c for c in SCHEMA if c in rows.columns]
    rows = rows.select(have).with_columns(*(pl.lit(None).alias(c) for c in SCHEMA if c not in have))
    return rows.select(list(SCHEMA)).cast(SCHEMA).with_columns(pl.col("ACCOUNT", "ESTIMATED").fill_null(""))  # type: ignore[arg-type]


def order(rows: pl.DataFrame) -> pl.DataFrame:
    return rows.sort(["LAST DATE", "CLAIM AMOUNT", "ORDER ID"], descending=[False, True, False], nulls_last=True)


def open_claims(portal: str, raw: pl.DataFrame, today: date) -> tuple[pl.DataFrame, recon.Recon]:
    """The claims of raw (RAW DATA of the business report) whose last date is known and has not passed."""
    rec = recon.reconcile(portal, raw, today)
    rows = rec.claims.filter(pl.col("CLAIM WINDOW") == recon.OPEN)
    return shape(recon.claim_list(rec, rows)), rec


def previous(path: Path | None) -> dict[str, pl.DataFrame]:
    """The last list, by portal."""
    out = {}
    for portal in PORTALS if path else ():
        d = read_excel_text(path, portal)
        if set(SCHEMA) <= set(d.columns):
            dates = [c for c, t in SCHEMA.items() if t == pl.Date]
            numbers = [c for c, t in SCHEMA.items() if t == pl.Float64]
            out[portal] = shape(d.with_columns(*(pany_date(pl.col(c)).dt.date().alias(c) for c in dates),
                                               *(pnum(pl.col(c)).alias(c) for c in numbers)))
    return out


def merge(portal: str, now: pl.DataFrame | None, before: pl.DataFrame | None, failed: dict[str, str], today: date) -> pl.DataFrame:
    """Today's list with FIRST LISTED of the last one. What could not be read today (the portal: now is None, or an account)
    keeps its orders of the last list whose last date has not passed."""
    now = shape(pl.DataFrame(schema=SCHEMA)) if now is None else now
    if before is not None and before.height:
        silent = [k.removeprefix(portal).strip() for k in failed if k.split(" ")[0] == portal]
        # "" is the whole portal
        kept = before.filter((pl.col("LAST DATE") >= today) & (pl.lit("" in silent) | pl.col("ACCOUNT").is_in(silent)))
        first = before.select(*KEY, pl.col("FIRST LISTED").alias("_first")).unique(KEY, keep="first")
        now = (pl.concat([now, kept]).unique(KEY, keep="first", maintain_order=True)
                 .join(first, on=KEY, how="left", nulls_equal=True, maintain_order="left")
                 .with_columns(pl.coalesce("_first", "FIRST LISTED").alias("FIRST LISTED")).drop("_first"))
    return order(now.with_columns(pl.col("FIRST LISTED").fill_null(today)))


def total(rows: pl.DataFrame) -> float:
    return round(float(rows["CLAIM AMOUNT"].sum() or 0), 2)


def message(lists: dict[str, pl.DataFrame], failed: dict[str, str], notes: list[str], today: date, saved: bool) -> str:
    """The Telegram text, "" when there is nothing to claim and nothing failed."""
    if not failed and not any(x.height for x in lists.values()):
        return ""
    lines = [f"⏳ <b>Claims to raise in time · {today:%d %b}</b>", "<i>Myntra and Flipkart take a claim within 7 days of the settlement</i>", ""]
    for portal, x in lists.items():
        if not x.height:
            lines.append(f"<b>{portal.title()}</b>: " + ("not read today" if portal in failed else "nothing to claim"))
            continue
        near = x.filter(pl.col("LAST DATE") <= today + timedelta(days=NEAR_DAYS))
        lines.append(f"<b>{portal.title()}</b>: {x.height:,} orders, ₹{total(x):,.0f}, new today {x.filter(pl.col('FIRST LISTED') == today).height:,}")
        lines.append(f"  {near.height:,} of them by {today + timedelta(days=NEAR_DAYS):%d %b}, ₹{total(near):,.0f}" if near.height
                     else f"  the first last date is {x['LAST DATE'].min():%d %b}")
    if saved:
        lines.append(f"\nEvery order: Drive AGENT WORK/{FOLDER}/{FILE}. Nothing is sent to a portal.")
    lines += [f"⚠️ {telegram.esc(k.title() if k in PORTALS else k)} not read, its orders are those of the last list: {telegram.esc(v)}"
              for k, v in failed.items()]
    return "\n".join(lines + [f"⚠️ {telegram.esc(n)}" for n in notes])


def dashboard_data(lists: dict[str, pl.DataFrame], failed: dict[str, str], notes: list[str], today: date, paid_to: dict[str, date | None]) -> dict:
    portals = [{"portal": p, "count": x.height, "amount": total(x), "estimated": x.filter(pl.col("ESTIMATED") == "Yes").height,
                "first": x["LAST DATE"].min(), "new": x.filter(pl.col("FIRST LISTED") == today).height, "paid_to": paid_to.get(p)}
               for p, x in lists.items() if x.height or p not in failed]        # a portal not read, with no list: unknown, never 0
    rows = [{"portal": p, "account": r["ACCOUNT"], "order": r["ORDER ID"], "sku": r["SKU"], "date": r["ORDER DATE"], "problem": r["PROBLEM"],
             "amount": r["CLAIM AMOUNT"], "estimated": r["ESTIMATED"] == "Yes", "last": r["LAST DATE"],
             "guess": r["LAST DATE FROM"] != recon.OWN_DAY, "new": r["FIRST LISTED"] == today}
            for p, x in lists.items() for r in x.head(DASH_ROWS).iter_rows(named=True)]
    return {"date": today, "days": recon.claim_days("MYNTRA"), "portals": portals, "orders": rows, "failed": failed, "notes": notes}


def run(args) -> int:
    today = date.today()
    work = Path(tempfile.mkdtemp(prefix="claims_due_"))
    notes: list[str] = []
    failed: dict[str, str] = {}
    found: dict[str, pl.DataFrame] = {}
    paid_to: dict[str, date | None] = {}
    for portal in PORTALS:
        try:
            dest = work / portal.lower()
            dest.mkdir()
            raw = sources.myntra(today, dest, notes, failed) if portal == "MYNTRA" else sources.flipkart(today, dest, notes)
            found[portal], rec = open_claims(portal, raw, today)
            paid_to[portal] = rec.paid_to
            log.info("%s: %d lines, payments to %s, %d claims open, %d too late, %d with no known last date", portal, rec.lines.height,
                     rec.paid_to, found[portal].height, rec.too_late.height, rec.claims.height - found[portal].height)
        except Exception as exc:  # noqa: BLE001 - the other portal still counts; this one is named
            log.exception("%s not read", portal)
            failed[portal] = (str(exc).splitlines() or [type(exc).__name__])[0][:160]
    folder = agent_folder(FOLDER, create=not args.no_upload)
    before: dict[str, pl.DataFrame] = {}
    try:
        before = previous(folder.download(FILE, work / "before.xlsx") if folder else None)
    except Exception as exc:  # noqa: BLE001 - only "new today" and a failed portal's old rows are lost
        log.exception("The last list was not read")
        notes.append(f"The last list was not read, so every order counts as new today ({str(exc)[:80]})")
    lists = {p: merge(p, found.get(p), before.get(p), failed, today) for p in PORTALS}
    path = write_sheets(output_dir("claims_due") / FILE, [(p, x.columns, x.rows()) for p, x in lists.items()], header_format=ACCENT2_HEADER,
                        freeze=True, autofilter=True, auto_width=True, max_width=45)
    file = {}
    if not args.no_upload and folder:
        file_id = folder.put(path, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
        file = {"file": f"https://drive.google.com/file/d/{file_id}/view"}
        dashboard.publish("claims_due", {**dashboard_data(lists, failed, notes, today, paid_to), **file})
    text = message(lists, failed, notes, today, saved=bool(file))
    if args.no_telegram:
        print(text or "Nothing to claim")
    elif text:
        telegram.send(text)
        if n := sum(x.height for x in lists.values()):
            telegram.send_document(path, f"📎 <b>Claims to raise</b> · {n:,} orders, made {datetime.now():%d %b}")
    if failed:
        raise RuntimeError(f"not read: {', '.join(failed)}")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py claims-due", description="Myntra and Flipkart claims still inside their 7 days")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    p.add_argument("--no-upload", action="store_true", help="a trial: Drive and the dashboard keep the last list")
    return run_bot("Claims to raise in time", p, run, argv, key="claims_due")
