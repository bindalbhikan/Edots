"""Order reconciliation: each step's stuck orders, what is never judged, and the whole run (made-up orders)."""
import argparse
from datetime import date, datetime, timedelta

import polars as pl
import pytest

from edots.workings.core.tables import read_excel_text
from edots.workings.order_recon import pipeline, sources, steps

NOW = datetime(2026, 12, 24, 11, 30)
TODAY = NOW.date()


def ago(n: int) -> date:
    return TODAY - timedelta(days=n)


def line(order, status, days, awb="", channel="Flipkart", sla=None, sku="KURTA-1-M", qty=1):
    d = datetime.combine(ago(days), datetime.min.time())
    return {"day": d.date(), "ordered": d, "channel": channel, "order": order, "qty": qty, "status": status, "awb": awb,
            "skus": [(sku, qty)], "value": 500.0, "sla": sla, "packed": None}


def seen(order, status, days, awb="", portal="FLIPKART", account="", **more):
    row = dict.fromkeys(steps.PORTAL_SCHEMA)
    row.update({"PORTAL": portal, "ACCOUNT": account, "ORDER": order, "PORTAL ORDER ID": order, "AWB": awb, "SKU": "KURTA-1-M", "QTY": 1.0,
                "DAY": ago(days), "PORTAL STATUS": status, "p_cancelled": False, "p_moving": False, "p_delivered": False,
                "p_returned": False, **more})
    return row


def judge(lines, portal=(), labels=None, grn=(), scans=None, notes=None, alias=None):
    judged, parts = pipeline.build(
        steps.oms_parcels(lines, {}), pl.DataFrame(list(portal), schema=steps.PORTAL_SCHEMA), NOW, ago(60), notes if notes is not None else [],
        labels=labels, grn=None if grn is None else set(grn), scans=scans, scans_from=ago(15), alias=alias or {})
    return dict(judged.select("ORDER", "STATE").iter_rows()), steps.finish(parts, None, TODAY)


@pytest.mark.parametrize("status, more, grn, state", [
    ("READY_TO_SHIP", {"p_picked": ago(11)}, (), steps.NOT_DELIVERED),
    ("READY_TO_SHIP", {"p_picked": ago(10)}, (), steps.ON_TIME),
    ("DELIVERED", {"p_picked": ago(20), "p_delivered": True}, (), steps.FINISHED),
    ("RETURNED", {"p_picked": ago(30), "p_returned": True, "p_return_day": ago(22)}, (), steps.NOT_BACK),
    ("RETURNED", {"p_picked": ago(30), "p_returned": True, "p_return_day": ago(21)}, (), steps.ON_TIME),
    ("RETURNED", {"p_picked": ago(30), "p_returned": True, "p_return_day": ago(22)}, ("AWB1",), steps.FINISHED),
    # AJIO leaves an RTO on "Shipped": the warehouse's GRN says it is back
    ("Shipped", {"p_picked": ago(30)}, ("AWB1",), steps.FINISHED),
    ("CANCELLED", {"p_cancelled": True}, (), steps.CANCELLED),
    # cancelled after the courier took it: it has to come back
    ("F", {"p_cancelled": True, "p_picked": ago(39)}, (), steps.NOT_BACK),
    ("APPROVED", {}, (), steps.NOT_PICKED),
])
def test_where_the_portal_and_the_warehouse_say_a_parcel_is(status, more, grn, state):
    got, rows = judge([line("O1", "Ready to ship", 40, "AWB1")], [seen("O1", status, 40, "AWB1", **more)], grn=grn)
    assert got["O1"] == state
    assert rows["STUCK AT"].to_list() == ([state] if state in steps.STEPS else [])


def test_a_portal_cancel_that_omsguru_calls_a_return_never_left():
    got, _ = judge([line("O1", "Return Init", 40)], [seen("O1", "CANCELLED", 40, p_cancelled=True)])
    assert got["O1"] == steps.CANCELLED


