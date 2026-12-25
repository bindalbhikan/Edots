"""Order reconciliation: each step's stuck orders, what is never judged, and the whole run (made-up orders)."""
import argparse
from datetime import date, datetime, timedelta

import polars as pl
import pytest

from edots.workings.core.tables import read_excel_text
from edots.workings.awb_tracker import TrackEvent, TrackResult
from edots.workings.awb_tracker.couriers.ekart import Ekart
from edots.workings.awb_tracker.registry import CourierRegistry
from edots.workings.order_recon import couriers, pipeline, sources, steps
from edots.workings.order_recon.couriers import Word
from edots.workings.return_recon.recon import order_of_item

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


NEVER = Word(couriers.WAITING, ago(3), ago(3))          # the label was made 3 days ago, nobody picked the parcel up


def silent(kind=couriers.MOVING, days=6, **more):
    return Word(kind, ago(30), ago(days), courier="EKART", text="Received at Hub", **more)


def judge(lines, portal=(), labels=None, grn=(), scans=None, notes=None, alias=None, words=None, asked=None, orders=(), home=None):
    """words: what the courier says of each AWB; one word for all of them; None: no courier knows any."""
    def ask(rows):
        if asked is not None:
            asked.extend(rows["AWB"])
        said = {r["ID"]: words if isinstance(words, Word) else (words or {}).get(r["AWB"]) for r in rows.iter_rows(named=True)}
        return {k: w for k, w in said.items() if w}
    judged, parts = pipeline.build(
        steps.oms_parcels(lines, {}), pl.DataFrame(list(portal), schema=steps.PORTAL_SCHEMA), NOW, ago(60), notes if notes is not None else [],
        labels=labels, grn=None if grn is None else set(grn), scans=scans, scans_from=ago(15), alias=alias or {}, ask=ask,
        orders=set(orders), home=home)
    return dict(judged.select("ORDER", "STATE").iter_rows()), steps.finish(parts, None, TODAY)


BACK22 = {"p_picked": ago(30), "p_returned": True, "p_return_day": ago(22), "p_back": False}


@pytest.mark.parametrize("status, more, grn, word, state", [
    # on its way: only the courier's silence makes it stuck, not how long it takes
    ("READY_TO_SHIP", {"p_picked": ago(11)}, (), silent(), steps.NOT_DELIVERED),
    ("READY_TO_SHIP", {"p_picked": ago(7)}, (), silent(), steps.NOT_DELIVERED),
    ("READY_TO_SHIP", {"p_picked": ago(23)}, (), silent(days=0), steps.LATE),
    ("READY_TO_SHIP", {"p_picked": ago(9)}, (), silent(days=5), steps.ON_TIME),
    ("READY_TO_SHIP", {"p_picked": ago(11)}, (), silent(couriers.DELIVERED), steps.FINISHED),
    ("READY_TO_SHIP", {"p_picked": ago(11)}, (), silent(couriers.LOST, 1), steps.NOT_DELIVERED),
    ("READY_TO_SHIP", {"p_picked": ago(11)}, (), None, steps.NOT_JUDGED),
    ("DELIVERED", {"p_picked": ago(20), "p_delivered": True}, (), None, steps.FINISHED),
    ("RETURNED", BACK22, (), silent(), steps.NOT_BACK),
    ("RETURNED", BACK22, (), silent(days=2), steps.LATE),
    ("RETURNED", {**BACK22, "p_return_day": ago(21)}, (), silent(), steps.ON_TIME),
    ("RETURNED", BACK22, ("AWB1",), None, steps.FINISHED),
    # delivered back but not booked in: that is on Returns > Not received
    ("RETURNED", {**BACK22, "p_back": True}, (), None, steps.FINISHED),
    ("RETURNED", BACK22, (), silent(couriers.BACK), steps.FINISHED),
    # the pickup at the customer failed: nothing of ours is on its way
    ("RETURNED", BACK22, (), NEVER, steps.FINISHED),
    # "delivered" on the AWB it went out on is the customer's delivery, not the return's
    ("RETURNED", BACK22, (), silent(couriers.DELIVERED), steps.NOT_JUDGED),
    # AJIO leaves an RTO on "Shipped": the warehouse's GRN, or the courier, says it came back
    ("Shipped", {"p_picked": ago(30)}, ("AWB1",), None, steps.FINISHED),
    ("Shipped", {"p_picked": ago(30)}, (), silent(couriers.TURNED, 25, turned=ago(25)), steps.NOT_BACK),
    ("Shipped", {"p_picked": ago(30)}, (), silent(couriers.TURNED, 15, turned=ago(15)), steps.ON_TIME),
    ("CANCELLED", {"p_cancelled": True}, (), None, steps.CANCELLED),
    # the portal's return report does not have it: whether it is back is not known
    ("RETURNED", {**BACK22, "p_back": None}, (), silent(), steps.NOT_JUDGED),
    ("APPROVED", {}, (), NEVER, steps.NOT_PICKED),
    ("APPROVED", {}, (), Word(couriers.WAITING, ago(1), ago(1)), steps.ON_TIME),
    ("APPROVED", {}, (), Word(couriers.WAITING, ago(4), TODAY, coming=True), steps.ON_TIME),
    ("APPROVED", {}, (), Word(couriers.ABSENT), steps.NOT_PICKED),
    ("APPROVED", {}, (), silent(days=1), steps.LATE),
    ("APPROVED", {}, (), None, steps.NOT_JUDGED),
])
def test_where_a_parcel_is(status, more, grn, word, state):
    got, rows = judge([line("O1", "Ready to ship", 40, "AWB1")], [seen("O1", status, 40, "AWB1", **more)], grn=grn, words=word)
    assert got["O1"] == state
    assert rows["STUCK AT"].to_list() == ([state] if state in steps.STEPS else [])


