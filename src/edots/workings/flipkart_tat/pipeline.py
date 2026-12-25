"""Flipkart dispatch TAT (6 PM): the AJIO TAT working for the Flipkart channel, sheet only.

Orders = OMSGuru's Flipkart channel (FLIPKART_CHANNEL_IDS, 37863), the last FK_TAT_DAYS (4) days
plus master orders whose pickup is still open. Deadline = OMSGuru's SLA Date of the order (Flipkart's
dispatch-by, 4 PM). Processing is on time when ready by the end of that day, the pickup when Ekart's
first movement scan ("Dispatched to ...", after "Shipment Created") is by the SLA time; the status
rules are the AJIO engine's (ajio_tat/tat_engine.py).

What Telegram and the dashboard say (week()) is of the last WEEK (7) days due: an order left in time when Ekart had it on its due day.
Ekart's first movement scan comes minutes after the 4 PM pickup, so a scan held to 4 PM would call almost every order late; and the
master goes back to 26 Oct 2026, so a total of all of it says nothing about now (until 25 Dec 2026 both were shown: 43 % in time).

The master is FLIPKART_TAT_MASTER.xlsx in Drive AGENT WORK/FLIPKART (Summary, TAT Report, Late
Orders), updated in place every run. No Flipkart ticket, no form: the sheet and a Telegram summary.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from datetime import datetime, timedelta
from pathlib import Path

import polars as pl

from ..ajio_tat.pipeline import (XLSX, awbs_to_track, more_orders, open_before, pickup_pending, read_master_xlsx, save_master_xlsx,
                                 telegram_report, track, warehouse_ids)
from ..ajio_tat.tat_engine import (apply_status, apply_tracking, build_report, merge_master, needs_oms_refresh,
                                   normalize_master, parse_oms)
from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import csv_list, num, output_dir
from ..portals.omsguru import OmsGuruClient

log = logging.getLogger("bindal.flipkart_tat")

AREA = "FLIPKART"
WEEK = 7                    # due days the dashboard and Telegram judge
MASTER_NAME = "FLIPKART_TAT_MASTER.xlsx"
TITLE = "Flipkart Dispatch TAT Summary"
RULE = ("Rule: dispatch by Flipkart's SLA (OMSGuru SLA Date, usually 4 PM): processing by the end of that day, "
        "Ekart pickup (first movement scan) by the SLA time.")


def fetch_oms(start: datetime, end: datetime, skip_channel_orders: set[str], extra: list[str] = ()):
    client = OmsGuruClient.from_env(workers=num("OMSGURU_WORKERS", 6))
    client.login()
    channels = csv_list("FLIPKART_CHANNEL_IDS", "37863")
    log.info("Listing Flipkart orders %s -> %s (channels %s)", start, end, channels)
    o, hist, errors = client.fetch_window(start, end, channels, warehouse_ids(), skip_channel_orders)
    if extra:
        o, hist, errors = more_orders(client, list(extra), o, hist, errors)
    log.info("%d Flipkart order lines fetched", o.height)
    hist = hist.with_columns(pl.col("Timestamp").cast(pl.Utf8).str.strip_chars()
                             .str.to_datetime("%B %d, %Y %I:%M:%S %p", strict=False, time_unit="us").alias("ts"))
    return o, hist, errors


def sla_deadlines(o: pl.DataFrame) -> pl.DataFrame:
    """Invoice No (OMSGuru's input identifier) -> the order's SLA Date (_sla), one row per invoice."""
    if not o.height:
        return pl.DataFrame(schema={"Invoice No": pl.Utf8, "_sla": pl.Datetime("us")})
    return (o.unique("Input Identifier", keep="first", maintain_order=True)
             .select(pl.col("Input Identifier").cast(pl.Utf8).alias("Invoice No"), parse_oms(pl.col("SLA Date")).alias("_sla"))
             .filter(pl.col("_sla").is_not_null()))


def week(df: pl.DataFrame, now: datetime) -> dict:
    """The orders due in the last WEEK complete days: how many left on their due day, and of the others whose fault it was; and what is
    past its time now (of the last TRACK_DAYS order days; an older one is no parcel of today). A parcel Ekart gives no pickup time for is
    counted apart, never late."""
    today = now.replace(hour=0, minute=0, second=0, microsecond=0)
    first, last = today - timedelta(days=WEEK), today - timedelta(days=1)
    live = df.filter((pl.col("Pickup Status") != "Cancelled").fill_null(True))
    due = pl.col("Dispatch Deadline").dt.truncate("1d")
    x = live.filter(due.is_between(first, last)).select(
        (pl.col("Pickup Time").dt.truncate("1d") <= due).fill_null(False).alias("left"),
        (pl.col("Pickup Status") == "Picked (Time N/A)").fill_null(False).alias("no_time"),
        (pl.col("Process Status") != "On Time").fill_null(True).alias("ours"))
    late = ~pl.col("left") & ~pl.col("no_time")
    n = x.select(pl.len().alias("orders"), pl.col("left").sum(), pl.col("no_time").sum(), (late & pl.col("ours")).sum().alias("ours"),
                 (late & ~pl.col("ours")).sum().alias("courier")).row(0, named=True)
    recent = live.filter((pl.col("Order Time") >= today - timedelta(days=num("TRACK_DAYS", 15))).fill_null(False))
    known = n["orders"] - n["no_time"]
    return {"from": first.date(), "to": last.date(), **{k: int(v) for k, v in n.items()},
            "tat_pct": round(100 * n["left"] / known, 1) if known else None,
            "waiting": recent.filter(pickup_pending(now)).height,
            "not_processed": recent.filter((pl.col("Process Status") == "Not Processed") & (pl.col("Dispatch Deadline") < now)).height}


def master_folder():
    from ..core.drive import agent_folder
    return agent_folder(AREA, create=True)


def run(args) -> int:
    out = output_dir("flipkart_tat")
    # the working copy stays off Google Drive for desktop (see ajio_tat: a file saved under G:\My Drive came out damaged)
    work = (out if "my drive" not in str(out).lower() else Path(tempfile.gettempdir()) / "bindal" / "flipkart_tat")
    copy = work / "drive" / MASTER_NAME
    folder = drive = None
    if args.no_drive:
        copy = out / MASTER_NAME
    else:
        from ..core.drive import DriveFile
        folder = master_folder()
        found = folder.children().get(MASTER_NAME)
        drive = DriveFile(found["id"]) if found else None
        if not found:
            log.info("No %s in AGENT WORK/%s yet: it will be created", MASTER_NAME, AREA)

    # 1) master
    old, old_as_of = read_master_xlsx(drive.download(copy, need_edit=True) if drive else copy)
    log.info("Master loaded: %d orders", old.height)

    # 2) OMSGuru: order pages only for orders that are new or still open
    old_status = apply_status(old, datetime.now()) if old.height else old.with_columns(pl.lit(None, dtype=pl.Utf8).alias("Pickup Status"))
    complete = set(old_status.filter(~needs_oms_refresh())["Order ID"].drop_nulls().cast(pl.Utf8).to_list())
    today = datetime.now().replace(hour=0, minute=0, second=0, microsecond=0)
    end = (datetime.strptime(args.to_date, "%Y-%m-%d") if args.to_date else today) + timedelta(days=1)
    start = datetime.strptime(args.from_date, "%Y-%m-%d") if args.from_date else today - timedelta(days=args.days)
    o, hist, errors = fetch_oms(start, end, complete, open_before(old_status, start, unpacked=True))

    # 3) Ekart tracking where the pickup is not confirmed yet
    pairs = awbs_to_track(o, old_status)
    (summ, ev), n_awbs, track_errors = track(pairs)
    errors += track_errors
    build_now = datetime.now()
    new, as_of = (normalize_master(None), build_now) if not o.height else build_report(o, hist, summ, ev, now=build_now)

    # 4) merge; the deadline is Flipkart's SLA, not AJIO's 10:10 rule
    new = (new.join(sla_deadlines(o), on="Invoice No", how="left", maintain_order="left")
              .with_columns(pl.col("_sla").alias("Dispatch Deadline")).drop("_sla"))
    merged, stats = merge_master(old, new)
    merged = apply_tracking(merged, summ, ev)
    no_sla = int(merged["Dispatch Deadline"].is_null().sum())
    if no_sla:
        log.warning("%d orders without an SLA Date in OMSGuru", no_sla)
    if ev.height:
        as_of = max(as_of, ev["ts"].max())
    if old_as_of is not None:
        as_of = max(as_of, old_as_of)
    df = apply_status(merged, as_of)
    note = (f"OMSGuru Flipkart {start:%d-%b} to {end - timedelta(days=1):%d-%b} ({o.height} lines read) "
            f"+ Ekart tracking ({n_awbs} open AWBs)")
    log.info("Master after merge: %d (new %d, updated %d, kept %d)", df.height, stats["new"], stats["updated"],
             stats["kept (not in input)"])

    # 5) the sheet
    save_master_xlsx(df, copy, note, as_of, title=TITLE, rule=RULE)
    if drive:
        drive.upload(copy)
    elif folder:
        folder.put(copy, XLSX)
    (out / "errors.log").write_text("\n".join(errors), encoding="utf-8")

    w = week(df, datetime.now())
    report = telegram_report(df, now=datetime.now()).replace("AJIO Dispatch", "Flipkart Dispatch", 1)
    pct = "not known" if w["tat_pct"] is None else f"{w['tat_pct']:.1f}%"
    report += (f"\n\nLeft on their due day, {w['from']:%d %b} to {w['to']:%d %b}: <b>{pct}</b> of {w['orders'] - w['no_time']:,}"
               f" · sheet: AGENT WORK/{AREA}/{MASTER_NAME}")
    if errors:
        report += f"\n\u26a0\ufe0f {len(errors)} order page / tracking lookups failed (they keep their last status)"
    if args.no_telegram:
        print(report)
    else:
        telegram.send(report)
        dashboard.publish("flipkart_tat", {"at": datetime.now(), **w, "failed": len(errors)})
    for result, n in df.group_by("TAT Result").len().sort("len", descending=True, maintain_order=True).iter_rows():
        print(f"{result}  {n}")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py flipkart-tat", description="Flipkart dispatch TAT (sheet only)")
    p.add_argument("--days", type=int, default=num("FK_TAT_DAYS", 4),
                   help="OMSGuru window: today plus this many previous days (default 4)")
    p.add_argument("--from", dest="from_date", help="OMSGuru order date from, YYYY-MM-DD")
    p.add_argument("--to", dest="to_date", help="OMSGuru order date to, YYYY-MM-DD (default today)")
    p.add_argument("--no-drive", action="store_true", help="local master in output/flipkart_tat only")
    return run_bot("Flipkart Dispatch TAT report", p, run, argv)


if __name__ == "__main__":
    raise SystemExit(main())