def test_not_packed_goes_by_the_sla_and_a_label_means_packed():
    late, later = NOW - timedelta(hours=1), NOW + timedelta(hours=1)
    lines = [line("LATE", "New", 1, "A1", sla=late), line("DUE", "New", 1, "A2", sla=later), line("OLD", "Pending", 2, "A3"),
             line("LABEL", "New", 1, "A4", sla=late)]
    got, _ = judge(lines, [seen(x["order"], "APPROVED", 1, x["awb"]) for x in lines], labels={"A4": ago(1)})
    assert got == {"LATE": steps.NOT_PACKED, "DUE": steps.ON_TIME, "OLD": steps.NOT_PACKED, "LABEL": steps.ON_TIME}


def test_ready_to_ship_without_a_label_only_where_the_erp_packs_the_channel():
    sent = [line(f"S{i}", "In Transit", 9, f"S{i}") for i in range(10)]
    portal = [seen(f"S{i}", "READY_TO_SHIP", 9, f"S{i}", p_picked=ago(8)) for i in range(10)] + [seen("X", "APPROVED", 2, "X")]
    lines = [*sent, line("X", "Ready to ship", 2, "X")]
    assert judge(lines, portal, labels={f"S{i}": ago(9) for i in range(10)})[0]["X"] == steps.NOT_PACKED
    notes = []
    assert judge(lines, portal, labels={"S0": ago(9)}, notes=notes)[0]["X"] == steps.ON_TIME
    assert any("1 of 10 sent parcels have an ERP label" in n for n in notes)


def myntra_labels(n_scanned):
    awbs = [f"MYSP{i:010d}" for i in range(10)]
    lines = [line(f"M{i}", "Ready to ship", 2, a, channel="Myntra MAIN") for i, a in enumerate(awbs)]
    portal = [seen(f"M{i}", "PK", 2, a, "MYNTRA", "MAIN") for i, a in enumerate(awbs)]
    return lines, portal, {a: ago(2) for a in awbs}, set(awbs[:n_scanned])


def test_no_video_is_listed_unless_vms_itself_is_incomplete():
    lines, portal, labels, scans = myntra_labels(9)
    got, _ = judge(lines, portal, labels=labels, scans=scans)
    assert [o for o, s in got.items() if s == steps.NO_VIDEO] == ["M9"]
    lines, portal, labels, scans = myntra_labels(3)
    notes = []
    got, _ = judge(lines, portal, labels=labels, scans=scans, notes=notes)
    assert steps.NO_VIDEO not in got.values() and any(n.startswith("VMS: only 3 of 10") for n in notes)
    assert steps.NO_VIDEO not in judge(lines, portal, labels=labels, scans=None)[0].values()


def test_another_couriers_number_is_looked_up_by_the_myntra_number():
    lines = [line("M", "Ready to ship", 2, "SF300", channel="Myntra MAIN")]
    portal = [seen("M", "PK", 2, "SF300", "MYNTRA", "MAIN")]
    grn = {"MYSP0000000001"}
    assert judge(lines, portal, grn=grn, alias={"SF300": "MYSP0000000001"})[0]["M"] == steps.FINISHED


def test_an_order_omsguru_lacks_is_listed_and_ids_that_do_not_fit_are_not():
    lines = [line(f"O{i}", "Delivered", 5, f"A{i}") for i in range(20)]
    portal = [seen(f"O{i}", "DELIVERED", 5, f"A{i}", p_delivered=True) for i in range(20)]
    lost = [seen("LOST", "APPROVED", 1), seen("GONE", "CANCELLED", 1, p_cancelled=True), seen("NEW", "APPROVED", 0)]
    _, rows = judge(lines, portal + lost)
    assert rows.select("STUCK AT", "ORDER ID").rows() == [(steps.NOT_IN_OMS, "LOST")]
    notes = []
    _, rows = judge(lines[:5], portal + lost, notes=notes)
    assert rows.height == 0 and any("5 of 21 portal orders found in OMSGuru" in n for n in notes)


