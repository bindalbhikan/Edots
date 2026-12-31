"""AJIO's delay penalty (its mails of 14-17 Dec 2026): Rs 150 for every piece not picked up on its Promise Ship Date (PSD), from
15 Dec 2026. Counts it the way AJIO does and keeps the proof of every breached order, to dispute what is not ours.

PSD = the due day of the 10:10 rule; a piece is breached when it was not picked up by the END of that day. Checked against AJIO's own
mail: PSD 15 Dec = 109 pieces, 24 breached, Rs 3,600, the same here. The report's "Estimated Dispatch Date" is days later: not the PSD.
"""
from __future__ import annotations

import logging
import tempfile
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..core.tables import pclean_id
from ..core.xlsx import write_sheets
from .tat_engine import ready_time

log = logging.getLogger("bindal.ajio_tat")

START, RATE = date(2026, 12, 15), 150
BOOK = "AJIO DELAY PENALTY.xlsx"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
OURS, AFTER, COURIER = "PACKED LATE", "READY AFTER PICKUP TIME", "COURIER LATE"
DAY_HEAD = ["PSD", "PIECES", "PICKED ON TIME", "BREACHED", "COMPLIANCE %", "PENALTY RS", OURS, AFTER, COURIER, "BREACHED WITH TICKET", "PICKUP TIME NOT KNOWN"]
ORDER_HEAD = ["PSD", "ORDER ID", "CUST ORDER NO", "AWB", "COURIER", "BRAND", "PIECES", "PENALTY RS", "ORDER TIME", "READY TIME", "PICKUP DUE",
              "PICKUP TIME", "DAYS LATE", "REASON", "PICKUP TICKET"]


def pieces(report: pl.DataFrame, master: pl.DataFrame, today: date) -> tuple[pl.DataFrame, int]:
    """AJIO's live order lines from START to today with our times on them; and the lines our master does not have."""
    n = lambda c: pl.col(c).cast(pl.Float64, strict=False).fill_null(0)  # noqa: E731
    lines = (report.filter(pl.col("Status") != "Cancelled")
                   .select(pclean_id(pl.col("FWD Seller Order NO")).alias("_k"), pl.col("Brand").alias("BRAND"),
                           (n("Order Qty") - n("Cancelled Qty")).cast(pl.Int64).alias("PIECES"),
                           pl.col("Cust Order Date").str.replace(" IST", "", literal=True)
                             .str.to_datetime("%a %b %d %H:%M:%S %Y", strict=False, time_unit="us").alias("_od"))
                   .filter(pl.col("PIECES") > 0))
    ours = (master.with_columns(pclean_id(pl.col("Order ID")).alias("_k"), ready_time().alias("READY TIME"))
                  .unique("_k", keep="last").with_columns(pl.col("Dispatch Deadline").dt.date().alias("PSD")))
    x = lines.join(ours, on="_k", how="left")
    missing = x.filter(pl.col("PSD").is_null() & (pl.col("_od").dt.date() >= START)).height
    x = x.filter((pl.col("PSD") >= START) & (pl.col("PSD") <= today) & (pl.col("Pickup Status") != "Cancelled"))
    pick, ready = pl.col("Pickup Time").dt.date(), pl.col("READY TIME")
    unknown = pl.col("Pickup Time").is_null() & (pl.col("Pickup Status") == "Picked (Time N/A)")
    over = pl.col("PSD") < today
    x = x.with_columns(unknown.alias("_unknown"), pl.when(unknown).then(False).when(pick.is_not_null()).then(pick > pl.col("PSD")).otherwise(over).alias("_late"))
    reason = (pl.when(ready.is_null() | (ready.dt.date() > pl.col("PSD"))).then(pl.lit(OURS))
                .when(ready > pl.col("Dispatch Deadline")).then(pl.lit(AFTER)).otherwise(pl.lit(COURIER)))
    return x.with_columns(pl.when("_late").then(reason).alias("REASON"),
                          (pick.fill_null(today) - pl.col("PSD")).dt.total_days().alias("DAYS LATE")), missing


def day_rows(x: pl.DataFrame, today: date) -> pl.DataFrame:
    """One row for each PSD that is over."""
    q, late = pl.col("PIECES"), pl.col("_late")
    of = lambda cond: q.filter(cond).sum()  # noqa: E731
    return (x.filter(pl.col("PSD") < today).group_by("PSD").agg(
                q.sum(), of(~late & ~pl.col("_unknown")).alias("PICKED ON TIME"), of(late).alias("BREACHED"),
                *(of(late & (pl.col("REASON") == r)).alias(r) for r in (OURS, AFTER, COURIER)),
                of(late & (pl.col("Pickup Ticket").fill_null("") != "")).alias("BREACHED WITH TICKET"), of(pl.col("_unknown")).alias("PICKUP TIME NOT KNOWN"))
             .with_columns((100 * pl.col("PICKED ON TIME") / pl.col("PIECES")).round(1).alias("COMPLIANCE %"), (pl.col("BREACHED") * RATE).alias("PENALTY RS"))
             .select(DAY_HEAD).sort("PSD"))


