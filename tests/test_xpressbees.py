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


@pytest.mark.parametrize("status, body, kind", [
    (400, {"message": "Invalid AWB No. or Order Id!"}, m.NOT_FOUND),
    (200, {"domestic": []}, m.NOT_FOUND),
    # found by somebody's order id, not by the AWB
    (200, {"domestic": [{"shippingId": "20000000000002", "status": "Delivered"}]}, m.NOT_FOUND),
    # its site did not answer: not known, never the other scans
    (503, {}, m.UNKNOWN),
    (0, OSError("no connection"), m.UNKNOWN),
])
def test_another_parcels_scans_are_never_this_ones(monkeypatch, status, body, kind):
    r = track(monkeypatch, status, body)
    assert not r.ok and r.status == kind and not r.events
