"""The Myntra Seller API's request limit (HTTP 429) is waited out, so the SLA warning keeps Myntra's own times; on
15 Dec 2026 MAIN and DBCC fell back to OMSGuru after 3 tries in 6 seconds."""
import io
import json
import urllib.error

import pytest

from ultron.core import retry
from ultron.workings.portals import myntra_api as m


def api(monkeypatch, codes):
    """An API whose answers have these HTTP codes, the last one again and again; the waits made."""
    waits, asked = [], []
    monkeypatch.setattr(retry.time, "sleep", waits.append)

    def opened(req, timeout):
        asked.append(req)
        code = codes[min(len(asked), len(codes)) - 1]
        body = json.dumps({"statusMessage": "Too many requests" if code == 429 else "x", "data": []}).encode()
        if code != 200:
            raise urllib.error.HTTPError(req.full_url, code, "", None, io.BytesIO(body))
        return io.BytesIO(body)
    monkeypatch.setattr(m.urllib.request, "urlopen", opened)
    return m.MyntraApi("token", "store"), waits, asked


def test_the_request_limit_is_waited_out(monkeypatch):
    client, waits, asked = api(monkeypatch, [429, 429, 429, 429, 200])
    client._detail_with_retry("order-1")
    assert waits == [2, 4, 8, 16] and len(asked) == 5


def test_the_order_list_waits_too(monkeypatch):
    client, waits, _ = api(monkeypatch, [429, 200])
    client.order_list_page("WP", m.date(2026, 12, 14), m.date(2026, 12, 15))
    assert waits == [2]


def test_another_error_keeps_its_three_tries(monkeypatch):
    client, waits, asked = api(monkeypatch, [500])
    with pytest.raises(m.MyntraApiError):
        client._detail_with_retry("order-1")
    assert len(asked) == 3 and waits == [2, 4]
