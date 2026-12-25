"""Flipkart TAT, 25 Dec 2026: what the dashboard shows is of the last 7 due days, by the due day (Ekart scans minutes after the 4 PM pickup),
and an order cancelled before it was packed is no order we did not process."""
from datetime import datetime, timedelta

import polars as pl

from edots.workings.ajio_tat.pipeline import open_before
from edots.workings.ajio_tat.tat_engine import apply_status, normalize_master
from edots.workings.flipkart_tat.pipeline import week

NOW = datetime(2026, 12, 25, 18)


def _master(lines: dict) -> pl.DataFrame:
    base = {"AWB": "A", "Courier": "EKART", "RTS Exact": True, "OMS Item Status": "Ready to ship", "Courier Status": None}
    rows = [{**base, "Invoice No": k, "Order ID": k, **v} for k, v in lines.items()]
    df = normalize_master(None)
    return pl.concat([df, pl.DataFrame(rows, infer_schema_length=None).cast({c: t for c, t in df.schema.items() if c in rows[0]}, strict=False)],
                     how="diagonal_relaxed")


def _line(due: datetime, packed: datetime | None, picked: datetime | None, **more) -> dict:
    return {"Order Time": due - timedelta(days=2), "Dispatch Deadline": due, "Processed Time": packed, "RTS Time": packed, "Pickup Time": picked, **more}


def test_an_order_is_judged_by_its_due_day_and_only_the_last_week_counts():
    due = datetime(2026, 12, 23, 16)
    packed = due - timedelta(hours=20)
    df = apply_status(_master({
        "minutes after 4": _line(due, packed, due + timedelta(minutes=14)),
        "next day": _line(due, packed, due + timedelta(hours=20)),
        "packed late": _line(due, due + timedelta(hours=10), due + timedelta(hours=20)),
        "no time": _line(due, packed, None, **{"Courier Status": "IN_TRANSIT"}),
        "waiting": _line(due, packed, None),
        "not packed": _line(due, None, None, **{"OMS Item Status": "Pending"}),
        "cancelled": _line(due, None, None, **{"OMS Item Status": "Return Init"}),
        "old": _line(datetime(2026, 11, 6, 16), None, None, **{"OMS Item Status": "New"}),
        "due today": _line(datetime(2026, 12, 25, 16), packed, None)}), NOW)
    got = {r["Order ID"]: (r["Process Status"], r["Pickup Status"]) for r in df.iter_rows(named=True)}
    assert got["cancelled"] == ("Cancelled", "Cancelled") and got["not packed"] == ("Not Processed", "Pending Pickup")
    w = week(df, NOW)
    assert (f"{w['from']}", f"{w['to']}", w["orders"], w["left"], w["no_time"], w["ours"], w["courier"]) == ("2026-12-18", "2026-12-24", 6, 1, 1, 2, 2)
    assert (w["tat_pct"], w["waiting"], w["not_processed"]) == (20.0, 2, 1)
    assert week(df.clear(), NOW)["tat_pct"] is None                        # no order due: not known, not 0


def test_an_open_order_not_packed_is_read_again_from_before_the_window():
    now = datetime.now()
    due = now - timedelta(days=6)
    df = apply_status(_master({"open": _line(due, None, None, **{"OMS Item Status": "New"}), "gone": _line(due, None, None, **{"OMS Item Status": "Return Init"}),
                               "waiting": _line(due, due, None)}), now)
    start = now - timedelta(days=4)
    assert sorted(open_before(df, start, unpacked=True)) == ["open", "waiting"] and open_before(df, start) == ["waiting"]
