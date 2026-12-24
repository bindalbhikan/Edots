"""Reorder list (Monday 11 AM): what to make, in which size and how many pieces.

Per SKU: pieces to make = net pieces a day x (REORDER_LEAD_DAYS + REORDER_COVER_DAYS) - stock - pieces already being made.
* pieces a day: units on OMSGuru order lines of the last REORDER_SALE_DAYS (30) complete days, every channel, cancelled lines
  left out. A size with no stock now is counted up to its last sale (7 days at least): the days after it could not sell.
* net: less the customer-return %, since a returned piece is sold again. The rate is the SKU's own over the last 3 order
  months whose return window is over (the return analysis' templates), its style's when the SKU sold under 20 there, else
  the rate of all.
* stock: the OMSGuru inventory export of every warehouse.
A style is on the list when it sold REORDER_MIN_SOLD (10)+ and one of its sizes runs out within the lead time + a week (the
next list); then every size of it that is short is given, so the style is cut once.

The SKUs of the owner's ready stock list (AGENT WORK/STOCK UPDATE/MASTER-SKU.xlsx) are on a sheet of their own: their OMSGuru
stock is the figure typed there each morning, not pieces counted.
Written to AGENT WORK/REORDER LIST/REORDER LIST.xlsx, sent on Telegram, shown on the dashboard. Nothing is ordered.
"""
from __future__ import annotations

import argparse
import logging
import math
import tempfile
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from datetime import date, timedelta
from pathlib import Path

from ..core import clients, dashboard, telegram
from ..core.app import run_bot
from ..core.config import num, output_dir, required
from ..core.drive import XLSX, DriveFolder, agent_folder
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..portals.myntra import ACCOUNTS
from ..sale.oms_sales import CANCELLED, order_lines
from ..stock.pipeline import size_key, stock_of, style_size
from ..stock_update import pipeline as ready_stock

log = logging.getLogger("bindal.reorder")

FOLDER, FILE = "REORDER LIST", "REORDER LIST.xlsx"
MAKING = "IN PRODUCTION.xlsx"              # the owner's, optional: SKU, QTY of the pieces already being made
MIN_RATE_UNITS = 20                        # fewer units sold than this say nothing about a return rate
SHORTEST = 7                               # days: a pace is never taken over fewer
RETURN_MONTHS = 3
LIST = ["STYLE", "SIZE", "SKU", "PIECES TO MAKE", "STOCK", "BEING MADE", "SOLD", "OVER DAYS", "A DAY", "RETURN %", "RETURN % OF",
        "NET A DAY", "DAYS LEFT"]
READY = ["STYLE", "SIZE", "SKU", "SOLD", "A DAY", "RETURN %", "NET A DAY", "PIECES THE PERIOD NEEDS", "QTY ON THE READY STOCK LIST"]


@dataclass(frozen=True)
class Plan:
    sale_days: int = 30
    lead: int = 15
    cover: int = 30
    min_sold: int = 10

    @property
    def period(self) -> int:
        return self.lead + self.cover


@dataclass
class Returns:
    """Units sold and returned per SKU over the closed order months; which files they came from and which were missing."""
    sold: Counter = field(default_factory=Counter)
    back: Counter = field(default_factory=Counter)
    read: list[str] = field(default_factory=list)
    missing: list[str] = field(default_factory=list)

    def __post_init__(self):
        self.style_sold, self.style_back = Counter(), Counter()
        for source, to in ((self.sold, self.style_sold), (self.back, self.style_back)):
            for sku, n in source.items():
                to[style_size(sku)[0]] += n

    def rate(self, sku: str) -> tuple[float | None, str]:
        """(share returned, whose it is): the SKU's, its style's or that of all; (None, "") when no month was read."""
        style = style_size(sku)[0]
        for sold, back, whose in ((self.sold[sku], self.back[sku], "SKU"), (self.style_sold[style], self.style_back[style], "STYLE")):
            if sold >= MIN_RATE_UNITS:
                return back / sold, whose
        total = sum(self.sold.values())
        return (sum(self.back.values()) / total, "ALL") if total else (None, "")


def closed_months(today: date, n: int = RETURN_MONTHS) -> list[date]:
    """The last n order months whose returns are final: a month's window ends on the next 14th, its report is made on the 15th."""
    month = today.replace(day=1)
    for _ in range(1 if today.day > 15 else 2):
        month = (month - timedelta(days=1)).replace(day=1)
    out = []
    for _ in range(n):
        out.append(month)
        month = (month - timedelta(days=1)).replace(day=1)
    return out


