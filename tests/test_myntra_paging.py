"""Myntra portal lists read to their end: a page without the total (status.totalCount, totalElements) is followed by
the next until a short or empty page (12 Dec 2026: `totalCount or 0` stopped after page 1, 500 of 1,500 tickets)."""
from ultron.workings.portals import myntra as mp


def _row(i):
    return {"ticketId": i, "orderLineId": i, "orderId": i, "issueCategory": "X", "status": "OPEN",
            "createdOn": "2026-12-01T00:00:00", "lastModifiedOn": "2026-12-01T00:00:00"}


def _portal(pages_with_total):
    p = mp.MyntraPortal.__new__(mp.MyntraPortal)
    asked = []

    def call(method, path, params=None, **kw):
        page = dict(params)["page"]
        asked.append(page)
        rows = [_row(page * 500 + i) for i in range(500)] if page < 3 else []
        status = {"statusType": "SUCCESS", **({"totalCount": 1500} if pages_with_total else {})}
        return {"data": rows, "status": status}
    p._call = call
    return p, asked


def test_tickets_without_a_total_are_read_to_the_empty_page():
    p, asked = _portal(False)
    assert len(p.spf_tickets()) == 1500 and asked == [0, 1, 2, 3]


def test_tickets_with_a_total_stop_at_it():
    p, asked = _portal(True)
    assert len(p.spf_tickets()) == 1500 and asked == [0, 1, 2]


def test_last_page():
    assert mp.last_page([], 0, None, 10)
    assert not mp.last_page([1] * 10, 10, None, 10)
    assert mp.last_page([1] * 3, 13, None, 10)
    assert mp.last_page([1] * 10, 20, 20, 10) and not mp.last_page([1] * 10, 10, 20, 10)
