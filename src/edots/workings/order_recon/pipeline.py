"""Order reconciliation (11:30 AM, daily): every order followed from the portal to the customer; only the stuck ones are listed.

  portal -> OMSGuru -> ERP packing -> packing video -> courier pickup -> delivery or return

The orders of the last ORDER_RECON_DAYS (60) days: OMSGuru's order list (every channel), the order and return reports the 9 AM batch
saved (Myntra every account, AJIO, Flipkart), the ERP's label prints and GRN and the VMS scans. Whatever looks stuck in them, and every
parcel on its way for 5 days, is then looked up at its courier, whose scans decide (couriers.py). Orders from before those days are
followed too while a portal still has their return open (sources.returns_known). Rules and day limits: steps.py.
It only reads: no portal is asked for a report, nothing is changed anywhere.

A source that fails, is old, or does not fit is left out and named; the parcels it would have told about are counted as
"Not judged", never as fine and never as stuck.

Output: AGENT WORK/ORDER RECON/ORDER RECON.xlsx (the same file every day: SUMMARY, STUCK ORDERS, NOT JUDGED, NOTES), a short Telegram
message with the Excel, and the dashboard's Stuck orders page.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..awb_tracker import project_registry
from ..core import clients, dashboard, telegram
from ..core.app import run_bot
from ..core.config import num, output_dir
from ..core.drive import agent_folder
from ..core.tables import pany_date, read_excel_text
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..morning.pipeline import channel_line
from ..sale.oms_sales import order_lines
from . import couriers, sources, steps

log = logging.getLogger("bindal.order_recon")

FOLDER = "ORDER RECON"
FILE = "ORDER RECON.xlsx"
SUMMARY, STUCK, UNKNOWN, NOTES = "SUMMARY", "STUCK ORDERS", "NOT JUDGED", "NOTES"
SCAN_DAYS = 15              # days of VMS scans read; an older label with no scan is not judged on video
DASH_ROWS = 300             # orders per step on the dashboard (the oldest); the Excel holds every one
SHORT = dict(zip(steps.STEPS, ["Not in OMSGuru", "Not packed", "No video", "Not picked up", "Stopped on way", "Return stopped"]))


def attempt(name: str, consequence: str, notes: list[str], read):
    """read(), or None with the failure named and what it means for the list."""
    try:
        return read()
    except Exception as exc:  # noqa: BLE001 - the other steps still count
        log.exception("%s not read", name)
        notes.append(f"{name} not read: {consequence} ({str(exc)[:100]})")
        return None


def build(oms: pl.DataFrame, portal: pl.DataFrame, now: datetime, first: date, notes: list[str], *,
          labels: dict[str, date] | None, grn: set[str] | None, scans: set[str] | None, scans_from: date | None,
          alias: dict[str, str], ask, orders: set[str] | None = None, known: sources.Returns | None = None,
          received=None) -> tuple[pl.DataFrame, list[pl.DataFrame]]:
    """(every parcel with its STATE, the list rows); a source that does not fit is named and left out. ask: the parcels to look up ->
    {ID: [couriers.Word]}, or None when no courier could be asked. grn / orders: the AWBs / the orders booked back in. known: the
    portals' return registers. received: the returns about to be listed -> {ID: OMSGuru's status}, True = received, None = not answered."""
    today, known = now.date(), known or sources.Returns()
    home = known.home
    parcels = steps.portal_parcels(portal)
    _, lost = steps.match(oms, parcels)
    left_out = set()
    for (p, a), (n, gone) in sorted(steps.matched_share(parcels, lost, today).items()):
        if n and (n - gone) / n < steps.MATCHED:
            left_out.add((p, a))
            notes.append(f"{p.title()} {a}".strip() + f": only {n - gone} of {n} portal orders found in OMSGuru, its order report is left out")
    for p, a in left_out:
        parcels = parcels.filter(~((pl.col("PORTAL") == p) & (pl.col("ACCOUNT") == a)))
    x, lost = steps.match(oms, parcels)
    # OMSGuru is read a day earlier than the portals, so that a line at midnight of the first day has its partner
    x = x.filter(pl.col("DAY") >= first)
    older = steps.portal_parcels(known.older)
    x = steps.with_open_returns(x, older.filter(pl.col("PORTAL") == "MYNTRA"))
    x = pl.concat([x, steps.older_parcels(older, x)])
    x = steps.with_erp(x, labels, (grn or set()).union(*[s for s in home.values() if s]), scans, alias, orders)
    x = steps.with_register(x, known.ids)
    erp_ok = set()
    if labels is not None:
        for c, (n, k) in sorted(steps.erp_channels(x).items()):
            if k / n >= steps.LABELLED:
                erp_ok.add(c)
            else:
                notes.append(f"{c}: {k} of {n} sent parcels have an ERP label, so a missing label is not listed")
    followed = {c for c, (n, k) in steps.followed_channels(x, today).items() if n and k / n >= steps.FOLLOWED}
    if quiet := sorted(set(x.filter(pl.col("PORTAL") == "")["CHANNEL"]) - followed):
        notes.append(f"{', '.join(quiet)}: no portal report and OMSGuru does not follow the delivery, so only the courier's tracking is used")
    if scans is not None and scans_from:
        due = x.filter((pl.col("PORTAL") == "MYNTRA") & pl.col("usable") & pl.col("LABEL").is_between(scans_from, today, closed="left"))
        if due.height and due["video"].mean() < steps.LABELLED:     # type: ignore[operator]
            notes.append(f"VMS: only {int(due['video'].sum())} of {due.height} labelled Myntra parcels have a scan, so a missing video is not listed")
            scans_from = None
    judged = steps.judge(x, now, erp_ok=erp_ok, followed=followed, grn_read=grn is not None,
                         scans_from=scans_from if scans is not None else None)
    if unknown := sorted(set(judged.filter(~pl.col("o_known"))["OMSGURU STATUS"])):
        notes.append(f"OMSGuru status not known, not judged: {', '.join(unknown)[:200]}")
    looked = judged
    words = ask(couriers.to_ask(judged, today)) or {}
    judged = steps.returns_told(couriers.settle(judged, words, today, grn is not None), {k for k, v in home.items() if v is None}, known.open)
    judged = steps.missing_pieces(steps.with_register(judged, known.ids))
    for r in steps.open_not_listed(judged, known.open, today).head(500).iter_rows():
        log.debug("Open at the portal, not listed: %s", " | ".join(map(str, r)))
    judged = steps.with_receipts(judged, received(judged.filter(pl.col("STATE") == steps.NOT_BACK)) if received else {}, known.claims)
    moves = Counter((c, a, k, b) for c, a, k, b in zip(looked["CHANNEL"], looked["STATE"], judged["KIND"], judged["STATE"]) if k)
    for (channel, was, kind, now_), n in sorted(moves.items(), key=lambda t: -t[1]):
        log.info("Courier's word: %4d x %s: %s, %s -> %s", n, channel, was, kind, now_)
    dark = judged.filter(pl.col("STATE") == steps.NOT_JUDGED).group_by("CHANNEL").len().sort("len", "CHANNEL", descending=[True, False])
    if dark.height:
        notes.append(f"{dark['len'].sum()} parcels not judged, no source or courier says where they are: "
                     + ", ".join(f"{c} {n}" for c, n in dark.iter_rows()))
    return judged, [steps.lost_rows(lost.filter(pl.col("DAY") >= first), today, left_out), steps.stuck_rows(judged)]


def previous(path: Path | None) -> pl.DataFrame | None:
    """The last list's ids with their FIRST LISTED day."""
    if path is None:
        return None
    d = read_excel_text(path, STUCK)
    if not {*steps.ID, "FIRST LISTED"} <= set(d.columns):
        return None
    return d.select(*steps.ID, pany_date(pl.col("FIRST LISTED")).dt.date().alias("FIRST LISTED"))