def test_omsguru_runs_behind_the_courier():
    """25 Dec 2026: Nykaa's parcels stood on "Ready to ship" while Delhivery had them out for delivery."""
    sent = [line(f"N{i}", "Delivered", 20, f"N{i}", channel="NYKAA") for i in range(9)]
    lines = [*sent, line("A", "Ready to ship", 5, "A", channel="NYKAA"), line("B", "Ready to ship", 5, "B", channel="NYKAA")]
    got, rows = judge(lines, words={"A": silent(days=0), "B": NEVER})
    assert (got["A"], got["B"]) == (steps.LATE, steps.NOT_PICKED)
    assert rows.select("ORDER ID", "STUCK SINCE", "DAYS").rows() == [("B", ago(3), 3)]


def test_who_is_asked_about():
    lines = [line(o, "In Transit", d, o) for o, d in (("DONE", 20), ("NEW", 4), ("WAY", 6), ("OLD", 30))] + [line("BACK", "Return Init", 40)]
    portal = [seen("DONE", "DELIVERED", 20, "DONE", p_picked=ago(19), p_delivered=True), seen("NEW", "READY_TO_SHIP", 4, "NEW", p_picked=ago(3)),
              seen("WAY", "READY_TO_SHIP", 6, "WAY", p_picked=ago(5)), seen("OLD", "READY_TO_SHIP", 30, "OLD", p_picked=ago(29)),
              seen("BACK", "RETURNED", 40, p_returned=True, p_return_day=ago(30))]
    asked = []
    judge(lines, portal, asked=asked)
    # what looks stuck first, the longest first; then what has been on its way for 5 days (BACK has no AWB in OMSGuru)
    assert asked == ["", "OLD", "WAY"]


def track(status, *events, detail="", partner="EKART", ok=True, awb="X", error=""):
    return TrackResult(awb=awb, partner=partner, ok=ok, status=status, status_detail=detail, error=error,
                       events=[TrackEvent(timestamp=t, status=s) for t, s in events]).finalize()


