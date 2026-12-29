"""XpressBees: only a parcel its summary names is answered (made-up numbers)."""
import pytest

from edots.workings.awb_tracker import models as m
from edots.workings.awb_tracker.couriers import xpressbees
from edots.workings.awb_tracker.couriers.xpressbees import XpressBees

SCANS = {"trackingId": "10000000000001", "data": [{"label": "Out For Delivery", "location": "Pune", "shipmentDate": "2026-12-12T10:00:00", "isMilestone": True},
                                                  {"label": "PickDone", "location": "Surat", "shipmentDate": "2026-12-10T10:00:00", "isMilestone": True}]}


class Answer:
    def __init__(self, status, body):
        self.status_code, self.body = status, body

    def json(self):
        return self.body


def track(monkeypatch, status, body, scans=SCANS):
    monkeypatch.setattr(xpressbees, "solve_altcha", lambda challenge: "solved")

    class Client:
        def get(self, url, headers=None):
            return Answer(200, {} if url == xpressbees.CHALLENGE_URL else scans)

        def post(self, url, json=None, headers=None):
            if isinstance(body, Exception):
                raise body
            return Answer(status, body)
    x = XpressBees()
    x.client = Client()
    return x.fetch("10000000000001")


def test_its_own_parcel(monkeypatch):
    r = track(monkeypatch, 200, {"domestic": [{"shippingId": "10000000000001", "origin": "Surat", "status": "Out For Delivery"}]})
    assert r.ok and r.status == m.OUT_FOR_DELIVERY and len(r.events) == 2


ALIEN = {**SCANS, "orderId": "1", "orderType": "PRE-PAID", "edd": "22-12-2026"}         # the second system's answer


@pytest.mark.parametrize("status, body", [
    (400, {"message": "Invalid AWB No. or Order Id!"}), (200, {"domestic": []}), (503, {}), (0, OSError("no connection")),
    # found by somebody's order id, not by the AWB
    (200, {"domestic": [{"shippingId": "20000000000002", "status": "Delivered"}]}),
])
def test_another_parcels_scans_are_never_this_ones(monkeypatch, status, body):
    r = track(monkeypatch, status, body, ALIEN)
    assert not r.ok and r.status == m.NOT_FOUND and not r.events


def test_the_scans_of_its_own_parcel_are_enough(monkeypatch):
    """GitHub's runner gets no summary."""
    for status, body in ((503, {}), (400, {"message": "Captcha failed"}), (0, OSError("no connection"))):
        r = track(monkeypatch, status, body)
        assert r.ok and r.status == m.OUT_FOR_DELIVERY and len(r.events) == 2
    r = track(monkeypatch, 503, {}, {"trackingId": "10000000000001", "data": []})
    assert not r.ok and r.status == m.NOT_FOUND