def read_returns(folder: DriveFolder | None, months: list[date], work: Path) -> Returns:
    """The return analysis' templates (Template/<PORTAL> <MON-YY> TEMPLATE.csv) of these months."""
    import polars as pl

    from ..core.tables import pnum, read_text_csv
    sold, back, read, missing = Counter(), Counter(), [], []
    there = folder.children() if folder else {}
    for month in months:
        for portal in [*(f"MYNTRA {a}" for a in ACCOUNTS), "AJIO", "FLIPKART"]:
            name = f"{portal} {month:%b-%y} TEMPLATE.csv".upper().replace(".CSV", ".csv")
            path = folder.download(name, work / name) if name in there else None
            if path is None:
                missing.append(name.removesuffix(" TEMPLATE.csv"))
                continue
            df = read_text_csv(path.read_bytes()).select(
                pl.col("MY SKU").str.strip_chars().str.to_uppercase().alias("sku"), pnum(pl.col("QTY")).alias("qty"),
                (pl.col("ORDER STATUS") == "Return").alias("back")).drop_nulls()
            for sku, qty, returned in df.iter_rows():
                sold[sku] += int(qty)
                if returned:
                    back[sku] += int(qty)
            read.append(name.removesuffix(" TEMPLATE.csv"))
    return Returns(sold, back, read, missing)


def sales_of(lines: list[dict]) -> tuple[Counter, dict[str, date], int]:
    """(units per SKU, its last sale day, units on lines that name no SKU); cancelled lines left out."""
    sold: Counter = Counter()
    last: dict[str, date] = {}
    unnamed = 0
    for line in lines:
        if CANCELLED.match(line["status"]):
            continue
        if not line.get("skus"):
            unnamed += line["qty"]
        for sku, qty in line.get("skus") or []:
            sold[sku] += qty
            last[sku] = max(last.get(sku, line["day"]), line["day"])
    return sold, last, unnamed


def days_on_sale(stock: int, last: date | None, first: date, sale_days: int) -> int:
    """The days the pace is taken over: all of them, or up to the last sale when the size has no stock now."""
    if stock > 0 or last is None:
        return sale_days
    return min(sale_days, max(SHORTEST, (last - first).days + 1))


def work_out(sold: Counter, last: dict[str, date], stock: Counter, making: dict[str, int], returns: Returns, plan: Plan,
             first: date) -> list[dict]:
    """Every sold SKU with its pace, return rate, days left and the pieces it is short of (0 = enough)."""
    out = []
    for sku, n in sold.items():
        style, size = style_size(sku)
        have, made = max(stock[sku], 0), making.get(sku, 0)
        days = days_on_sale(have, last.get(sku), first, plan.sale_days)
        rate, whose = returns.rate(sku)
        pace = n / days
        net = pace * (1 - (rate or 0))
        need = net * plan.period
        out.append({"STYLE": style, "SIZE": size, "SKU": sku, "STOCK": have, "BEING MADE": made, "SOLD": n, "OVER DAYS": days,
                    "A DAY": pace, "RETURN %": rate, "RETURN % OF": whose, "NET A DAY": net,
                    "DAYS LEFT": (have + made) / net if net else None, "NEED": math.ceil(round(need, 6)),
                    "PIECES TO MAKE": max(0, math.ceil(round(need - have - made, 6)))})
    return out


def to_make(rows: list[dict], plan: Plan) -> list[dict]:
    """The short sizes of the styles due now: the most pieces first, a style's sizes in their order."""
    styles: dict[str, list[dict]] = defaultdict(list)
    for r in rows:
        styles[r["STYLE"]].append(r)
    due = {}
    for style, items in styles.items():
        soon = any(r["PIECES TO MAKE"] and r["DAYS LEFT"] <= plan.lead + SHORTEST for r in items)
        if soon and sum(r["SOLD"] for r in items) >= plan.min_sold:
            due[style] = sorted((r for r in items if r["PIECES TO MAKE"]), key=lambda r: size_key(r["SIZE"]))
    ranked = sorted(due.items(), key=lambda kv: (-sum(r["PIECES TO MAKE"] for r in kv[1]), kv[0]))
    return [r for _, items in ranked for r in items]