def test_the_couriers_words():
    out, hub = ("2026-12-02T10:00:00", "Pickup From Seller"), ("2026-12-03T10:00:00", "Received at Hub")
    made = ("2026-12-01T10:00:00", "Shipment Created")
    kind = lambda r, **k: couriers.word(r, **{"certain": True, **k}).kind  # noqa: E731
    assert kind(track("UNKNOWN", made)) == couriers.WAITING
    assert kind(track("UNKNOWN", made, ("2026-12-01T12:00:00", "Marked RTO: ORDER_REJECT"))) == couriers.WAITING
    assert kind(track("UNKNOWN", made, out, hub)) == couriers.MOVING
    w = couriers.word(track("UNKNOWN", made, out, hub, ("2026-12-05T10:00:00", "Marked RTO: x"), ("2026-12-08T10:00:00", "RtoReceived - Hub")), certain=True)
    assert (w.kind, w.turned, w.last) == (couriers.TURNED, date(2026, 12, 5), date(2026, 12, 8))
    assert kind(track("UNKNOWN", out, ("2026-12-09T10:00:00", "Delivered"))) == couriers.DELIVERED
    assert kind(track("UNKNOWN", out, ("2026-12-09T10:00:00", "Delivered")), own_return=True) == couriers.BACK
    assert kind(track("UNKNOWN", out, ("2026-12-09T10:00:00", "RTO Delivered"))) == couriers.BACK
    # Shadowfax has no status of its own for it
    assert kind(track("UNDELIVERED", ("2026-12-09T10:00:00", "Delivery Failed"), detail="The shipment is getting returned to origin")) == couriers.TURNED
    gone = track("NOT_FOUND", ok=False)
    assert kind(gone) == couriers.ABSENT and kind(gone, certain=False) == couriers.UNKNOWN
    assert kind(track("UNKNOWN", ok=False, error="HTTP 500")) == couriers.UNKNOWN and kind(None) == couriers.UNKNOWN
    # no date of any scan: whether it still moves is not known
    assert kind(track("IN_TRANSIT")) == couriers.UNKNOWN


def test_ekart_writes_the_first_leg_with_the_label_and_an_empty_record_for_any_number():
    ekart = Ekart(client=object())
    scan = lambda t, s: {"date": f"2026-12-24 {t}:00", "statusDetails": s, "city": "SURAT"}  # noqa: E731
    fresh = ekart._build("MYSP1", {"shipmentTrackingDetails": [scan("19:36", "Shipment Created"), scan("19:36", "Dispatched to Hub")]}).finalize()
    assert fresh.status == "PENDING" and len(fresh.events) == 1
    sent = ekart._build("MYSP1", {"shipmentTrackingDetails": [scan("09:00", "Shipment Created"), scan("09:20", "Dispatched to Hub"),
                                                              scan("17:00", "Pickup From Seller"), scan("17:30", "Dispatched to Far")]}).finalize()
    assert sent.status == "IN_TRANSIT" and [e.status for e in sent.events] == ["Shipment Created", "Pickup From Seller", "Dispatched to Far"]
    other = ekart._build("59650000", {"shipmentTrackingDetails": []})
    assert not other.ok and other.status == "NOT_FOUND"


def test_the_couriers_by_the_shape_of_the_number():
    reg = CourierRegistry({})
    assert [reg.resolve_name("", a).name for a in ("FMPC6817987790", "28449718174132", "5965877681352", "13694900000000")] == [
        "EKART", "DELHIVERY", "DELHIVERY", "XPRESSBEES"]
    assert reg.alternatives("13372437313325", exclude="XPRESSBEES") == ["DELHIVERY"]


def test_a_return_is_asked_about_on_its_own_awb(monkeypatch):
    rows = pl.DataFrame({"ID": ["1", "2", "3", "4"], "LEG": ["back", "back", "back", "out"], "ORDER": ["O1", "O2", "O3", "O4"],
                         "AWB": ["F1", "F2", "F3", "FMPC000001"], "COURIER": [None, None, "BLUEDART", None],
                         "p_return_awb": ["R1", None, None, None], "p_return_courier": ["SHADOWFAX", None, None, None]})
    jobs = []

    def fake(js, registry, workers=8, progress=True, timings=None):
        jobs.extend((j.awb, j.partner) for j in js)
        return [track("UNKNOWN", ("2026-12-09T10:00:00", "Delivered"), awb=j.awb, partner=j.partner or "EKART") for j in js]
    monkeypatch.setattr(couriers, "track_all", fake)
    notes = []
    words = couriers.ask(rows, {("O2", "F2"): ("R2", "Valmo")}, CourierRegistry({}), notes)
    assert jobs == [("R1", "SHADOWFAX"), ("R2", "Valmo"), ("F3", "BLUEDART"), ("FMPC000001", "")] and not notes
    assert [words[i].kind for i in "1234"] == [couriers.BACK, couriers.BACK, couriers.DELIVERED, couriers.DELIVERED]
    monkeypatch.setenv("ORDER_RECON_TRACK_CAP", "1")
    assert list(couriers.ask(rows, {}, CourierRegistry({}), notes)) == ["1"] and "3 parcels" in notes[0]


