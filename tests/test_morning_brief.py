"""The morning brief: what failed overnight, the figures the dashboard gets, and a message Telegram refuses."""
from argparse import Namespace
from datetime import date, datetime, timedelta

import pytest

from edots.workings.morning import pipeline as m


def test_a_working_that_worked_again_is_not_named(monkeypatch):
    failed = [{"name": "Reports - Sale", "path": ".github/workflows/sale.yml"}, {"name": "Ops - Stock", "path": ".github/workflows/stock.yml"},
              {"name": "Dev - Tests", "path": ".github/workflows/tests.yml"}]
    monkeypatch.setattr(m.github, "get", lambda path, **kw: None)
    monkeypatch.setattr(m.http, "json_of", lambda r: {"workflow_runs": failed})
    last = {"sale.yml": "failure", "stock.yml": "success"}
    monkeypatch.setattr(m.github, "runs", lambda wf, n: [{"status": "in_progress", "conclusion": None}, {"status": "completed", "conclusion": last[wf]}])
    assert m.still_failed(datetime(2026, 12, 23, 20)) == ["Sale"]


@pytest.fixture
def day(monkeypatch):
    yesterday = date.today() - timedelta(days=1)
    before, sent = yesterday - timedelta(days=7), {}
    monkeypatch.setattr(m, "oms_counts", lambda days: ({"Ajio": {yesterday: 10, before: 40}}, {"Ajio": {yesterday: 1, before: 0}}))
    for name in ("fbf_source", "sjit_source"):
        monkeypatch.setattr(m, name, lambda *a, **k: (_ for _ in ()).throw(RuntimeError("off")))
    from edots.workings.portals import slikk
    monkeypatch.setattr(slikk, "units_by_day", lambda days: dict(zip(days, (4, 30))))
    monkeypatch.setattr(m, "still_failed", lambda since: ["Sale"])
    monkeypatch.setattr(m, "comment", lambda t: "Look at Ajio.")
    monkeypatch.setattr(m.whatsapp, "send", lambda t: None)
    monkeypatch.setattr(m.dashboard, "publish", lambda key, data: sent.update({key: data}))
    monkeypatch.setattr(m.telegram, "send", lambda t: sent.update(text=t) or True)
    return sent


def test_unread_is_named_and_never_zero(day, monkeypatch):
    monkeypatch.setattr(m, "due_today", lambda now, notes: (_ for _ in ()).throw(RuntimeError("OMSGuru closed")))
    assert m.run(Namespace(day=None, no_comment=False, no_telegram=False)) == 0
    assert day["brief"]["due"] is None and day["brief"]["failed"] == ["Sale"]
    assert day["brief"]["drops"] == ["Ajio: down 75% (40 → 10)"]
    assert {r["channel"]: (r["before"], r["sold"]) for r in day["brief"]["rows"]}["SLIKK"] == (4, 30)     # as in the sale report
    assert "Due today, not ready" not in day["text"] and "Orders due today not read" in day["text"]


def test_a_refused_message_fails_the_run(day, monkeypatch):
    monkeypatch.setattr(m, "due_today", lambda now, notes: {"orders": 4, "over": 1})
    monkeypatch.setattr(m.telegram, "send", lambda t: False)
    with pytest.raises(RuntimeError, match="did not take"):
        m.run(Namespace(day=None, no_comment=False, no_telegram=False))
    assert day["brief"]["due"] == {"orders": 4, "over": 1}