def shown(r: dict) -> dict:
    """A row as the workbook shows it. An unknown return rate stays empty."""
    return {**r, "A DAY": round(r["A DAY"], 2), "NET A DAY": round(r["NET A DAY"], 2),
            "RETURN %": None if r["RETURN %"] is None else round(r["RETURN %"] * 100, 1),
            "DAYS LEFT": None if r["DAYS LEFT"] is None else round(r["DAYS LEFT"], 1)}


def size_sheet(rows: list[dict]) -> tuple[list[str], list[list]]:
    """One line a style, one column a size: the pieces to make."""
    sizes = sorted({r["SIZE"] for r in rows if r["SIZE"]}, key=size_key)
    if any(not r["SIZE"] for r in rows):
        sizes.append("")
    styles: dict[str, Counter] = {}
    for r in rows:
        styles.setdefault(r["STYLE"], Counter())[r["SIZE"]] += r["PIECES TO MAKE"]
    lines = [[s, *(c[z] or None for z in sizes), sum(c.values())] for s, c in styles.items()]
    lines.append(["TOTAL", *(sum(c[z] for c in styles.values()) for z in sizes), sum(sum(c.values()) for c in styles.values())])
    return ["STYLE", *(z or "NO SIZE" for z in sizes), "TOTAL"], lines


def notes_of(plan: Plan, returns: Returns, making: dict | None, unnamed: int, unknown: Counter) -> list[str]:
    out = [f"Enough for {plan.lead} days of making and {plan.cover} days of sale after it, at the pace of the last {plan.sale_days} days"]
    if returns.read:
        out.append("Every returned piece is taken as sold again; a piece that comes back damaged has to be added by hand")
    else:
        out.append("No return figures could be read: the quantities are without returns, so they are on the high side")
    if returns.missing and returns.read:
        out.append("Return figures not there: " + ", ".join(returns.missing))
    out.append(f"Pieces being made are taken from {MAKING}" if making is not None else
               f"Pieces already being made are not known: put them in AGENT WORK/{FOLDER}/{MAKING} (columns SKU, QTY)")
    out.append("Sale and stock are OMSGuru's: SJIT and FBF (the portals' own warehouses) are not in them")
    if unknown:
        out.append(f"{sum(unknown.values())} units of {len(unknown)} SKUs are not in OMSGuru's stock file (combos, for one): on the sheet NOT IN STOCK FILE")
    if unnamed:
        out.append(f"{unnamed} units on order lines without a SKU are not counted")
    return out


def write(path: Path, rows: list[dict], ready: list[dict], ready_list: dict[str, int], unknown: Counter, notes: list[str]) -> Path:
    ready_rows = [{**shown(r), "PIECES THE PERIOD NEEDS": r["NEED"], "QTY ON THE READY STOCK LIST": ready_list[r["SKU"]]}
                  for r in sorted(ready, key=lambda r: (r["STYLE"], size_key(r["SIZE"])))]
    return write_sheets(path, [("SIZE SHEET", *size_sheet(rows)), ("REORDER LIST", LIST, [shown(r) for r in rows]),
                               ("READY STOCK", READY, ready_rows),
                               ("NOT IN STOCK FILE", ["SKU", "SOLD"], [[s, n] for s, n in sorted(unknown.items(), key=lambda x: (-x[1], x[0]))]),
                               ("NOTES", ["NOTE"], [[n] for n in notes])],
                        header_format=ACCENT2_HEADER, freeze=True, auto_width=True, autofilter=True)


def board(rows: list[dict], plan: Plan, notes: list[str], today: date, most: int = 300) -> dict:
    """The dashboard's figures (key `reorder`)."""
    styles: dict[str, list[dict]] = {}
    for r in rows:
        styles.setdefault(r["STYLE"], []).append(r)
    return {"date": today, "days": plan.sale_days, "lead": plan.lead, "cover": plan.cover, "pieces": sum(r["PIECES TO MAKE"] for r in rows),
            "skus": len(rows), "out": sum(1 for r in rows if not r["STOCK"]), "styles_count": len(styles), "notes": notes,
            "styles": [{"style": s, "pieces": sum(r["PIECES TO MAKE"] for r in items), "per_day": round(sum(r["A DAY"] for r in items), 1),
                        "sizes": [{"size": r["SIZE"] or r["SKU"], "make": r["PIECES TO MAKE"], "stock": r["STOCK"]} for r in items]}
                       for s, items in list(styles.items())[:most]]}