def test_a_portal_cancel_that_omsguru_calls_a_return_never_left():
    got, _ = judge([line("O1", "Return Init", 40)], [seen("O1", "CANCELLED", 40, p_cancelled=True)])
    assert got["O1"] == steps.CANCELLED


def test_not_packed_goes_by_the_sla_and_a_label_means_packed():
    late, later = NOW - timedelta(hours=1), NOW + timedelta(hours=1)
    lines = [line("LATE", "New", 1, "A1", sla=late), line("DUE", "New", 1, "A2", sla=later), line("OLD", "Pending", 2, "A3"),
             line("LABEL", "New", 1, "A4", sla=late)]
    got, _ = judge(lines, [seen(x["order"], "APPROVED", 1, x["awb"]) for x in lines], labels={"A4": ago(1)}, words=NEVER)
    assert got == {"LATE": steps.NOT_PACKED, "DUE": steps.ON_TIME, "OLD": steps.NOT_PACKED, "LABEL": steps.ON_TIME}


def test_ready_to_ship_without_a_label_only_where_the_erp_packs_the_channel():
    sent = [line(f"S{i}", "In Transit", 9, f"S{i}") for i in range(10)]
    portal = [seen(f"S{i}", "READY_TO_SHIP", 9, f"S{i}", p_picked=ago(8)) for i in range(10)] + [seen("X", "APPROVED", 2, "X")]
    lines = [*sent, line("X", "Ready to ship", 2, "X")]
    labels = {f"S{i}": ago(9) for i in range(10)}
    assert judge(lines, portal, labels=labels, words=NEVER)[0]["X"] == steps.NOT_PACKED
    # the portal gave it its number only last evening: it is packed today
    assert judge(lines, portal, labels=labels, words=Word(couriers.WAITING, ago(1), ago(1)))[0]["X"] == steps.ON_TIME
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
    got, _ = judge(lines, portal, labels=labels, scans=scans, words=NEVER)
    assert [o for o, s in got.items() if s == steps.NO_VIDEO] == ["M9"]
    lines, portal, labels, scans = myntra_labels(3)
    notes = []
    got, _ = judge(lines, portal, labels=labels, scans=scans, notes=notes)
    assert steps.NO_VIDEO not in got.values() and any(n.startswith("VMS: only 3 of 10") for n in notes)
    assert steps.NO_VIDEO not in judge(lines, portal, labels=labels, scans=None)[0].values()


def test_a_myntra_return_is_stuck_only_when_myntra_does_not_call_it_delivered_back():
    """Ekart's last scan of a Myntra return is at its own hub, days before Myntra hands it to us."""
    lines = [line(o, "Return Init", 40, f"MYSP000000000{i}", channel=c) for i, (o, c) in enumerate((
        ("HOME", "Myntra MAIN"), ("OPEN", "Myntra MAIN"), ("CANCELLED", "Myntra MAIN"), ("EXIM", "Myntra EXIM")))]
    # Myntra's orders report shows F for a parcel cancelled after the courier took it: it has to come back
    portal = [seen("CANCELLED", "F", 40, "MYSP0000000002", "MYNTRA", "MAIN", p_cancelled=True, p_picked=ago(39)),
              *[seen(o, "C", 40, f"MYSP000000000{i}", "MYNTRA", a, **{**BACK22, "p_back": None}) for i, o, a in ((0, "HOME", "MAIN"), (1, "OPEN", "MAIN"), (3, "EXIM", "EXIM"))]]
    got, _ = judge(lines, portal, words=silent(), home={"MYNTRA": {"MYSP0000000000"}, "MYNTRA EXIM": None})
    assert got == {"HOME": steps.FINISHED, "OPEN": steps.NOT_BACK, "CANCELLED": steps.NOT_BACK, "EXIM": steps.NOT_JUDGED}
    got, _ = judge(lines, portal, words=silent(), home={"MYNTRA": None, "MYNTRA EXIM": set()})
    assert got == {"HOME": steps.NOT_JUDGED, "OPEN": steps.NOT_JUDGED, "CANCELLED": steps.NOT_JUDGED, "EXIM": steps.NOT_BACK}