def order_rows(x: pl.DataFrame) -> pl.DataFrame:
    return (x.filter(pl.col("_late")).with_columns((pl.col("PIECES") * RATE).alias("PENALTY RS"))
             .rename({"Order ID": "ORDER ID", "Cust Order No": "CUST ORDER NO", "Courier": "COURIER", "Order Time": "ORDER TIME",
                      "Dispatch Deadline": "PICKUP DUE", "Pickup Time": "PICKUP TIME", "Pickup Ticket": "PICKUP TICKET"})
             .select(ORDER_HEAD).sort("PSD", "COURIER", "ORDER ID"))


def _saved(path: Path | None, sheet: str, like: pl.DataFrame, before: date) -> pl.DataFrame:
    """The rows of days before the ones read now: AJIO's report is read about a month back, older days stay as they were."""
    if path is None:
        return like.clear()
    old = pl.read_excel(path, sheet_name=sheet, infer_schema_length=None)
    if missing := set(like.columns) - set(old.columns):
        raise RuntimeError(f"{BOOK}, sheet {sheet}: no column {', '.join(sorted(missing))}")
    return old.select(pl.col(c).cast(t, strict=False) for c, t in like.schema.items()).filter(pl.col("PSD") < before)


def message(days: pl.DataFrame, x: pl.DataFrame, today: date, missing: int) -> str:
    """The last finished PSD, this month, and what is still to be collected today."""
    rs = lambda n: f"₹{n * RATE:,.0f}"  # noqa: E731
    lines = ["⏱ <b>AJIO delay penalty</b>", "<i>₹150 a piece not picked up on its ship date (PSD)</i>"]

    def block(part: pl.DataFrame, title: str) -> None:
        n, late, a, b, c, tick, unknown = (int(part[k].sum()) for k in ("PIECES", "BREACHED", OURS, AFTER, COURIER, "BREACHED WITH TICKET", "PICKUP TIME NOT KNOWN"))
        lines.extend(["", f"<b>{title}</b>", f"{n} pieces · {late} late · {100 * int(part['PICKED ON TIME'].sum()) / n:.1f}% on time", f"Penalty {rs(late)}"])
        if late:
            lines.append(f"Courier late {c} · ready after pickup time {b} · packed late {a}")
            lines.append(f"With an AJIO ticket {tick} of {late}")
        if unknown:
            lines.append(f"Pickup time not known {unknown}, not counted as late")
    if days.height:
        last = days["PSD"].max()
        block(days.filter(pl.col("PSD") == last), f"Ship date {last:%d %b}")
        first = max(START, last.replace(day=1))
        block(days.filter(pl.col("PSD") >= first), f"{first:%d %b} to {last:%d %b}")
    wait = int(x.filter((pl.col("PSD") == today) & pl.col("Pickup Time").is_null() & ~pl.col("_unknown"))["PIECES"].sum())
    if wait:
        lines += ["", f"🔴 <b>Due today, not picked up yet: {wait} pieces</b>", f"{rs(wait)} if the courier does not come today"]
    if missing:
        lines += ["", f"⚠️ {missing} AJIO order lines are not in our TAT master, so not counted"]
    return "\n".join([*lines, "", f"📁 Drive: {BOOK} (every late order with its times and ticket)"])


def update(report: pl.DataFrame, master: pl.DataFrame, since: date, folder, now: datetime | None = None, out: Path | None = None) -> str:
    """Counts again every PSD fully inside the report (order dates from `since`), keeps older days, saves the workbook; the message."""
    today = (now or datetime.now()).date()
    x, missing = pieces(report, master, today)
    first = max(START, since + timedelta(days=2))       # an order's PSD is its order date or the day after
    x = x.filter(pl.col("PSD") >= first)
    days, orders = day_rows(x, today), order_rows(x)
    work = Path(tempfile.mkdtemp(prefix="ajio_penalty_"))
    (work / "old").mkdir()
    old = folder.download(BOOK, work / "old" / BOOK) if folder else None
    days = pl.concat([_saved(old, "DAYS", days, first), days])
    orders = pl.concat([_saved(old, "ORDERS", orders, first), orders])
    path = write_sheets((out or work) / BOOK, [("DAYS", DAY_HEAD, days.rows()), ("ORDERS", ORDER_HEAD, orders.rows())],
                        bold_header=True, freeze=True, auto_width=True, autofilter=True)
    if folder:
        folder.put(path, XLSX)
    log.info("Delay penalty: %d days, %d late orders, %d AJIO lines not in the master", days.height, orders.height, missing)
    return message(days, x, today, missing)
