"""Myntra SPF: what a run may post is decided once (Posting.decide) and passed down. A test run (--no-upload)
posts nothing on the portal even with every repo switch on (12 Dec 2026: it raised claims, disputes, SJIT claims
and replies, and its master with the new ticket ids was then never uploaded)."""
from pathlib import Path
from unittest import mock

import pytest

from ultron.workings.myntra_spf import pipeline as pl_, tickets as tk

SWITCHES = ("MYNTRA_SPF_TICKETS", "MYNTRA_SPF_SJIT_TICKETS", "MYNTRA_SPF_DISPUTE", "MYNTRA_SPF_REPLY")


@pytest.fixture
def all_on(monkeypatch):
    for name in SWITCHES:
        monkeypatch.setenv(name, "1")


def test_a_test_run_posts_nothing(all_on):
    assert pl_.Posting.decide(test_run=True) == pl_.Posting()
    assert pl_.Posting.decide(test_run=False) == pl_.Posting(True, True, True, True)


def test_switches_read_as_flags(monkeypatch):
    for name in SWITCHES:
        monkeypatch.setenv(name, "true")
    assert pl_.Posting.decide(test_run=False) == pl_.Posting(True, True, True, True)
    monkeypatch.setenv("MYNTRA_SPF_TICKETS", "0")
    assert pl_.Posting.decide(test_run=False).claims is False


def test_replies_follow_the_runs_decision_not_the_switch(all_on, monkeypatch, tmp_path: Path):
    portal = mock.Mock()
    portal.spf_tickets.return_value = []
    seen = {}
    monkeypatch.setattr(tk, "reply_waiting", lambda p, a, rows, live: seen.update(live=live) or [])
    tk.portal_tickets(portal, "MAIN", tmp_path, replies=[])
    assert seen["live"] is False
    seen.clear()
    tk.portal_tickets(portal, "MAIN", tmp_path, replies=[], reply=True)
    assert seen["live"] is True


def test_claims_and_disputes_follow_the_runs_decision(all_on, monkeypatch, tmp_path: Path):
    from ultron.workings.return_analysis import sources
    monkeypatch.setattr(tk, "candidates", lambda *a, **k: {"MAIN": {tk.RNR: ["11"]}})
    monkeypatch.setattr(tk, "disputes", lambda *a, **k: ({"MAIN": ["T1"]}, {}))
    got = {}
    monkeypatch.setattr(tk, "raise_claims", lambda portal, account, wanted, dest, live, **k: got.update(claims=live) or [])
    monkeypatch.setattr(tk, "open_disputes", lambda portal, account, ids, live: got.update(disputes=live) or [])
    monkeypatch.setattr(sources, "myntra_portal", lambda account: mock.Mock())
    notes: list[str] = []
    pl_.raise_due_claims(tmp_path, None, {"MAIN": set()}, {}, notes, post=pl_.Posting.decide(test_run=True))
    pl_.dispute_rejected(tmp_path, None, {}, notes, {}, post=pl_.Posting.decide(test_run=True))
    assert got == {"claims": False, "disputes": False}