def test_ajio_calls_a_return_delivered_in_its_own_columns_while_the_couriers_column_lags():
    when = "Tue Dec 01 10:00:00 IST 2026"
    n = 5
    orders = pl.DataFrame({"FWD Seller Order NO": [f"5{i}" for i in range(n)], "Cust Order No": [f"FN{i}" for i in range(n)], "FWD AWB": [f"8{i}" for i in range(n)],
                           "Seller SKU": ["S"] * n, "Order Qty": ["1"] * n, "Cust Order Date": [when] * n, "Pickup Timestamp": [when] * n, "Status": ["Delivered"] * n})
    rtv = pl.DataFrame({"Cust Order No": [f"FN{i}" for i in range(n)], "Seller SKU": ["S"] * n, "Return Created Date": [when] * n, "Return AWB No": [f"R{i}" for i in range(n)],
                        "Return Status": ["RETURN_DELIVERED", "RETURN_PROCESSED", "RETURN_CREATED", None, "RETURN_PROCESSED"],
                        "3PL Delivery Status": ["Return Intransit", None, None, "Return Intransit", "Shipment Pickup Cancelled"],
                        "Return Delivered Date": [when, None, None, None, when]})
    assert sources.ajio_lines(orders, rtv)["p_back"].to_list() == [True, True, False, False, True]


def test_the_returns_myntra_calls_delivered_are_read_group_by_group(monkeypatch, tmp_path):
    from edots.workings.return_recon import pipeline as rr, sources as rs
    from edots.workings.return_recon.recon import Return

    class File:
        meta = {"modifiedTime": f"{datetime.now().astimezone().astimezone().isoformat()}"}

        def download(self, path):
            return path
    monkeypatch.setattr(rr, "spf_master", lambda name: File())
    monkeypatch.setattr(rs, "myntra", lambda path: [Return("Myntra MAIN", order="1", forward_awb="MYSP1", return_awb="mysr1"), Return("Myntra DBCC", order="2", forward_awb="MYSP2")])

    def down(today):
        raise RuntimeError("no Returns report")
    monkeypatch.setattr(rs, "myntra_exim", down)
    notes = []
    assert sources.myntra_home(TODAY, tmp_path, notes) == {"MYNTRA": {"MYSP1", "MYSR1", "MYSP2"}, "MYNTRA EXIM": None}
    assert len(notes) == 1 and notes[0].startswith("Myntra Exim: its delivered returns were not read")


def test_a_return_booked_in_by_its_order_id_alone_is_back():
    """The GRN line has no AWB, only an item id with the order in it (the ERP's Flipkart and AJIO lines)."""
    orders = {order_of_item("BIN-OD100000000000000100-1"), order_of_item("NAN-FN0123456789-1")}
    lines = [line("OD100000000000000103", "Return Init", 40, "A1"), line("OD200000000000000200", "Return Init", 40, "A2"),
             line("5000000001", "Return Init", 40, "A3", channel="AJIO API"),
             line("OD100000000000000100", "Return Init", 40, "B1", channel="Flipkart two"), line("OD100000000000000100", "Return Init", 40, "B2", channel="Flipkart two")]
    portal = [seen("OD100000000000000103", "RETURNED", 40, "A1", **BACK22), seen("OD200000000000000200", "RETURNED", 40, "A2", **BACK22),
              seen("5000000001", "Shipped", 40, "A3", "AJIO", **{**BACK22, "PORTAL ORDER ID": "FN0123456789"})]
    judged, _ = judge(lines, portal, words=silent(couriers.TURNED, turned=ago(22)), orders=orders)
    assert judged["OD100000000000000103"] == steps.FINISHED and judged["5000000001"] == steps.FINISHED
    assert judged["OD200000000000000200"] == steps.NOT_BACK
    assert judged["OD100000000000000100"] != steps.FINISHED             # two parcels: which one is back is not known


def test_another_couriers_number_is_looked_up_by_the_myntra_number():
    lines = [line("M", "Ready to ship", 2, "SF300", channel="Myntra MAIN")]
    portal = [seen("M", "PK", 2, "SF300", "MYNTRA", "MAIN")]
    grn = {"MYSP0000000001"}
    assert judge(lines, portal, grn=grn, alias={"SF300": "MYSP0000000001"})[0]["M"] == steps.FINISHED


