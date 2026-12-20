"""Ready stock order tracking (10:01 AM daily; owner, 8 Dec 2026): every OMSGuru order of a ready stock SKU, with its status.

  Drive AGENT WORK/READY STOCK ORDER TRACKING/READY STOCK MASTER SHEET.xlsx   SKU, PARTY NAME: the ready stock SKUs
  Drive AGENT WORK/READY STOCK ORDER TRACKING/ORDER SHEET.xlsx                one sheet per order month (DEC-26):
                                                                             DATE, PACKLOG DATE, PORTAL, ORDER ID, SKU, QTY, STATUS, REMARK

One row per order and SKU, never twice. Each run reads OMSGuru's order list (every warehouse, every channel) from
READY_STOCK_DAYS days back (never before 1 Dec 2026), adds the new orders and sets the status of the ones it read
again; a row it did not read keeps what it had, and REMARK (the team's column) is never changed. The master is the
only list (owner, 20 Dec 2026: "jo sku excel me hoge vahi hona chahiye"): a row whose SKU the master no longer lists
(removed or renamed there) leaves the sheet on the next run.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from datetime import date, datetime, timedelta
from pathlib import Path

from python_calamine import CalamineWorkbook

from ultron.portals.omsguru_orders import channel_names, order_lines_range

from ..core import clients, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import env
from ..core.drive import XLSX, agent_folder
from ..core.xlsx import write_sheets

log = logging.getLogger("bindal.ready_stock_orders")

FOLDER = "READY STOCK ORDER TRACKING"
MASTER = "READY STOCK MASTER SHEET.xlsx"
ORDERS = "ORDER SHEET.xlsx"
HEAD = ["DATE", "PACKLOG DATE", "PORTAL", "ORDER ID", "SKU", "QTY", "STATUS", "REMARK"]
# DATE: order date and time (owner, 8 Dec 2026); PACKLOG DATE: the time OMSGuru's Pack Log batch was made (owner, 9 Dec 2026)
ADDED = {"PACKLOG DATE"}            # a column added later: a sheet written before it gets it blank
FIRST_DAY = date(2026, 12, 1)       # the owner's start (8 Dec 2026)
SHOW_SKUS = 10                      # more new-order SKUs than this go to Telegram as a sheet (owner, 8 Dec 2026)


def norm(v) -> str:
    return str(v if v is not None else "").strip().upper()


def read_master(path: Path) -> dict[str, str]:
    """SKU -> PARTY NAME of the first sheet."""
    with CalamineWorkbook.from_path(str(path)) as wb:
        rows = wb.get_sheet_by_index(0).to_python(skip_empty_area=False)
    head = [norm(v) for v in rows[0]] if rows else []
    if "SKU" not in head:
        raise ValueError(f"{MASTER} needs a SKU column")
    s, p = head.index("SKU"), head.index("PARTY NAME") if "PARTY NAME" in head else None
    out = {norm(r[s]): (str(r[p]).strip() if p is not None and r[p] is not None else "") for r in rows[1:] if norm(r[s])}
    if not out:
        raise ValueError(f"{MASTER} lists no SKU")
    return out


def as_when(v) -> datetime | None:
    """A DATE cell as a date with its time (an old row with only a day: midnight)."""
    if isinstance(v, datetime):
        return v
    if isinstance(v, date):
        return datetime(v.year, v.month, v.day)
    for fmt in ("%d-%m-%Y %I:%M %p", "%d-%m-%Y %H:%M", "%d-%m-%Y", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d", "%d/%m/%Y", "%d-%b-%Y"):
        try:
            return datetime.strptime(str(v).strip(), fmt)
        except ValueError:
            pass
    return None


def read_orders(path: Path | None) -> tuple[list[str], dict[str, list[list]]]:
    """(sheet names in order, sheet -> its rows in HEAD's order). The file's other columns are not the bot's: a sheet
    without HEAD's columns stops the run, so nothing of the team's is lost."""
    if path is None:
        return [], {}
    names, out = [], {}
    with CalamineWorkbook.from_path(str(path)) as wb:
        for name in wb.sheet_names:
            rows = wb.get_sheet_by_name(name).to_python(skip_empty_area=False)
            head = [norm(v) for v in rows[0]] if rows else []
            if not head:
                continue
            missing = [h for h in HEAD if h not in head and h not in ADDED]
            if missing:
                raise ValueError(f"{ORDERS} sheet {name} has no column {', '.join(missing)}: nothing changed")
            idx = [head.index(h) if h in head else None for h in HEAD]
            body = []
            for r in rows[1:]:
                row = [r[i] if i is not None and i < len(r) else "" for i in idx]
                if any(str(v).strip() for v in row if v is not None):
                    row[0] = as_when(row[0]) or row[0]
                    row[1] = as_when(row[1]) or row[1]
                    body.append(row)
            names.append(name)
            out[name] = body
    return names, out


def month_sheet(day: date) -> str:
    return f"{day:%b-%y}".upper()


def is_ready(sku: str, skus: dict[str, str]) -> bool:
    """The master lists styles (DRESS-YC-B40), an order the size too (DRESS-YC-B40-L): the style or one of its sizes."""
    return sku in skus or sku.rsplit("-", 1)[0] in skus


def ready_lines(lines: list[dict], skus: dict[str, str], portals: dict[str, str]) -> dict[tuple[str, str], list]:
    """(ORDER ID, SKU) -> [DATE, PACKLOG DATE, PORTAL, ORDER ID, SKU, QTY, STATUS] of the order lines of a ready stock style, SKU with
    its size. An order listed on two lines with the same SKU is one row: its pieces added, its statuses named."""
    out: dict[tuple[str, str], list] = {}
    for r in lines:
        for sku, qty in r["skus"]:
            if not r["order"] or not is_ready(sku, skus):
                continue
            key = (norm(r["order"]), sku)
            row = out.get(key)
            if row is None:
                out[key] = [r["ordered"], r.get("packed") or "", portals.get(r["channel"], r["channel"]), r["order"], sku, qty, r["status"]]
            else:
                row[5] += qty
                row[1] = row[1] or r.get("packed") or ""
                if r["status"] and r["status"] not in row[6].split(" / "):
                    row[6] = f"{row[6]} / {r['status']}" if row[6] else r["status"]
    return out


def merge(names: list[str], sheets: dict[str, list[list]], found: dict[tuple[str, str], list], skus: dict[str, str]
          ) -> tuple[list[str], dict[str, list[list]], list[list], int, int]:
    """The sheets with the orders found: (names, sheets, the new rows, statuses changed, rows removed). A row already there
    gets the new status (and QTY); REMARK stays. A row whose SKU the master no longer lists is removed: the master is the
    only list of ready stock SKUs (owner, 20 Dec 2026). Rows never move between sheets; each sheet is sorted by DATE,
    then ORDER ID."""
    # an order and SKU already there twice (on any sheet) keeps its first row only (owner: never an order twice)
    where: dict[tuple[str, str], list] = {}
    removed = 0
    for name in names:
        keep = []
        for row in sheets[name]:
            key = (norm(row[3]), norm(row[4]))
            if not is_ready(key[1], skus):
                removed += 1
                continue
            if key not in where:
                where[key] = row
                keep.append(row)
        sheets[name] = keep
    added: list[list] = []
    changed = 0
    for key, new in found.items():
        row = where.get(key)
        if row is not None:
            changed += str(row[6] or "") != new[6]
            row[0], row[5], row[6] = new[0], new[5], new[6]   # DATE: the order time (rows from before had only the day)
            row[1] = new[1]                                    # PACKLOG DATE: OMSGuru's, blank until packed
            continue
        name = month_sheet(new[0])
        if name not in sheets:
            sheets[name] = []
            names.append(name)
        sheets[name].append([*new, ""])
        added.append(new)
    for name in sheets:
        sheets[name].sort(key=lambda r: (r[0] if isinstance(r[0], datetime) else datetime.max, str(r[3])))
    return names, sheets, added, changed, removed


def run(args) -> int:
    today = date.today()
    first = max(FIRST_DAY, today - timedelta(days=int(env("READY_STOCK_DAYS", "45"))))
    if args.since:
        first = max(FIRST_DAY, datetime.strptime(args.since, "%Y-%m-%d").date())
    work = Path(tempfile.mkdtemp(prefix="ready_stock_orders_"))
    root = agent_folder(FOLDER)
    master = root.download(MASTER, work / MASTER) if root else None
    if master is None:
        raise RuntimeError(f"AGENT WORK/{FOLDER}/{MASTER} not found: nothing changed")
    skus = read_master(master)
    names, sheets = read_orders(root.download(ORDERS, work / "in" / ORDERS))

    client = clients.omsguru()
    lines = order_lines_range(client, first, today, [])
    portals = channel_names(client)
    found = ready_lines(lines, skus, portals)
    log.info("%d OMSGuru order lines %s..%s, %d of ready stock SKUs", len(lines), first, today, len(found))
    rec = rust_shadow.start("ready-stock-orders")
    record_inputs(rec, today, first, skus, names, sheets, lines, portals, found)
    names, sheets, added, changed, removed = merge(names, sheets, found, skus)

    out = write_sheets(work / ORDERS, [(n, HEAD, sheets[n]) for n in names], bold_header=True, freeze=True,
                       autofilter=True, auto_width=True, datetime_format="dd-mm-yyyy hh:mm AM/PM")
    if args.no_upload:
        print(f"Not uploaded: {out}")
    else:
        root.put(out, XLSX)
    total = sum(len(r) for r in sheets.values())
    units = new_units(added)
    text = (f"📦 <b>Ready stock orders · {today:%d %b %Y}</b>\n\n"
            f"Orders read: {first:%d %b} - {today:%d %b} ({len(found)} order lines of ready stock)\n"
            f"➕ New: <b>{len(added)}</b> orders, {sum(units.values())} pieces, {len(units)} SKUs\n"
            f"🔄 Status changed: <b>{changed}</b>\n📋 In the sheet: {total}")
    if removed:
        text += f"\n🗑 Removed: <b>{removed}</b> rows of SKUs no longer in {MASTER}"
    # the new orders' SKUs (owner, 8 Dec 2026): in the message up to SHOW_SKUS, more as a sheet
    listed = bool(units) and len(units) <= SHOW_SKUS
    if listed:
        text += "\n\n<b>New orders by SKU</b>\n" + "\n".join(f"• {telegram.esc(k)}: {v}" for k, v in units.items())
    elif units:
        text += f"\n\n{len(units)} SKUs: see the sheet below"
    text += f"\n\n📁 Drive: AGENT WORK / {FOLDER} / {ORDERS}"
    rec.put("out", {"names": names, "sheets": rust_shadow.pairs(sheets), "added": added, "changed": changed,
                    "removed": removed, "total": total, "units": rust_shadow.pairs(units), "text": text})
    rec.save()
    print(text) if args.no_telegram else telegram.send(text)
    if units and not listed:
        sheet = write_sheets(work / f"NEW ORDERS {today:%d-%m-%Y}.xlsx",
                             [("BY SKU", ["SKU", "QTY"], list(units.items())), ("NEW ORDERS", HEAD[:7], added)],
                             bold_header=True, freeze=True, autofilter=True, auto_width=True, datetime_format="dd-mm-yyyy hh:mm AM/PM")
        if args.no_telegram:
            print(f"New orders sheet: {sheet}")
        else:
            telegram.send_document(sheet, f"Ready stock new orders · {today:%d %b %Y}: {len(units)} SKUs")
    return 0


def record_inputs(rec, today: date, first: date, skus: dict[str, str], names: list[str], sheets: dict[str, list[list]],
                  lines: list[dict], portals: dict[str, str], found: dict[tuple[str, str], list]) -> None:
    """What the rules read, for the Rust shadow (core/rust_shadow.py, rust/docs/shadows.md); before merge() changes
    the sheets."""
    if not rec.on:
        return
    rec.put("today", today)
    rec.put("first", first)
    rec.put("skus", sorted(skus))
    rec.put("in", {"names": names, "sheets": rust_shadow.pairs(sheets)})
    rec.put("lines", [{"order": r["order"], "ordered": r["ordered"], "packed": r.get("packed"), "channel": r["channel"],
                       "status": r["status"], "skus": r["skus"]} for r in lines])
    rec.put("portals", portals)
    rec.put("found", [[list(k), v] for k, v in found.items()])


def new_units(added: list[list]) -> dict[str, int]:
    """SKU -> pieces of the new orders, most first."""
    out: dict[str, int] = {}
    for row in added:
        out[row[4]] = out.get(row[4], 0) + int(row[5] or 0)
    return dict(sorted(out.items(), key=lambda kv: (-kv[1], kv[0])))


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py ready-stock-orders",
                                description="Orders of the ready stock SKUs from OMSGuru into ORDER SHEET.xlsx, with their status")
    p.add_argument("--since", default="", help="read orders from this day (YYYY-MM-DD; never before 2026-12-01)")
    p.add_argument("--no-upload", action="store_true", help="write the sheet locally, do not put it on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    return run_bot("Ready stock orders", p, run, argv, key="ready-stock-orders")