def write(path: Path, table: pl.DataFrame, rows: pl.DataFrame, unknown: pl.DataFrame, notes: list[str]) -> Path:
    return write_sheets(path, {SUMMARY: (table.columns, table.iter_rows()), STUCK: (rows.columns, rows.iter_rows()),
                               UNKNOWN: (unknown.columns, unknown.iter_rows()), NOTES: (["NOTE"], [[n] for n in notes])},
                        header_format=ACCENT2_HEADER, freeze=True, autofilter=True, auto_width=True, max_width=45)


def message(rows: pl.DataFrame, table: pl.DataFrame, fresh: int | None, first: date, now: datetime, notes: list[str],
            saved: bool) -> str:
    n = Counter(rows["STUCK AT"])
    lines = [f"🧭 <b>Order reconciliation · {now:%d %b}</b>",
             f"<i>orders since {first:%d %b}: {table['PARCELS'][-1]} parcels in OMSGuru</i>",
             f"Stuck: <b>{rows.height}</b>" + (f" · new today {fresh}" if fresh is not None else ""),
             f"Late but still moving, not counted: {table[steps.LATE.upper()][-1]}"]
    body = [f"{'Stuck at':<18}{'Orders':>6}", *[f"{SHORT[s]:<18}{n[s]:>6}" for s in steps.STEPS]]
    lines.append("<pre>" + telegram.esc("\n".join(body)) + "</pre>")
    if saved:
        lines.append(f"Every order: Drive AGENT WORK/{FOLDER}/{FILE}")
    if notes:
        lines += ["", *[f"⚠️ {telegram.esc(x)}" for x in notes]]
    return "\n".join(lines)


