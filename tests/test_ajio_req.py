"""AJIO client _req: three tries, waits 3 and 6 s. A safe request (GET, a report download sent as POST) is tried
again on a 5xx or a request error, the last 5xx answer returned, a last request error raised, a 4xx at once. A
request that changes something is sent again only when it never reached AJIO; otherwise AjioUnsure is raised and
the write calls check the portal instead of sending it twice (no duplicate tickets)."""
import httpx
import pytest

from ultron.core import http
from ultron.workings.portals import ajio


class R:
    def __init__(self, status, body=None):
        self.status_code = status
        self.body = body or {}
        self.text = ""
        self.content = b"{}"


def _client(monkeypatch, answers):
    waits, seen = [], []
    monkeypatch.setattr(ajio.time, "sleep", waits.append)
    c = ajio.AjioClient.__new__(ajio.AjioClient)
    c.timeout = 5
    c.seller_id = "S"

    class S:
        def request(self, method, url, timeout, **kw):
            seen.append((method, url.replace(ajio.BASE, "")))
            a = answers[len(seen) - 1]
            if isinstance(a, Exception):
                raise a
            return a
    c.s = S()
    return c, waits, seen


def test_a_5xx_then_ok(monkeypatch):
    c, waits, seen = _client(monkeypatch, [R(502), R(200)])
    assert c._req("GET", "/x").status_code == 200 and waits == [3] and len(seen) == 2


def test_last_5xx_is_returned(monkeypatch):
    c, waits, seen = _client(monkeypatch, [R(500), R(503), R(500)])
    assert c._req("GET", "/x").status_code == 500 and waits == [3, 6] and len(seen) == 3


def test_a_safe_post_is_tried_again(monkeypatch):
    c, waits, seen = _client(monkeypatch, [R(500), R(200)])
    assert c._req("POST", "/report", safe=True).status_code == 200 and len(seen) == 2


def test_last_request_error_is_raised(monkeypatch):
    c, waits, seen = _client(monkeypatch, [httpx.ConnectError("a"), httpx.ReadTimeout("b"), httpx.ConnectError("c")])
    with pytest.raises(httpx.ConnectError, match="c"):
        c._req("GET", "/x")
    assert waits == [3, 6]


def test_a_4xx_is_returned_at_once(monkeypatch):
    c, waits, seen = _client(monkeypatch, [R(401), R(200)])
    assert c._req("GET", "/x").status_code == 401 and waits == [] and len(seen) == 1


@pytest.mark.parametrize("first", [R(504), httpx.ReadTimeout("lost"), httpx.RemoteProtocolError("dropped")])
def test_a_write_that_may_have_reached_ajio_is_not_sent_again(monkeypatch, first):
    c, waits, seen = _client(monkeypatch, [first, R(200)])
    with pytest.raises(ajio.AjioUnsure):
        c._req("POST", "/malekith/castellan/api/v1/tickets/spf", json={})
    assert len(seen) == 1 and waits == []


def test_a_write_that_never_reached_ajio_is_sent_again(monkeypatch):
    c, waits, seen = _client(monkeypatch, [httpx.ConnectError("refused"), httpx.ConnectTimeout("slow"), R(201)])
    assert c._req("PUT", "/x", json={}).status_code == 201 and len(seen) == 3


def test_resend_on():
    errs = (RuntimeError, *http.FAILED)
    assert http.resend_on("GET", errs) == errs
    assert http.resend_on("POST", errs, safe=True) == errs
    assert set(http.resend_on("POST", errs)) == set(http.NOT_SENT)
    assert http.resend_on("PUT", (RuntimeError,)) == ()


def _ticket_answer(tid):
    r = R(200)
    r.content = ('{"result": {"ticketId": "%s"}}' % tid).encode()
    return r


def test_create_spf_lost_answer_finds_the_ticket(monkeypatch):
    payload = ajio.spf_payload({"returnOrderId": "RT1"}, {"returnItemId": 7, "product": {"sellerSkuId": "A"}},
                               "X", "d", "P1", "e")
    c, waits, seen = _client(monkeypatch, [httpx.ReadTimeout("lost")])
    monkeypatch.setattr(c, "tickets_for_return", lambda ro: [
        {"ticketId": "T9", "orderDetails": {"returnItemId": 7}}])
    assert c.create_spf(payload) == "T9"
    assert [m for m, _ in seen] == ["POST"]          # one POST, no second ticket


def test_create_spf_lost_answer_without_ticket_is_unsure(monkeypatch):
    payload = ajio.spf_payload({"returnOrderId": "RT1"}, {"returnItemId": 7, "product": {"sellerSkuId": "A"}},
                               "X", "d", "P1", "e")
    c, waits, seen = _client(monkeypatch, [R(502)])
    monkeypatch.setattr(c, "tickets_for_return", lambda ro: [
        {"ticketId": "T8", "orderDetails": {"returnItemId": 6, "skuId": "B"}}])   # another item's ticket
    with pytest.raises(ajio.AjioUnsure):
        c.create_spf(payload)
    assert len(seen) == 1


def test_create_ticket_lost_answer_finds_the_ticket(monkeypatch):
    c, waits, seen = _client(monkeypatch, [R(500)])
    monkeypatch.setattr(c, "ticket_list", lambda a, b: [
        {"ticketId": "G1", "orderId": "O9", "subCategory": ajio.PICKUP_NOT_DONE},
        {"ticketId": "G2", "orderId": "O1", "subCategory": ajio.PICKUP_NOT_DONE}])
    assert c.create_ticket(ajio.pickup_payload("O1", "s", "d", "P1", "e")) == "G2" and len(seen) == 1


def test_comment_lost_answer_reads_the_ticket(monkeypatch):
    c, waits, seen = _client(monkeypatch, [httpx.ReadTimeout("lost"), httpx.ReadTimeout("lost")])
    monkeypatch.setattr(c, "ticket_detail", lambda t: {"comments": [{"content": "<p>Kindly  check</p>"}]})
    assert c.comment("T1", "Kindly check") == {} and len(seen) == 1
    monkeypatch.setattr(c, "ticket_detail", lambda t: {"comments": []})
    with pytest.raises(ajio.AjioUnsure):
        c.comment("T1", "Kindly check")
    assert len(seen) == 2


def test_claims_item():
    item = {"returnItemId": 2, "product": {"itemCode": "J2", "sellerSkuId": "S2"}}
    assert ajio.claims_item([{"ticketId": "a", "orderDetails": {"returnItemId": 1, "skuId": "S1"}}], item) == []
    assert ajio.claims_item([{"ticketId": "b", "orderDetails": {"skuId": "S2"}}], item) == ["b"]
    assert ajio.claims_item([{"ticketId": "c"}], item) == ["c"]         # names no item: may be any item
