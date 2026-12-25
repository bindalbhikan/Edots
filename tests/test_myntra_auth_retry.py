"""Myntra portal: a passing "Authorization could not be completed" is asked again, a real logout is not
(9, 12 and 21 Nov 2026: MAIN's daily reports stopped on it while the login still worked)."""
import pytest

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
            seen.append(url)
            return answers.pop(0)
    p.http = _Http()
    monkeypatch.setattr("edots.core.http.json_of", lambda r: r._body)
    monkeypatch.setattr("time.sleep", lambda s: None)
    return p, seen


REFUSED = {"status": {"statusType": "ERROR", "statusMessage": "Authorization could not be completed"}}
OK = {"status": {"statusType": "SUCCESS"}, "data": [1]}


def test_a_passing_authorization_refusal_is_asked_again(monkeypatch):
    p, seen = _portal([_Answer(200, REFUSED), _Answer(200, REFUSED), _Answer(200, OK)], monkeypatch)
    assert p._call("GET", "/report/jobs") == OK
    assert len(seen) == 3


def test_it_counts_as_logged_out_after_the_last_try(monkeypatch):
    p, seen = _portal([_Answer(200, REFUSED)] * 4, monkeypatch)
    with pytest.raises(mp.SessionExpired, match="could not be completed"):
        p._call("GET", "/report/jobs")
    assert len(seen) == 4


def test_http_403_is_a_logout_at_once(monkeypatch):
    p, seen = _portal([_Answer(403, {}), _Answer(200, OK)], monkeypatch)
    with pytest.raises(mp.SessionExpired, match="403"):
        p._call("GET", "/report/jobs")
    assert len(seen) == 1


def test_another_login_message_is_not_asked_again(monkeypatch):
    other = {"status": {"statusType": "ERROR", "statusMessage": "Invalid session, please login"}}
    p, seen = _portal([_Answer(200, other), _Answer(200, OK)], monkeypatch)
    with pytest.raises(mp.SessionExpired):
        p._call("GET", "/report/jobs")
    assert len(seen) == 1


def test_a_gateway_error_page_is_the_portal_down_not_a_logout(monkeypatch):
    """11 Dec 2026: HTTP 503 / 504 error pages were read as "logged out"; now asked again, then PortalDown."""
    def page(r):
        raise ValueError("not JSON")
    p, seen = _portal([_Answer(504, "<html>"), _Answer(503, "<html>"), _Answer(200, OK)], monkeypatch)
    real = OK
    monkeypatch.setattr("edots.core.http.json_of", lambda r: real if r.status_code == 200 else page(r))
    assert p._call("GET", "/report/jobs") == OK
    assert len(seen) == 3
    p, seen = _portal([_Answer(504, "<html>")] * 4, monkeypatch)
    monkeypatch.setattr("edots.core.http.json_of", page)
    with pytest.raises(mp.PortalDown):
        p._call("GET", "/report/jobs")
    assert len(seen) == 4


def test_an_internal_server_error_message_is_the_portal_down(monkeypatch):
    err = {"status": {"statusType": "ERROR", "statusMessage": "Internal server error while scheduling report job."}}
    p, seen = _portal([_Answer(200, err), _Answer(200, OK)], monkeypatch)
    # schedule() asks with safe=True: a second report job changes no seller data
    assert p._call("POST", "/report/jobs/schedule", safe=True) == OK
    assert len(seen) == 2


def test_a_500_around_a_400_is_a_refusal_not_asked_again(monkeypatch):
    """25 Dec 2026: style ratings sorted by styleId; four tries of each account took most of the notices run."""
    body = {"error": "Failed to fetch style data", "message": "/seller-performance/1/style/ratings failed with status: 400 code: u"}
    p, seen = _portal([_Answer(500, body), _Answer(200, OK)], monkeypatch)
    with pytest.raises(mp.PortalDown, match="status: 400"):
        p._call("POST", "/seller-performance/style/ratings", safe=True)
    assert len(seen) == 1