def test_an_order_omsguru_lacks_is_listed_and_ids_that_do_not_fit_are_not():
    lines = [line(f"O{i}", "Delivered", 5, f"A{i}") for i in range(20)]
    portal = [seen(f"O{i}", "DELIVERED", 5, f"A{i}", p_delivered=True) for i in range(20)]
    lost = [seen("LOST", "APPROVED", 1), seen("SENT", "READY_TO_SHIP", 9, p_picked=ago(8)), seen("GONE", "CANCELLED", 1, p_cancelled=True), seen("NEW", "APPROVED", 0)]
    _, rows = judge(lines, portal + lost)
    assert rows.select("STUCK AT", "ORDER ID").rows() == [(steps.NOT_IN_OMS, "LOST")]
    notes = []
    _, rows = judge(lines[:5], portal + lost, notes=notes)
    assert rows.height == 0 and any("5 of 22 portal orders found in OMSGuru" in n for n in notes)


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
    _, rows = judge(lines, portal, words=silent())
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
    rtv = rtv.with_columns(pl.Series("Return AWB No", ["77.0", ""]), pl.Series("Return Carrier Name", ["DELHIVERY", None]))
    aj = sources.ajio_lines(orders, rtv)
    assert aj.select("p_return_awb", "p_return_courier", "p_back").rows() == [("77", "DELHIVERY", False), (None, None, None)]
    assert aj.select("ORDER", "AWB", "p_returned", "p_picked").rows() == [("FN1", "1", True, date(2026, 12, 1)), ("FN2", "2", False, None)]


def test_flipkarts_returns_report_says_what_is_back_and_what_was_called_off(monkeypatch):
    report = pl.DataFrame({"return_id": ["1", "2", "3"], "order_item_id": [f"OI:{n}000000000000000{i}" for i, n in enumerate((111, 222, 333))], "sku": ["SKU:S"] * 3,
                           "return_status": ["completed", "cancelled", "init"], "reverse_logistics_tracking_id": ["RTr:R1", "RTr:R2", "RTr:R3"]})
    monkeypatch.setattr("edots.workings.core.tables.read_excel_text", lambda path, sheet: report)
    orders = pl.DataFrame({"fulfilment_type": ["NON_FBF"] * 3, "order_id": [f"OD{n}00000000000000000" for n in (111, 222, 333)], "delivery_tracking_id": ["A", "B", "C"],
                           "sku": ['"""SKU:S"""'] * 3, "quantity": ["1"] * 3, "order_date": ["2026-12-01 10:00:00"] * 3, "order_item_status": ["RETURNED"] * 3,
                           "dispatched_date": ["2026-12-02 10:00:00"] * 3, "order_return_approval_date": ["2026-12-09 10:00:00"] * 3})
    got = sources.flipkart_lines(orders, sources.flipkart_returns(["one file"]))
    assert got.select("p_returned", "p_delivered", "p_back", "p_return_awb").rows() == [
        (True, False, True, "R1"), (False, True, False, None), (True, False, False, "R3")]


def test_first_listed_is_kept():
    lines = [line("P1", "Ready to ship", 9, "P1")]
    _, first = judge(lines, [seen("P1", "APPROVED", 9, "P1")], words=NEVER)
    part = first.drop("WHAT TO DO", "FIRST LISTED")
    again = steps.finish([part], first.select(*steps.ID).with_columns(pl.lit(ago(3)).alias("FIRST LISTED")), TODAY)
    assert again.select("STUCK AT", "ORDER ID", "FIRST LISTED").rows() == [(steps.NOT_PICKED, "P1", ago(3))]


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
    monkeypatch.setattr(sources, "myntra_home", lambda *a: {"MYNTRA": None, "MYNTRA EXIM": None})
    for name in ("myntra", "ajio", "flipkart", "erp_data", "vms_scans", "myntra_numbers"):
        monkeypatch.setattr(sources, name, fail)
    monkeypatch.setattr(couriers, "track_all", fail)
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
        assert int(r["PARCELS"]) == sum(int(r[c]) for c in summary.columns[3:])
