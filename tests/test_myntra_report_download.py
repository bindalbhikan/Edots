"""Myntra portal: a report that comes as something else (a gateway's error, a web page with HTTP 200) is asked for again, never read as an
empty report (29 Dec 2026: MAIN's December was left out of the orders master for it)."""
import pytest

from edots.workings.portals import myntra as mp

CSV = b'"seller id","order line id"\n"1","2"\n'
PAGE = b"<!DOCTYPE html><html><body>Please try again, later</body></html>"
JOB = {"id": 7, "successFile": "https://files.example/abc.csv?sig=1"}


class _Answer:
    def __init__(self, status_code, content):
        self.status_code, self.content = status_code, content


def _portal(answers, monkeypatch):
    p = mp.MyntraPortal.__new__(mp.MyntraPortal)
    slept = []

    class _Http:
        def get(self, url, **kw):
            answer = answers.pop(0)
            if isinstance(answer, Exception):
                raise answer
            return answer
    p.http = _Http()
    monkeypatch.setattr(mp.time, "sleep", slept.append)
    return p, slept


def test_a_page_or_a_gateway_error_is_asked_again(monkeypatch):
    from curl_cffi.requests.exceptions import Timeout
    p, slept = _portal([_Answer(200, PAGE), _Answer(503, b"down"), Timeout("60 s"), _Answer(200, CSV)], monkeypatch)
    assert p.download(JOB) == ("abc.csv", CSV)
    assert slept == list(mp.MyntraPortal.DOWN_RETRY_PAUSES)


def test_a_report_that_never_comes_is_an_error_and_a_refusal_is_not_asked_again(monkeypatch):
    p, _ = _portal([_Answer(200, PAGE)] * 4, monkeypatch)
    with pytest.raises(mp.PortalDown, match="no report"):
        p.download(JOB)
    p, slept = _portal([_Answer(403, b"no")], monkeypatch)
    with pytest.raises(RuntimeError, match="HTTP 403"):
        p.download(JOB)
    assert not slept


@pytest.mark.parametrize("content, report", [(CSV, True), (b"\xef\xbb\xbf" + CSV, True), (b"PK\x03\x04..", True), (PAGE, False), (b"", False),
                                             (b'{"status": {"statusType": "ERROR", "code": 1}}', False), (b"Service Unavailable", False)])
def test_what_a_report_looks_like(content, report):
    assert mp.is_report(content) is report
