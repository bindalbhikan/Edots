"""ERP -> OMSGuru returns: an item OMSGuru shows only partly received (Partial Return Received) is not "already
accepted" (12 Dec 2026: the 2nd piece's GRN line was marked Accepted and no form was posted). The AWB is left for a
check by hand when its SKU is the partly received item; another item of the order still goes on the form."""
from edots.workings.erp_oms_return import accept as a, pipeline as p


def _item(sku, status):
    return (f'<tr data-id="1"><td><b>Qty:</b> 2</td><td><p><span class="sku">{sku} - Kurta</span></p><span class="label label-info status">{status}</span>'
            f' Return Reason size</td></tr>')


class _Client:
    timeout = 5

    def __init__(self, page):
        self.page, self.posted = page, []
        client = self

        class S:
            @staticmethod
            def post(url, **k):
                client.posted.append(url)
                return _R("")
        self.s = S()

    def search(self, term, kind):
        return ["111"]

    def get(self, url):
        return _R(self.page)


class _R:
    status_code = 200

    def __init__(self, text):
        self.text = text


def _page(*items):
    return '<div id="order-items"><table><tbody>' + "".join(items) + "</tbody></table></div>"


def test_a_partly_received_item_is_not_already_accepted():
    c = _Client(_page(_item("SKU-A", "Partial Return Received")))
    res = a.accept(c, "AWB1", {"SKU-A": 1}, "Return accepted in ERP 10-12-2026", {"1": "Warehouse 1"})
    assert res.outcome == "Partly received in OMS" and not res.note and c.posted == []
    assert p.action_of(res) == "OMS shows part received: check"


def test_another_item_of_the_order_still_goes_on(monkeypatch):
    c = _Client(_page(_item("SKU-A", "Partial Return Received"), _item("SKU-B", "Delivered")))
    opened = []
    monkeypatch.setattr(a, "open_form", lambda client, awb: opened.append(awb) or [])
    res = a.accept(c, "AWB1", {"SKU-B": 1}, "note", {"1": "Warehouse 1"})
    assert opened == ["AWB1"] and res.outcome == "Failed" and res.detail == "no return form"


def test_fully_received_is_already_accepted():
    c = _Client(_page(_item("SKU-A", "Return Received")))
    res = a.accept(c, "AWB1", {"SKU-A": 1}, "note", {"1": "Warehouse 1"}, dry_run=True)
    assert res.outcome == "Already accepted" and p.action_of(res) == p.DONE