def test_a_missing_source_is_never_read_as_stuck_or_fine():
    notes = []
    got, rows = judge([line("O1", "In Transit", 40, "A1"), line("O2", "Return Init", 50, "A2"), line("O3", "Lost In Space", 50, "A3")], notes=notes)
    assert set(got.values()) == {steps.NOT_JUDGED} and rows.height == 0
    assert any("Lost In Space" in n for n in notes)
    got, _ = judge([line("O1", "Ready to ship", 40, "A1")], [seen("O1", "RETURNED", 40, "A1", p_returned=True, p_return_day=ago(30))], grn=None)
    assert got["O1"] == steps.NOT_JUDGED


def test_an_order_of_two_parcels_and_a_parcel_of_two_lines():
    lines = [line("O1", "Delivered", 30, "A1"), line("O1", "Ready to ship", 30, "A2", sku="KURTA-2-M"),
             line("O1", "Ready to ship", 30, "A2", sku="KURTA-3-M", qty=2)]
    portal = [seen("O1", "DELIVERED", 30, "A1", p_delivered=True), seen("O1", "READY_TO_SHIP", 30, "A2", p_picked=ago(28))]
    _, rows = judge(lines, portal)
    assert rows.select("AWB", "SKU", "QTY", "VALUE").rows() == [("A2", "KURTA-2-M, KURTA-3-M", 3.0, 1000.0)]


def test_the_portal_reports_as_lines():
    fk = sources.flipkart_lines(pl.DataFrame({
        "fulfilment_type": ["NON_FBF", "FBF"], "order_id": ["OD1", "OD2"], "delivery_tracking_id": ["DTr:FMP1", "DTr:FMP2"], "sku": ["S", "S"],
        "quantity": ["1", "1"], "order_date": ["2026-12-01 10:00:00"] * 2, "order_item_status": ["RETURNED", "DELIVERED"],
        "dispatched_date": ["2026-12-02 10:00:00", None], "order_return_approval_date": ["2026-12-09 10:00:00", None]}))
    assert fk.select("ORDER", "AWB", "p_returned", "p_picked", "p_return_day").rows() == [("OD1", "FMP1", True, date(2026, 12, 2), date(2026, 12, 9))]
    when = "Tue Dec 01 10:00:00 IST 2026"
    orders = pl.DataFrame({"FWD Seller Order NO": ["FN1", "FN2"], "Cust Order No": ["C1", "C2"], "FWD AWB": ["1.0", "2"], "Seller SKU": ["S", "S"],
                           "Order Qty": ["1", "1"], "Cust Order Date": [when] * 2, "Pickup Timestamp": [when, None], "Status": ["Delivered", "Shipped"]})
    rtv = pl.DataFrame({"Cust Order No": ["C1", "C2"], "Seller SKU": ["S", "S"], "Return Created Date": [when] * 2, "3PL Delivery Status": ["In Transit", "Cancelled"]})
    aj = sources.ajio_lines(orders, rtv)
    assert aj.select("ORDER", "AWB", "p_returned", "p_picked").rows() == [("FN1", "1", True, date(2026, 12, 1)), ("FN2", "2", False, None)]


def test_first_listed_is_kept_and_not_paid_comes_from_the_payment_recon():
    problems = pl.DataFrame({"ORDER DATE": ["2026-11-01", "2026-11-02", "2026-11-03"], "ORDER ID": ["P1", "P2", "P3"], "SKU": ["S"] * 3,
                             "STATUS": ["Delivered"] * 3, "SALE VALUE": ["700", "800", "900"],
                             "PROBLEM": ["Not paid", "Short paid", "Not paid, payout missing"]})
    part = steps.unpaid_rows("FLIPKART", problems, TODAY)
    first = steps.finish([part], None, ago(3))
    again = steps.finish([part], first.select(*steps.ID, "FIRST LISTED"), TODAY)
    assert again.select("STUCK AT", "CHANNEL", "PORTAL ORDER ID", "VALUE", "FIRST LISTED").rows() == [
        (steps.NOT_PAID, "Flipkart", "P1", 700.0, ago(3)), (steps.NOT_PAID, "Flipkart", "P3", 900.0, ago(3))]


