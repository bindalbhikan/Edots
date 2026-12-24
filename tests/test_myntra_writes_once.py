"""Myntra portal: a call that changes something (bulk SPF claim, dispute, reply, grouping upload) is never sent
again after PortalDown (a gateway 504 usually comes after the portal made the job, 12 Dec 2026): PortalUnsure is
raised and the SPF claims are read back from the portal instead."""
from pathlib import Path

import pytest

from edots.workings.myntra_spf import tickets as tk
from edots.workings.portals import myntra as mp


class _Answer:
    def __init__(self, status_code, body):
        self.status_code, self._body, self.text = status_code, body, str(body)


def _portal(answers, monkeypatch):
    p = mp.MyntraPortal.__new__(mp.MyntraPortal)
    p.timeout = 5
    seen = []

    class _Http:
        def request(self, method, url, **kw):
            seen.append((method, url))
            return answers.pop(0)
    p.http = _Http()

    def body(r):
        if isinstance(r._body, str):
            raise ValueError("not JSON")
        return r._body
    monkeypatch.setattr("edots.core.http.json_of", body)
    monkeypatch.setattr("time.sleep", lambda s: None)
    return p, seen


OK = {"status": {"statusType": "SUCCESS"}, "jobId": 2}


@pytest.mark.parametrize("method, path", [("POST", f"{mp.SPF_API}/createRnrBulkTickets"),
                                          ("POST", f"{mp.SPF_API}/createFwTicket"),
                                          ("PUT", f"{mp.SPF_API}/updateClaim")])
def test_a_write_answered_by_a_gateway_page_is_not_sent_again(monkeypatch, method, path):
    p, seen = _portal([_Answer(504, "<html>504 Gateway Time-out</html>"), _Answer(200, OK)], monkeypatch)
    with pytest.raises(mp.PortalUnsure):
        p._call(method, path, json={})
    assert len(seen) == 1


def test_a_timed_out_message_on_a_write_is_not_sent_again(monkeypatch):
    err = {"status": {"statusType": "ERROR", "statusMessage": "Request timed out"}}
    p, seen = _portal([_Answer(200, err), _Answer(200, OK)], monkeypatch)
    with pytest.raises(mp.PortalUnsure):
        p._call("POST", "/diy-cataloguing/style-grouping/bulk-upload/submit", json={})
    assert len(seen) == 1


def test_a_read_is_still_asked_again(monkeypatch):
    p, seen = _portal([_Answer(504, "<html>"), _Answer(200, OK)], monkeypatch)
    assert p._call("GET", "/report/jobs") == OK and len(seen) == 2
    p, seen = _portal([_Answer(504, "<html>"), _Answer(200, OK)], monkeypatch)
    assert p._call("POST", "/style-grouping/find/entries", safe=True) == OK and len(seen) == 2


class _Claims:
    """A portal whose bulk claim answer is lost: the claims were made all the same."""
    def __init__(self, made: bool):
        self.made, self.posts = made, 0

    def spf_bulk_claim(self, part, cat, desc, seller=None, model="PPMP"):
        self.posts += 1
        raise mp.PortalUnsure("portal down: HTTP 504; the portal may have done it, not sent again")

    def spf_tickets(self, since=None, page_size=500):
        return [{"ticketId": "T1", "orderLineId": "11", "issueCategory": tk.RNR}] if self.made else []


def test_a_lost_bulk_claim_answer_is_read_back_not_resent(monkeypatch, tmp_path: Path):
    monkeypatch.setattr(tk.time, "sleep", lambda s: None)
    monkeypatch.setenv("MYNTRA_SPF_RESOLVE_MINUTES", "0")
    portal = _Claims(made=True)
    lines = tk.raise_claims(portal, "MAIN", {tk.RNR: ["11"]}, tmp_path, live=True)
    assert portal.posts == 1
    assert not any("NOT raised" in ln for ln in lines)
    assert any("answer was lost: 1 have their ticket, 0 not seen yet" in ln for ln in lines)
    portal = _Claims(made=False)
    lines = tk.raise_claims(portal, "MAIN", {tk.RNR: ["11"]}, tmp_path, live=True)
    assert portal.posts == 1 and any("1 not seen yet" in ln for ln in lines)


@pytest.mark.parametrize("error", ["Timeout", "ConnectionError"])
def test_no_answer_at_all_is_asked_again_for_a_read_only(monkeypatch, error):
    """24 Dec 2026: one 60 s time-out on the login's check left MAIN out of the SPF run."""
    from curl_cffi.requests import exceptions
    p, _ = _portal([], monkeypatch)
    seen = []

    class _Http:
        def request(self, method, url, **kw):
            seen.append(method)
            if len(seen) == 1:
                raise getattr(exceptions, error)("no answer")
            return _Answer(200, OK)
    p.http = _Http()
    p.check()
    assert seen == ["GET", "GET"]
    seen.clear()
    with pytest.raises(mp.PortalUnsure):
        p._call("POST", f"{mp.SPF_API}/createRnrBulkTickets", json={})
    assert seen == ["POST"]