def message(b: dict, notes: list[str], top: int = 10) -> str:
    out = [f"🧵 <b>Reorder list · {b['date']:%d %b}</b>",
           f"To make: <b>{b['pieces']:,}</b> pieces · {b['styles_count']} styles · {b['skus']} sizes ({b['out']} of them out of stock)", ""]
    for s in b["styles"][:top]:
        out.append(f"• <b>{telegram.esc(s['style'])}</b> {s['pieces']} · " + telegram.esc(", ".join(f"{z['size']} {z['make']}" for z in s["sizes"])))
    if b["styles_count"] > top:
        out.append(f"and {b['styles_count'] - top} more styles in the Excel")
    if not b["styles"]:
        out.append("No style is due this week.")
    return "\n".join([*out, "", *(f"<i>{telegram.esc(n)}</i>" for n in notes)])


def run(args) -> int:
    today = date.today()
    plan = Plan(num("REORDER_SALE_DAYS", 30), num("REORDER_LEAD_DAYS", 15), num("REORDER_COVER_DAYS", 30), num("REORDER_MIN_SOLD", 10))
    work = Path(tempfile.mkdtemp(prefix="reorder_"))
    # the lists first: without the ready stock list its typed stock would pass for counted pieces
    updates = agent_folder(ready_stock.FOLDER)
    path = updates.download(ready_stock.LIST, work / ready_stock.LIST) if updates else None
    if path is None:
        raise RuntimeError(f"{ready_stock.LIST} not found in Drive AGENT WORK/{ready_stock.FOLDER}")
    ready_list = {s: q for s, q in ready_stock.read_list(path, empty=True).items() if q}
    folder = agent_folder(FOLDER, create=not args.no_upload)
    path = folder.download(MAKING, work / MAKING) if folder else None
    making = ready_stock.read_list(path, empty=True) if path else None
    returns = read_returns(DriveFolder(required("RETURN_DRIVE_FOLDER_ID")).subfolder("Template"), closed_months(today), work)

    client = clients.omsguru()
    blobs = []
    for wh in list(client.warehouses()) or [None]:
        if wh:
            client.set_warehouse(wh)
        blobs.append(client.export_inventory(wait_minutes=num("STOCK_EXPORT_WAIT_MINUTES", 12)))
    stock = stock_of(blobs)
    if not stock:
        raise RuntimeError("OMSGuru's inventory export has no SKU")
    days = [today - timedelta(days=i) for i in range(1, plan.sale_days + 1)]
    lines, _ = order_lines(client, days)
    sold, last, unnamed = sales_of(lines)
    if not sold:
        raise RuntimeError(f"OMSGuru gave no sale for the last {plan.sale_days} days")

    unknown = Counter({s: n for s, n in sold.items() if s not in stock and s not in ready_list})
    known = Counter({s: n for s, n in sold.items() if s not in unknown})
    every = work_out(known, last, stock, making or {}, returns, plan, days[-1])
    ready = [r for r in every if r["SKU"] in ready_list]
    rows = to_make([r for r in every if r["SKU"] not in ready_list], plan)
    notes = notes_of(plan, returns, making, unnamed, unknown)
    if ready:
        notes.append(f"{len(ready)} SKUs of the ready stock list are on a sheet of their own: their stock in OMSGuru is the figure typed there, not counted pieces")
    log.info("Reorder: %d SKUs sold, %d to make (%d pieces), %d ready stock, %d not in the stock file; returns of %d files, %d missing",
             len(sold), len(rows), sum(r["PIECES TO MAKE"] for r in rows), len(ready), len(unknown), len(returns.read), len(returns.missing))

    out = write(output_dir("reorder") / FILE, rows, ready, ready_list, unknown, notes)
    if not args.no_upload:
        folder.put(out, XLSX)
    figures = board(rows, plan, notes, today)
    text = message(figures, notes)
    if args.no_telegram:
        print(text)
        return 0
    dashboard.publish("reorder", figures)
    telegram.send(text)
    telegram.send_document(out, f"🧵 <b>Reorder list</b> · {today:%d %b %Y}")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py reorder", description="What to make, in which size and how many")
    p.add_argument("--no-upload", action="store_true", help="keep the workbook in output/reorder only (test run)")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    return run_bot("Reorder list", p, run, argv, key="reorder")
