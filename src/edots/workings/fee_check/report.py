"""The fee check of one portal, made with its business report (business_report.pipeline.run) from the same saved PORTAL
REPORTS: "<PORTAL> FEE CHECK <FIRST MON-YY> TO <LAST MON-YY>.xlsx" in Drive AGENT WORK/<PORTAL>/FEE CHECK (the older one goes
to the trash). Sheets, each a heading row and the data under it:

  SUMMARY           per order month and account (AJIO: brand): orders paid, checked, charged more, commission and other fees
  CHARGED MORE      the order lines on which the portal took more than the calculator's rate of that day
  NOT ON RATE CARD  fees taken that no calculator has a rate for, per month

Beside it "FEES <PORTAL>.parquet": what each paid order of the last three order months paid out, for the MIS net (mis/fees.py).
Nothing is sent to a portal. Rules: rules.py; rates: cards.py; dashboard: dash.py.
"""
from __future__ import annotations

import logging
from datetime import date, timedelta
from pathlib import Path

import polars as pl

from ..core import dashboard, telegram
from ..core.config import output_dir
from ..core.drive import API, agent_folder
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from . import cards, dash, rules

log = logging.getLogger("bindal.fee_check")

FOLDER = "FEE CHECK"
MONTHS = 6          # order months checked, the newest with a payment included
FEE_MONTHS = 3      # order months in the MIS file
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


def back(month: date, n: int) -> date:
    """The 1st of the month n months before."""
    for _ in range(n):
        month = (month.replace(day=1) - timedelta(days=1)).replace(day=1)
    return month.replace(day=1)


def check(rep, files: list[dict], orders: pl.DataFrame | None = None) -> rules.Check:
    """The portal's check over its last MONTHS order months. files: pipeline.portal_files; orders: Myntra's Orders reports."""
    last = rep.raw["ORDER MONTH"].max().date()
    first, cache = back(last, MONTHS - 1), output_dir("cache") / "rate_history"
    pay = [f for f in files if f["kind"] == "PAYMENT" and f["month"] >= first]
    if rep.portal == "AJIO":
        return rules.ajio(rep.raw.filter(pl.col("ORDER MONTH").cast(pl.Date) >= first))
    if not pay:
        raise RuntimeError("no payment report of these months")
    if rep.portal == "MYNTRA":
        from ..business_report import myntra
        from ..business_report.pipeline import read_any
        p = myntra.payments_pl(pl.concat([read_any(f["path"]).with_columns(ACCOUNT=pl.lit(f["account"])) for f in pay], how="diagonal_relaxed"))
        o = orders.filter(pl.col("created on").cast(pl.Utf8).str.slice(0, 10) >= first.isoformat())
        return rules.myntra(o, p, *cards.myntra(first, date.today(), cache))
    from ..business_report import flipkart
    c = rules.flipkart(flipkart.read_settled([f["path"] for f in pay]), cards.flipkart_brands(cache), cards.flipkart(first, date.today(), cache))
    recent = pl.col("ORDER DATE") >= first
    return rules.Check(c.portal, c.lines.filter(recent), c.extras.filter(pl.col("ORDER MONTH") >= first))


def file_name(c: rules.Check) -> str:
    a, b = c.lines["ORDER DATE"].min(), c.lines["ORDER DATE"].max()
    return f"{c.portal} FEE CHECK {a:%b-%y} TO {b:%b-%y}".upper() + ".xlsx"


def write(c: rules.Check, path: Path) -> Path:
    sheets = [("SUMMARY", rules.summary(c))]
    if c.judged:
        extras = c.extras.with_columns(pl.col("ORDER MONTH").dt.strftime("%Y-%m"))
        sheets += [("CHARGED MORE", rules.charged_more(c)), ("NOT ON RATE CARD", extras)]
    return write_sheets(path, [(n, d.columns, d.rows()) for n, d in sheets], header_format=ACCENT2_HEADER, freeze=True, auto_width=True, autofilter=True)


def upload(path: Path, portal: str, fees: Path) -> str:
    """Both files to the portal's FEE CHECK folder, its older check to the trash; the check's Drive id."""
    folder = agent_folder(portal, FOLDER, create=True)
    folder.put(fees, "application/vnd.apache.parquet")
    file_id = folder.put(path, XLSX)
    for name, meta in folder.children().items():
        if name.startswith(f"{portal} FEE CHECK ") and name != path.name:
            r = folder.http.patch(f"{API}/{meta['id']}", params={"supportsAllDrives": "true"}, json={"trashed": True}, timeout=60)
            folder._check(r, f"trash of {name}")
            log.info("Older %s moved to the trash", name)
    return file_id


def fees_name(portal: str) -> str:
    return f"FEES {portal}.parquet"


def message(data: dict) -> str:
    """One Telegram line."""
    head = f"🧾 <b>{data['portal']}</b> fee check: "
    if not data["judged"]:
        m = data["months"][-1]
        return head + f"no calculator has this portal's rate; it kept {m['commission_pct']:.1f}% of the selling price on {m['month']} orders"
    over = data["over"]
    amount = f"{over['count']:,} charged more (₹{over['amount']:,.0f})" if over["count"] else "none charged more"
    text = head + (f"{data['checked']:,} paid orders checked against the calculator's rates, {amount}" if data["checked"] else
                   f"no order of a day with a saved rate is paid yet; against the rate printed on the bill {amount}" if data["portal"] == "FLIPKART" else
                   "no order of a day with a saved rate is paid yet")
    notes = [f"{x['name']}: ₹{x['amount']:,.0f} on {x['orders']:,} orders" for x in data["extras"]]
    if notes:
        text += ". Not on the rate card: " + telegram.esc("; ".join(notes))
    if data["no_rate"]:
        text += f". ⚠️ {data['no_rate']:,} orders not checked, no rate saved for their day"
    return text


def make(rep, files: list[dict], out_dir: Path, args, orders: pl.DataFrame | None = None, today: date | None = None) -> str:
    """The portal's fee check: written, uploaded unless --no-upload; one Telegram line."""
    c = check(rep, files, orders)
    if not c.lines.height:
        raise RuntimeError("no paid order in these months")
    out = write(c, out_dir / file_name(c))
    since = back(c.lines["ORDER DATE"].max(), FEE_MONTHS - 1)
    fees = out_dir / fees_name(c.portal)
    rules.charged(c).filter(pl.col("ORDER DATE") >= since).write_parquet(fees, compression="zstd")
    data = dash.summary(c, today or date.today())
    if not args.no_upload:
        file_id = upload(out, c.portal, fees)
        dashboard.publish(dash.KEYS[c.portal], {**data, "file": f"https://drive.google.com/file/d/{file_id}/view"})
    return message(data)
