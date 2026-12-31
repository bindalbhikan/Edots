"""SLA reminder: every portal's pending orders at least 30 minutes before their SLA, whatever the portal's time."""
import re
from datetime import datetime, time, timedelta
from pathlib import Path

import pytest

from edots.workings.core import telegram
from edots.workings.sla import reminder as R

DAY = datetime(2026, 12, 31)
NAMES = {"1": "BINDAL EXPORTS LIMITED - AJIO API", "2": "BINDAL EXPORTS LIMITED - FLIPKART"}


def _line(order, sla, status="New", channel="1", qty=1):
    return {"order": order, "status": status, "ordered": DAY, "sla": sla, "channel": channel, "qty": qty, "skus": [("A-1-S", qty)]}


@pytest.mark.parametrize("sla", [time(12), time(13, 50), time(14), time(15), time(16), time(18), time(23, 59, 59)])
def test_every_sla_of_the_day_is_said_at_least_30_minutes_before(sla):
    row = [_line("a", datetime.combine(DAY, sla))]
    said = [t for t in R.SLOTS if R.pending(row, datetime.combine(DAY, t) + timedelta(minutes=2))[0]]
    assert said and datetime.combine(DAY, sla) - datetime.combine(DAY, said[0]) >= timedelta(minutes=29, seconds=59)
    on_the_hour = {time(12): time(11, 30), time(14): time(13, 30), time(15): time(14, 30), time(16): time(15, 30)}
    assert sla not in on_the_hour or said[0] == on_the_hour[sla]


def test_only_pending_orders_and_what_the_message_says():
    now = DAY.replace(hour=14, minute=32)
    lines = [_line("today", DAY.replace(hour=15), qty=2), _line("sent", DAY.replace(hour=15), "Ready to ship"), _line("gone", DAY.replace(hour=15), "Cancelled"),
             _line("tomorrow", DAY + timedelta(days=1, hours=15)), _line("old", DAY - timedelta(hours=9)), _line("fk", DAY.replace(hour=15, minute=50), "Packed", "2"), _line("none", None)]
    due, over, unknown = R.pending(lines, now)
    assert [r["order"] for r in due] == ["today", "fk"] and [r["order"] for r in over] == ["old"] and unknown == 1
    text = "\n".join(x for x in R.message(due, over, NAMES, now, ["a note"]) if isinstance(x, str))
    assert "SLA 3:00 PM, 28 min left · penalty ₹300" in text and "SLA 3:50 PM, 1 h 18 min left" in text and text.count("penalty") == 1
    assert "still pending" in text and "a note" in text
    listing = next(x for x in R.message(due, over, NAMES, now, []) if isinstance(x, telegram.Listing))
    assert "today · A-1-S x2 · New" in str(vars(listing))
    api = {**_line("m", DAY.replace(hour=15)), "skus": "B-2-M"}           # the Seller API's line has its SKU as text
    assert "B-2-M" in str([vars(x) for x in R.message([api], [], NAMES, now, []) if isinstance(x, telegram.Listing)])


def test_the_worker_starts_it_at_the_same_times():
    js = (Path(__file__).resolve().parents[1] / "worker" / "src" / "worker.js").read_text(encoding="utf-8")
    crons = re.findall(r'id: "slareminder-\d+".*?cron: "(\d+) (\d+) \* \* \*"', js)
    assert sorted((datetime(2026, 1, 1, int(h), int(m)) + timedelta(hours=5, minutes=30)).time() for m, h in crons) == sorted(R.SLOTS)
