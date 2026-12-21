"""tools/omsguru.py: the one OMSGuru session (its current warehouse is kept on the server) is used by one tool call
at a time, so two edots-py serve threads cannot switch each other's warehouse mid-search (Low list)."""
import threading
import time

from edots.tools import omsguru


class FakeClient:
    """A session whose current warehouse is shared state, as OMSGuru's is."""
    logins = 0

    def __init__(self):
        self.current, self.mixed = None, []

    @classmethod
    def from_env(cls):
        return cls()

    def login(self):
        FakeClient.logins += 1

    def warehouses(self):
        return ["W1", "W2"]

    def set_warehouse(self, wh):
        self.current = wh
        time.sleep(0.01)

    def search(self, number, kind):
        seen = self.current
        time.sleep(0.01)
        if self.current != seen:
            self.mixed.append((number, seen, self.current))
        return [f"{number}-{self.current}"] if self.current == "W2" else []

    def fetch_order(self, oid):
        return [{"Channel": "X", "SKU Code": "S", "Qty": 1, "Item Status": "ok"}], []


def test_tool_calls_never_share_the_session_at_once(monkeypatch):
    import edots.portals.omsguru as portal
    monkeypatch.setattr(portal, "OmsGuruClient", FakeClient)
    monkeypatch.setattr(omsguru, "_client", None)
    FakeClient.logins = 0
    threads = [threading.Thread(target=omsguru.find_order, args=(f"N{i}",)) for i in range(6)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert omsguru._client.mixed == [] and FakeClient.logins == 1     # one login, no mixed-up warehouse
