"""The day so far on the dashboard: today's sale up to now against last week's same hours, and the orders due."""
from collections import Counter
from datetime import date, datetime

from edots.workings.evening.pipeline import sale_table
from edots.workings.sla import pipeline as sla
from edots.workings.stock.pipeline import at_risk, board

NOW = datetime(2026, 12, 24, 15, 0)
TODAY, BEFORE = date(2026, 12, 24), date(2026, 12, 17)


def line(day, hour, channel="1", qty=1, status="New"):
    return {"day": day, "ordered": datetime(day.year, day.month, day.day, hour), "channel": channel, "qty": qty, "status": status}


LINES = [line(TODAY, 9, qty=2), line(TODAY, 10, status="Cancelled"), line(BEFORE, 11), line(BEFORE, 20, qty=9), line(TODAY, 9, "2", 5)]
NAMES = {"1": "AAA", "2": "BBB"}


def test_last_week_counts_only_up_to_the_same_time():
    got = sla.so_far(LINES, NAMES, TODAY, BEFORE, NOW)
    assert got["rows"] == [{"channel": "BBB", "now": 5, "before": 0}, {"channel": "AAA", "now": 3, "before": 1}]
    assert got["cancelled"] == 1
    text, total, cancelled = sale_table(LINES, NAMES, TODAY, BEFORE, NOW)
    assert (total, cancelled) == (8, 1) and "BBB" in text.splitlines()[1]


def test_the_page_gets_the_orders_due_by_channel(monkeypatch):
    sent = {}
    monkeypatch.setattr(sla.dashboard, "publish", lambda key, data: sent.update({key: data}))
    risk = [{"channel": "1", "sla": datetime(2026, 12, 24, 12)}, {"channel": "1", "sla": datetime(2026, 12, 24, 18)}]
    sla.publish_day(LINES, risk, NAMES, NOW, [])
    assert sent["day"]["due"] == [{"channel": "AAA", "over": 1, "today": 1}]
    assert sent["day"]["sale"]["against"] == BEFORE


def test_refresh_sends_the_figures_and_no_message(monkeypatch):
    from types import SimpleNamespace
    sent, said = [], []
    monkeypatch.setattr(sla.clients, "omsguru", lambda: None)
    monkeypatch.setattr(sla, "order_lines", lambda client, days: (LINES, NAMES))
    monkeypatch.setattr(sla, "myntra_from_api", lambda client, lines, since, now, notes: lines)
    monkeypatch.setattr(sla, "at_risk", lambda lines, now: [{"channel": "1", "sla": NOW}])
    monkeypatch.setattr(sla.telegram, "send_report", lambda *a, **k: said.append(a))
    for works, code in ((True, 0), (False, 1)):           # figures that did not arrive are a failed refresh
        monkeypatch.setattr(sla.dashboard, "publish", lambda key, data, works=works: sent.append(key) or works)
        assert sla.run(SimpleNamespace(no_telegram=False, refresh=True)) == code
    assert sent == ["day", "day"] and not said


def test_the_stock_figures_are_those_of_the_message():
    risk = at_risk(Counter({"X-L": 28, "X-M": 14, "Y-S": 14}), Counter({"X-L": 0, "X-M": 2, "Y-S": 50}), 14, 7, 3)
    got = board(risk, 14, 3, TODAY)
    assert (got["out"], got["low"], got["lost"], got["styles_count"]) == (1, 1, 2.0, 1)
    assert got["styles"] == [{"style": "X", "per_day": 3.0, "sizes": [{"size": "M", "stock": 2}, {"size": "L", "stock": 0}]}]