def dashboard_data(rows: pl.DataFrame, table: pl.DataFrame, fresh: int | None, first: date, now: datetime, notes: list[str]) -> dict:
    count = Counter(rows["STUCK AT"])
    top = rows.group_by("STUCK AT", maintain_order=True).head(DASH_ROWS)
    return {"at": now, "from": first, "parcels": table["PARCELS"][-1], "stuck": rows.height, "new": fresh,
            "late": table[steps.LATE.upper()][-1], "not_judged": table[steps.NOT_JUDGED.upper()][-1],
            "steps": [{"step": s, "n": count[s], "todo": steps.TODO[s]} for s in steps.STEPS],
            "channels": [{"channel": r["CHANNEL"], "parcels": r["PARCELS"], "n": [r[s.upper()] for s in steps.STEPS]}
                         for r in table.head(-1).iter_rows(named=True)],
            "orders": [{"step": steps.STEPS.index(r["STUCK AT"]), "channel": r["CHANNEL"], "order": r["ORDER ID"] or r["PORTAL ORDER ID"],
                        "awb": r["AWB"], "sku": r["SKU"], "since": r["STUCK SINCE"], "days": r["DAYS"],
                        "status": r["COURIER SAYS"] or r["PORTAL STATUS"] or r["OMSGURU STATUS"], "courier": r["CARRIED BY"], "scan": r["LAST SCAN"],
                        "todo": r["WHAT TO DO"] if r["WHAT TO DO"] != steps.TODO[r["STUCK AT"]] else None,
                        "new": fresh is not None and r["FIRST LISTED"] == now.date()}
                       for r in top.iter_rows(named=True)],
            "notes": notes}


