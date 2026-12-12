"""AJIO SPF: a return with several items is raised item by item (12 Dec 2026: one try around all items; a failure
after the 1st ticket lost its id, and the next run said "already has ticket", so the other items were never
claimed)."""
from ultron.workings.ajio_spf import claims, pipeline as p
from ultron.workings.portals import ajio


class Client(ajio.AjioClient):
    """AJIO with a return of two items; the 2nd ticket fails on the first run."""

    def __init__(self, fail_second=True):
        self.tickets, self.fail_second, self.posts = [], fail_second, 0

    def tickets_for_return(self, rt):
        return list(self.tickets)

    def ticket_detail(self, tid):
        return next((t for t in self.tickets if t["ticketId"] == tid), None)

    def return_order(self, rt, pob):
        return {"returnOrderId": rt, "returnStatus": "IN_TRANSIT", "returnOrderItems": [
            {"returnItemId": 1, "product": {"sellerSkuId": "SKU-A", "itemCode": "J1"}},
            {"returnItemId": 2, "product": {"sellerSkuId": "SKU-B", "itemCode": "J2"}}]}

    def create_spf(self, payload):
        self.posts += 1
        od = payload["orderDetail"]
        if od["skuId"] == "SKU-B" and self.fail_second:
            raise ajio.AjioError("SPF ticket create failed: HTTP 400")
        tid = f"T{len(self.tickets) + 1}"
        self.tickets.append({"ticketId": tid, "orderDetails": {"returnItemId": od["returnItemId"], "skuId": od["skuId"]}})
        return tid


def _cand():
    rows = [{"RETURN ORDER NUMBER": "RT1", "POB ID": "P", "SELLER SKU": s} for s in ("SKU-A", "SKU-B")]
    return claims.Candidate("RT1", "P", claims.NOT_DELIVERED, "x", 61, rows)


def test_one_failed_item_keeps_the_others_and_their_ids(monkeypatch):
    monkeypatch.setattr(p.time, "sleep", lambda s: None)
    client = Client()
    run1 = p.raise_tickets([_cand()], {"ajio": client}, dry=False)[0]
    assert run1["ticket"] == "T1" and run1["by_sku"] == {"SKU-A": "T1"}
    assert run1["result"].startswith("created 1, failed 1") and p.posted(run1)
    # the master: the raised item's row gets its ticket, the failed item's row none (claimed next run)
    assert p.ticket_of_row(run1, "SKU-A") == "T1" and p.ticket_of_row(run1, "SKU-B") == ""
    client.fail_second = False
    run2 = p.raise_tickets([_cand()], {"ajio": client}, dry=False)[0]
    assert run2["result"] == "created" and run2["ticket"] == "T2, T1" and client.posts == 3
    run3 = p.raise_tickets([_cand()], {"ajio": client}, dry=False)[0]
    assert run3["result"] == "already has ticket" and client.posts == 3


def test_a_ticket_naming_no_item_covers_the_return(monkeypatch):
    client = Client()
    client.tickets = [{"ticketId": "?"}]
    rec = p.raise_tickets([_cand()], {"ajio": client}, dry=False)[0]
    assert rec["result"] == "already has ticket" and client.posts == 0