class Folder:
    def __init__(self, path):
        self.path, self.put_count = path, 0

    def download(self, name, dest):
        if not self.path.exists():
            return None
        dest.write_bytes(self.path.read_bytes())
        return dest

    def put(self, src, mime=""):
        self.path.write_bytes(src.read_bytes())
        self.put_count += 1


def test_the_whole_run(tmp_path, monkeypatch):
    today = date.today()
    base = datetime.combine(today - timedelta(days=5), datetime.min.time())
    lines = [{**line("O1", "New", 0), "day": base.date(), "ordered": base}, {**line("O2", "Delivered", 0, "A2"), "day": base.date(), "ordered": base}]
    folder, sent, pushed = Folder(tmp_path / "drive.xlsx"), [], {}

    def fail(*a, **k):
        raise RuntimeError("down")
    monkeypatch.setattr(pipeline.clients, "omsguru", lambda: None)
    monkeypatch.setattr(pipeline, "order_lines", lambda client, days: (lines, {}))
    monkeypatch.setattr(pipeline, "agent_folder", lambda *a, **k: folder)
    monkeypatch.setattr(pipeline, "output_dir", lambda bot: tmp_path / "out")
    for name in ("myntra", "ajio", "flipkart", "erp_data", "vms_scans", "myntra_numbers", "unpaid"):
        monkeypatch.setattr(sources, name, fail)
    monkeypatch.setattr(pipeline.telegram, "send", sent.append)
    monkeypatch.setattr(pipeline.telegram, "send_document", lambda *a: sent.append("file"))
    monkeypatch.setattr(pipeline.dashboard, "publish", lambda key, data: pushed.update({key: data}))

    pipeline.run(argparse.Namespace(no_telegram=True, no_upload=True))
    assert folder.put_count == 0 and not sent and not pushed
    pipeline.run(argparse.Namespace(no_telegram=False, no_upload=False))
    data = pushed["order_recon"]
    assert data["new"] is None and data["stuck"] == 1 and data["orders"][0]["order"] == "O1"
    assert sum(s["n"] for s in data["steps"]) == data["stuck"] == sum(sum(c["n"]) for c in data["channels"])
    for name in ("Myntra", "AJIO", "Flipkart", "ERP", "VMS"):
        assert any(n.startswith(name) and "not read" in n for n in data["notes"]), name
    assert sent[1] == "file" and all(len(x) <= 28 for x in sent[0].split("<pre>")[1].split("</pre>")[0].splitlines())
    pipeline.run(argparse.Namespace(no_telegram=False, no_upload=False))
    assert pushed["order_recon"]["new"] is None         # the same day again: nothing earlier to compare with
    d = read_excel_text(folder.path, pipeline.STUCK).with_columns(pl.lit(f"{today - timedelta(days=1)}").alias("FIRST LISTED"))
    pipeline.write_sheets(folder.path, {pipeline.STUCK: (d.columns, d.iter_rows())})
    lines.append({**line("O3", "New", 0), "day": base.date(), "ordered": base})
    pipeline.run(argparse.Namespace(no_telegram=False, no_upload=False))
    assert pushed["order_recon"]["new"] == 1
    assert {o["order"]: o["new"] for o in pushed["order_recon"]["orders"]} == {"O1": False, "O3": True}
    summary = read_excel_text(folder.path, pipeline.SUMMARY)
    for r in summary.iter_rows(named=True):      # every parcel is counted once
        assert int(r["PARCELS"]) == sum(int(r[c]) for c in summary.columns[3:8]) + sum(int(r[c]) for c in summary.columns[9:])