def run(args) -> int:
    now = datetime.now()
    today = now.date()
    first = today - timedelta(days=int(num("ORDER_RECON_DAYS", 60)))
    work = Path(tempfile.mkdtemp(prefix="order_recon_"))
    notes: list[str] = []

    # OMSGuru is the middle of the way: without it nothing can be said, so its failure stops the run
    client = clients.omsguru()
    lines, names = order_lines(client, [first - timedelta(days=1) + timedelta(days=i) for i in range((today - first).days + 2)])
    if not lines:
        raise RuntimeError("OMSGuru gave no order")
    oms = steps.oms_parcels(lines, {k: channel_line(v) for k, v in names.items()})
    portal = sources.portals(first, today - timedelta(days=1), work, notes)
    erp = attempt("ERP", "packing, video and returns to the warehouse are not checked", notes,
                  lambda: sources.erp_data(first - timedelta(days=1)))
    known = sources.returns_known(first, today, work, notes)
    scans_from = today - timedelta(days=SCAN_DAYS)
    scans = attempt("VMS", "packing videos are not checked", notes, lambda: sources.vms_scans(scans_from, today))
    alias = attempt("VMS workbook", "Myntra parcels with another courier's number are not checked in the ERP or VMS", notes,
                    sources.myntra_numbers)

    def ask(looked: pl.DataFrame):
        own = attempt("OMSGuru order pages", "returns with no AWB of their own are not judged", notes, lambda: sources.return_awbs(client, looked)) or {}
        return attempt("Couriers' tracking", "no parcel is called stuck on its way today", notes,
                       lambda: couriers.ask(looked, own, project_registry(), notes))
    judged, parts = build(oms, portal, now, first, notes, labels=erp[0] if erp else None, grn=erp[1] if erp else None,
                          scans=scans, scans_from=scans_from, alias=alias or {}, ask=ask, orders=erp[2] if erp else None, known=known,
                          received=lambda listed: sources.received(client, listed))

    folder = agent_folder(FOLDER, create=not args.no_upload)
    before = attempt("Yesterday's list", "every order counts as listed today", notes,
                     lambda: previous(folder.download(FILE, work / "before.xlsx") if folder else None))
    rows = steps.finish(parts, before, today)
    # new today: only against a list of an earlier day (on the very first day everything would look new)
    compared = before is not None and before.filter(pl.col("FIRST LISTED") < today).height > 0
    fresh = rows.filter(pl.col("FIRST LISTED") == today).height if compared else None
    table = steps.channel_table(judged, rows)
    unknown = steps.not_judged_rows(judged)
    path = write(output_dir("order_recon") / FILE, table, rows, unknown, notes)
    log.info("Order reconciliation: %d parcels, %d stuck, %s new; %s", judged.height, rows.height, fresh, dict(Counter(rows["STUCK AT"])))
    for r in rows.head(200).iter_rows(named=True):
        log.debug("Stuck: %s", " | ".join(str(r[c]) for c in ("STUCK AT", "CHANNEL", "ORDER ID", "AWB", "STUCK SINCE", "CARRIED BY", "COURIER SAYS", "LAST SCAN", "OMSGURU STATUS", "PORTAL STATUS", "WHAT TO DO")))
    for r in unknown.head(300).iter_rows(named=True):
        log.debug("Not judged: %s", " | ".join(str(r[c]) for c in ("CHANNEL", "ORDER ID", "AWB", "ORDER DATE", "WHY", "CARRIED BY", "COURIER SAYS", "LAST SCAN", "OMSGURU STATUS", "PORTAL STATUS")))
    if not args.no_upload and folder:
        folder.put(path, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    text = message(rows, table, fresh, first, now, notes, saved=not args.no_upload)
    if args.no_telegram:
        print(text)
        return 0
    telegram.send(text)
    telegram.send_document(path, f"📎 <b>Order reconciliation</b> · {rows.height} stuck orders")
    if not args.no_upload:
        dashboard.publish("order_recon", dashboard_data(rows, table, fresh, first, now, notes))
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py order-recon", description="Orders stuck between two steps, portal to delivery or return")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    p.add_argument("--no-upload", action="store_true", help="a trial: Drive and the dashboard keep the last list")
    return run_bot("Order reconciliation", p, run, argv, key="order_recon")
