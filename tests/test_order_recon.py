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


def silent(kind=couriers.MOVING, days=6, courier="EKART", **more):
    return Word(kind, ago(30), ago(days), courier=courier, text="Received at Hub", **more)


def judge(lines, portal=(), labels=None, grn=(), scans=None, notes=None, alias=None, words=None, asked=None, orders=(), home=None, older=(), claims=None, received=None, opened=None, ids=None):
    """words: what the courier says of each AWB; one word for all of them; None: no courier knows any."""
    def ask(rows):
        if asked is not None:
            asked.extend(rows["AWB"])
        said = {r["ID"]: words if isinstance(words, Word) else (words or {}).get(r["AWB"]) for r in rows.iter_rows(named=True)}
        return {k: [w] for k, w in said.items() if w}
    judged, parts = pipeline.build(
        steps.oms_parcels(lines, {}), pl.DataFrame(list(portal), schema=steps.PORTAL_SCHEMA), NOW, ago(60), notes if notes is not None else [],
        labels=labels, grn=None if grn is None else set(grn), scans=scans, scans_from=ago(15), alias=alias or {}, ask=ask,
        orders=set(orders), received=received,
        known=sources.Returns(home or {}, opened, claims or {}, ids or {}, pl.DataFrame(list(older), schema=steps.PORTAL_SCHEMA)))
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
    ("RETURNED", BACK22, (), silent(days=16), steps.NOT_BACK),
    # Ekart ends at "Picked Up" for most returns that are back 6 to 14 days later: a week of silence says nothing
    ("RETURNED", BACK22, (), silent(days=14), steps.LATE),
    ("RETURNED", BACK22, (), silent(days=9, courier="XPRESSBEES"), steps.NOT_BACK),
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
    ("Shipped", {"p_picked": ago(30)}, (), silent(couriers.TURNED, 25, "XPRESSBEES", turned=ago(25)), steps.NOT_BACK),
    # Blue Dart does not scan it any more on its way back, and no portal says whether it arrived
    ("Shipped", {"p_picked": ago(30)}, (), silent(couriers.TURNED, 25, "BLUEDART", turned=ago(25)), steps.NOT_JUDGED),
    ("Shipped", {"p_picked": ago(30)}, (), silent(couriers.TURNED, 15, turned=ago(15)), steps.ON_TIME),
    ("CANCELLED", {"p_cancelled": True}, (), None, steps.CANCELLED),
    # the portal's return report does not have it: whether it is back is not known
    ("RETURNED", {**BACK22, "p_back": None}, (), silent(days=16), steps.NOT_JUDGED),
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
    assert [reg.resolve_name("", a).name for a in ("FMPC0000000001", "28440000000001", "5965000000001", "13694900000000")] == [
        "EKART", "DELHIVERY", "DELHIVERY", "XPRESSBEES"]
    assert reg.alternatives("13372437313325", exclude="XPRESSBEES") == ["DELHIVERY"]


def test_a_return_is_asked_about_on_its_own_awb(monkeypatch):
    rows = pl.DataFrame({"ID": ["1", "2", "3", "4"], "LEG": ["back", "back", "back", "out"], "ORDER": ["O1", "O2", "O3", "O4"],
                         "AWB": ["F1", "F2", "F3", "FMPC000001"], "COURIER": [None, None, "BLUEDART", None],
                         "p_awb": ["F1", None, None, "FMPC000001"],
                         "p_return_awb": ["R1", None, None, None], "p_return_courier": ["SHADOWFAX", None, None, None]})
    jobs = []

    def fake(js, registry, workers=8, progress=True, timings=None):
        jobs.extend((j.awb, j.partner) for j in js)
        return [track("UNKNOWN", ("2026-12-09T10:00:00", "Delivered"), awb=j.awb, partner=j.partner or "EKART") for j in js]
    monkeypatch.setattr(couriers, "track_all", fake)
    notes = []
    words = couriers.ask(rows, {("O2", "F2"): ("R2", "Valmo")}, CourierRegistry({}), notes)
    assert jobs == [("R1", "SHADOWFAX"), ("R2", "Valmo"), ("F3", "BLUEDART"), ("FMPC000001", "")] and not notes
    assert [words[i][0].kind for i in "1234"] == [couriers.BACK, couriers.BACK, couriers.DELIVERED, couriers.DELIVERED]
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
    got, _ = judge(lines, portal, words=silent(days=16), home={"MYNTRA": {"MYSP0000000000"}, "MYNTRA EXIM": None})
    assert got == {"HOME": steps.FINISHED, "OPEN": steps.NOT_BACK, "CANCELLED": steps.NOT_BACK, "EXIM": steps.NOT_JUDGED}
    got, _ = judge(lines, portal, words=silent(days=16), home={"MYNTRA": None, "MYNTRA EXIM": set()})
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
    # Return QTY 0 with neither a status nor a challan: called off, no parcel exists; an older copy of the same line can still say 1
    old = rtv.rename({"Seller SKU": "SELLER SKU"}).with_columns(pl.Series("RETURN ORDER NUMBER", [f"RO{i}" for i in range(n)]), pl.lit("1").alias("Return QTY"), pl.lit(None, dtype=pl.Utf8).alias("Delivery Challan No"))
    new = old.with_columns(pl.Series("Return QTY", ["0"] * n), pl.Series("Delivery Challan No", [None, None, None, None, "52"]), pl.lit(None, dtype=pl.Utf8).alias("3PL Delivery Status"))
    got = sources.ajio_lines(orders, pl.concat([old, new]))
    assert got["p_returned"].to_list() == [True, True, True, False, True]


MASTER = {"order_line_id": "1", "model": "PPMP", "type": "Return", "status": "Return Created", "return_created_date": f"{ago(70)}", "TICKET ID": "", "ACCOUNT": "MAIN"}


def test_the_return_registers_group_by_group(monkeypatch, tmp_path):
    """Settled returns are looked for no more, open ones of older orders are followed, and a register that fails is named."""
    from edots.workings.return_recon import pipeline as rr, sources as rs
    from edots.workings.return_recon.recon import Return

    class File:
        meta = {"modifiedTime": datetime.now().astimezone().isoformat()}

        def download(self, path):
            return path
    monkeypatch.setattr(rr, "spf_master", lambda name: File())
    monkeypatch.setattr(rs, "myntra", lambda path: [Return("Myntra MAIN", order="1", forward_awb="MYSP1", return_awb="mysr1"), Return("Myntra DBCC", order="2", forward_awb="MYSP2")])
    monkeypatch.setattr(rs, "master_rows", lambda path, sheet: [
        {**MASTER, "seller_order_id": "S1", "forward_tracking_number": "MYSP3", "return_tracking_number": "MYSR3", "SPF PAID": "500"},
        {**MASTER, "seller_order_id": "S2", "forward_tracking_number": "MYSP4", "return_tracking_number": "MYSR4", "TICKET ID": "77"},
        {**MASTER, "seller_order_id": "S3", "forward_tracking_number": "MYSP5", "return_created_date": f"{ago(130)}"},
        {**MASTER, "seller_order_id": "S4", "forward_tracking_number": "MYSP6", "model": "SJIT"}])
    ajio = {"FWD AWB": "82", "Return AWB No": "82", "OMSGURU STATUS": None, "MANUAL RETURN STATUS": None, "Return Delivered Date": None, "3PL Delivery Status": None,
            "Return Status": "RETURN_CREATED", "G4 PAYMENT": None, "IC REVERSE": None, "COURIER PICKUP": "PICKED UP", "TICKET ID": None, "Cust Order No": "FN1",
            "FWD Seller Order ID": "125", "SELLER SKU": "S", "FWD PO Date": f"{ago(65)}", "Return Created Date": f"{ago(50)}", "Return Carrier Name": "BLUEDART"}
    monkeypatch.setattr("edots.workings.core.tables.read_excel_text", lambda path, sheet: pl.DataFrame(
        [ajio, {**ajio, "Return AWB No": "83", "OMSGURU STATUS": "Return Received ERP"}, {**ajio, "Return AWB No": "84", "G4 PAYMENT": "900"}, {**ajio, "Return AWB No": "85", "FWD PO Date": f"{ago(20)}"}]))

    def down(*a):
        raise RuntimeError("no Returns report")
    monkeypatch.setattr(rs, "myntra_exim", down)
    monkeypatch.setattr(sources, "flipkart_older", down)
    notes = []
    got = sources.returns_known(ago(60), TODAY, tmp_path, notes)
    assert got.home == {"MYNTRA": {"MYSP1", "MYSR1", "MYSP2", "MYSP3", "MYSR3"}, "MYNTRA EXIM": None, "AJIO": {"83", "84"}}
    assert got.claims == {"MYSP4": "77", "MYSR4": "77"} and got.open == {"MYSP4", "MYSR4", "MYSP5"}
    assert got.older.select("PORTAL", "ACCOUNT", "ORDER", "AWB", "p_return_awb", "DAY", "p_return_day").rows() == [
        ("MYNTRA", "MAIN", "S2", "MYSP4", "MYSR4", None, ago(70)), ("AJIO", "", "125", "82", "82", ago(65), ago(50))]
    assert [n.split(":")[0] for n in notes] == ["Myntra Exim", "Flipkart older orders"]


def test_an_older_orders_open_return_is_listed_under_its_channel():
    """25 Dec 2026: two AJIO parcels that turned back on 30 Oct were on no list, their orders being over 60 days old."""
    lines = [line("NEW", "Delivered", 10, "N1", channel="AJIO API")]
    portal = [seen("NEW", "Delivered", 10, "N1", "AJIO", p_delivered=True)]
    older = [seen("OLD", "RETURN_CREATED", 70, "82", "AJIO", p_returned=True, p_back=False, p_return_day=ago(55), p_return_awb="82"),
             seen("NEW", "RETURN_CREATED", 70, "N1", "AJIO", p_returned=True, p_back=False, p_return_day=ago(55)),
             seen("IN", "RETURN_CREATED", 70, "83", "AJIO", p_returned=True, p_back=False, p_return_day=ago(55), p_return_awb="R83")]
    got, rows = judge(lines, portal, older=older, grn=("R83",), words=silent(couriers.TURNED, 55, "BLUEDART", turned=ago(55)), claims={"82": "991"})
    assert got == {"NEW": steps.FINISHED, "OLD": steps.NOT_BACK, "IN": steps.FINISHED}
    assert rows.select("CHANNEL", "ORDER ID", "ORDER DATE", "WHAT TO DO").rows() == [("AJIO API", "OLD", ago(70), "Claim raised, ticket 991: follow it up")]


def test_omsguru_is_asked_before_a_return_is_listed():
    lines = [line(o, "Return Init", 40, o) for o in ("IN", "OUT", "DOWN")]
    portal = [seen(o, "RETURNED", 40, o, **BACK22) for o in ("IN", "OUT", "DOWN")]
    asked = []

    def received(rows):
        asked.extend(rows["ORDER"])
        return {i: {"IN": (True, "Return Received"), "OUT": (False, "Return Init"), "DOWN": (None, "")}[o] for i, o in rows.select("ID", "ORDER").iter_rows()}
    got, _ = judge(lines, portal, words=silent(days=20), received=received)
    assert asked == ["IN", "OUT", "DOWN"] and got == {"IN": steps.FINISHED, "OUT": steps.NOT_BACK, "DOWN": steps.NOT_JUDGED}


def test_a_piece_of_two_skus_is_received_only_when_both_are(monkeypatch):
    class Lookup:
        def __init__(self, client):
            pass

        def lookup_many(self, asked):
            return [(a, {"received_row": {} if a["sku"] == "A" else None, "status": "Return Init"}) for a in asked if a["sku"] != "X"], [a for a in asked if a["sku"] == "X"]
    monkeypatch.setattr("edots.workings.portals.omsguru_returns.ReturnLookup", Lookup)
    rows = pl.DataFrame({"ID": ["1", "2", "3"], "TRACKED": ["R1", None, "R3"], "AWB": ["F1", "F2", "F3"], "ORDER": ["O1", "O2", "O3"], "SKU": ["A", "A, B", "A, X"]})
    assert {k: v[0] for k, v in sources.received(None, rows).items()} == {"1": True, "2": False, "3": None}


def courier_of(monkeypatch, answers):
    """Every AWB asked is answered from `answers` {AWB: TrackResult}; the rest are not found."""
    monkeypatch.setattr(couriers, "track_all", lambda js, registry, **k: [answers.get(j.awb) or track("NOT_FOUND", ok=False, awb=j.awb, partner="XPRESSBEES") for j in js])


def test_a_parcel_handed_to_another_courier_is_followed_on_its_new_number(monkeypatch):
    """25 Dec 2026: Ekart only picks up about 1 in 15 of Flipkart's parcels; six delivered by others were listed as stopped."""
    picked = ("2026-12-10T10:00:00", "Pickup From Seller")
    courier_of(monkeypatch, {
        **{a: track("UNKNOWN", picked, awb=a) for a in ("FMPP1", "FMPP2", "FMPP3", "FMPP4")},
        "1344": track("UNKNOWN", ("2026-12-10T12:00:00", "Data Received"), ("2026-12-23T10:00:00", "InTransit"), awb="1344", partner="XPRESSBEES")})
    lines = [line(f"O{i}", "In Transit", 16, f"FMPP{i}") for i in (1, 2, 3, 4)]
    portal = [seen(f"O{i}", "READY_TO_SHIP", 16, a, p_picked=ago(14)) for i, a in ((1, "1344"), (2, "FMPP2"), (3, "9999"))]
    known = {}

    def ask(rows):
        known.update(couriers.ask(rows, {}, CourierRegistry({}), []))
        return known
    judged, parts = pipeline.build(steps.oms_parcels(lines, {}), pl.DataFrame(portal, schema=steps.PORTAL_SCHEMA), NOW, ago(60), [], labels=None, grn=set(),
                                   scans=None, scans_from=None, alias={}, ask=ask)
    got = dict(judged.select("ORDER", "STATE").iter_rows())
    # on the new number it moves; Flipkart itself names Ekart: stopped; the new number gives no answer, or nobody knows it: not judged
    assert got == {"O1": steps.LATE, "O2": steps.NOT_DELIVERED, "O3": steps.NOT_JUDGED, "O4": steps.NOT_JUDGED}
    assert dict(judged.select("ORDER", "TRACKED").iter_rows())["O1"] == "1344"
    assert steps.not_judged_rows(judged).select("ORDER ID", "WHY").rows() == [(o, "Handed to another courier, whose number is not known or gave no answer") for o in ("O3", "O4")]


def test_pieces_that_come_back_apart_are_followed_one_by_one(monkeypatch):
    """Two pieces of one parcel returned on two numbers."""
    old, new = ("2026-11-27T10:00:00", "Picked Up"), ("2026-12-23T10:00:00", "Picked Up")
    courier_of(monkeypatch, {"R1": track("UNKNOWN", new, awb="R1"), "R2": track("UNKNOWN", old, awb="R2"), "R3": track("UNKNOWN", old, awb="R3")})
    more = {"p_picked": ago(38), "p_returned": True, "p_return_day": ago(28)}
    portal = [seen("O1", "RETURN_REQUESTED", 40, "F1", p_return_awb=a, p_back=b, SKU=a, **more) for a, b in (("R1", False), ("R2", False), ("R3", False), ("R4", True))]
    judged, parts = pipeline.build(steps.oms_parcels([line("O1", "Return Init", 40, "F1", qty=4)], {}), pl.DataFrame([{k: v for k, v in p.items()} for p in portal], schema=steps.PORTAL_SCHEMA),
                                   NOW, ago(60), [], labels=None, grn=set(), scans=None, scans_from=None, alias={}, ask=lambda rows: couriers.ask(rows, {}, CourierRegistry({}), []))
    # only the two pieces that are stuck, not the parcel's four; its value cannot be split
    assert steps.finish(parts, None, TODAY).select("STUCK AT", "AWB", "SKU", "QTY", "VALUE").rows() == [(steps.NOT_BACK, "R2, R3", "R2, R3", 2.0, None)]


def test_a_stuck_return_shows_only_the_pieces_that_come_back():
    """The customer kept one of two pieces: OMSGuru is asked about the other one only, else its "not received" would never end."""
    portal = [seen("O1", "DELIVERED", 40, "F1", SKU="KEPT", p_delivered=True), seen("O1", "RETURNED", 40, "F1", SKU="BACK", **BACK22),
              seen("O2", "RETURNED", 40, "F2", **BACK22)]
    lines = [line("O1", "Return Init", 40, "F1", sku="KEPT"), line("O1", "Return Init", 40, "F1", sku="BACK"), line("O2", "Return Init", 40, "F2", qty=2)]
    asked = []

    def received(rows):
        asked.extend(rows["SKU"])
        return {}
    _, rows = judge(lines, portal, words=silent(days=20), received=received)
    assert asked == ["BACK", "KURTA-1-M"]
    # O2: OMSGuru counts a set as two, the portal as one piece: nothing is missing from the parcel, so its own figures stand
    assert rows.select("ORDER ID", "SKU", "QTY", "VALUE").rows() == [("O1", "BACK", 1.0, None), ("O2", "KURTA-1-M", 2.0, 500.0)]


def test_a_myntra_order_older_than_its_report_gets_its_id_from_the_return_register():
    """27 Dec 2026: five lines had no PORTAL ORDER ID; Myntra's order report holds 30 days, the SPF master the open returns."""
    lines = [line(o, "Return Init", 45, a, channel="Myntra MAIN") for o, a in (("A", "MYSP1"), ("B", "MYSP2"), ("C", "MYSP3"))]
    portal = [seen("NEW", "C", 10, "MYSP9", "MYNTRA", p_delivered=True)]
    got, rows = judge([*lines, line("NEW", "Delivered", 10, "MYSP9", channel="Myntra MAIN")], portal, home={"MYNTRA": set()}, opened={"MYSP1", "MYSP2", "MYSP3"},
                      ids={"MYSP1": ("1001", "RTO Created"), "MYSP2": ("1002", "RTO Lost")},
                      words={"MYSP1": silent(couriers.TURNED, 40, turned=ago(40)), "MYSP2": Word(couriers.UNKNOWN), "MYSP3": silent(couriers.TURNED, 40, turned=ago(40))})
    assert got == {"A": steps.NOT_BACK, "B": steps.NOT_BACK, "C": steps.NOT_BACK, "NEW": steps.FINISHED}
    assert sorted(rows.select("ORDER ID", "PORTAL ORDER ID", "PORTAL STATUS").rows()) == [("A", "1001", "RTO Created"), ("B", "1002", "RTO Lost"), ("C", None, None)]


def test_called_back_before_the_pickup_never_left():
    rto = track("UNKNOWN", ("2026-11-14T10:00:00", "ShipmentRtoConfirmed - Hub"))
    w = couriers.word(rto, certain=True)
    assert (w.kind, w.called) == (couriers.WAITING, True)
    out = couriers.word(track("UNKNOWN", ("2026-12-15T10:00:00", "Pickup Employee Is Out To P/U Shipment"), ("2026-12-24T09:00:00", "Shipper Instructed To Rto The Shipment"),
                              partner="BLUEDART"), certain=True)
    assert (out.kind, out.called) == (couriers.WAITING, True)
    lines = [line("RTO", "Cancel Init", 40, "A1"), line("SENT", "In Transit", 9, "A2", channel="AJIO API"), line("PICKED", "In Transit", 9, "A3", channel="AJIO API")]
    portal = [seen("RTO", "RTO", 40, "A1", **BACK22), seen("SENT", "Shipped", 9, "A2", "AJIO"), seen("PICKED", "Shipped", 9, "A3", "AJIO", p_picked=ago(8))]
    got, rows = judge(lines, [{**p, "p_picked": None} if p["ORDER"] == "RTO" else p for p in portal], words={"A1": w, "A2": out, "A3": out})
    assert got == {"RTO": steps.CANCELLED, "SENT": steps.NOT_PICKED, "PICKED": steps.NOT_JUDGED}
    assert rows.select("ORDER ID", "WHAT TO DO").rows() == [("SENT", steps.CALLED_BACK)]
    # AJIO's TAT master took the call back itself for the pickup, on the same day; the parcel never left us
    assert out.turned == TODAY
    got, rows = judge([line("SAME", "Return Init", 40, "A2", channel="AJIO API")], [seen("SAME", "Shipped", 40, "A2", "AJIO", p_picked=TODAY, p_returned=True, p_return_day=ago(24))],
                      words={"A2": out})
    assert got == {"SAME": steps.CANCELLED} and not rows.height


def test_a_return_with_no_portal_report_is_never_called_stuck():
    """Shadowfax shows one scan of a return, also after it is delivered back."""
    lines = [line(o, "Return Init", 40, o, channel="MEESHO") for o in ("QUIET", "LOST")]
    got, _ = judge(lines, words={"QUIET": silent(days=30, courier="SHADOWFAX"), "LOST": silent(couriers.LOST, 30)})
    assert got == {"QUIET": steps.NOT_JUDGED, "LOST": steps.NOT_BACK}


def test_a_myntra_return_is_listed_only_when_myntras_own_register_calls_it_open():
    """An order that comes back to Myntra's own warehouse is in neither sheet of the SPF master: nobody can say it is late to us."""
    lines = [line(o, "Return Init", 40, o, channel="Myntra MAIN") for o in ("OPEN", "OWN", "NOWHERE")]
    portal = [seen(o, "RTO Created", 40, o, "MYNTRA", p_returned=True, p_return_day=ago(30), p_return_awb="MYSR9" if o == "OWN" else None) for o in ("OPEN", "OWN", "NOWHERE")]
    got, _ = judge(lines, portal, words=silent(couriers.TURNED, 30, turned=ago(30)), home={"MYNTRA": set()}, opened={"OPEN", "MYSR9"})
    assert got == {"OPEN": steps.NOT_BACK, "OWN": steps.NOT_BACK, "NOWHERE": steps.NOT_JUDGED}


def test_a_return_the_portal_calls_lost_is_listed_though_no_courier_knows_it():
    """Myntra's "RTO Lost" stood on a number (1000...) that no courier we can ask knows."""
    lines = [line(o, "Cancel Init", 40, o, channel="Myntra MAIN") for o in ("LOST", "CREATED")]
    portal = [seen(o, f"RTO {o.title()}", 40, o, "MYNTRA", p_returned=True, p_return_day=ago(30)) for o in ("LOST", "CREATED")]
    got, rows = judge(lines, portal, words=Word(couriers.UNKNOWN), home={"MYNTRA": set()})
    assert got == {"LOST": steps.NOT_BACK, "CREATED": steps.NOT_JUDGED}
    assert rows.select("STUCK SINCE", "WHAT TO DO").rows() == [(ago(30), steps.PORTAL_LOST)]


@pytest.mark.parametrize("awb", ["MYSP1000000001", "MYSR1000000001", "MYER1000000001"])
def test_myntras_own_numbers_are_ekarts_whatever_omsguru_calls_the_courier(awb):
    assert CourierRegistry({}).resolve_name("Ek_E2E", awb).name == "EKART" and CourierRegistry({}).alternatives(awb) == ["EKART"]


def test_a_return_pickup_that_failed_is_no_pickup():
    """Ekart's "return_unpicked_update" was read as picked up."""
    failed = track("UNKNOWN", ("2026-10-29T10:05:00", "OutForPickupEvent - Hub"), ("2026-10-29T14:39:00", "return_unpicked_update - Hub"), ("2026-10-29T19:25:00", "return_pickup_failed - Hub"),
                   ("2026-11-04T04:20:00", "PickupCancel - Hub"))
    assert couriers.word(failed, certain=True, own_return=True).kind == couriers.WAITING
    done = track("UNKNOWN", ("2026-10-27T08:13:00", "OutForPickupEvent - Hub"), ("2026-10-27T19:02:00", "PickedComplete - Hub"), ("2026-10-28T09:24:00", "returnExpected - Hub"))
    assert couriers.word(done, certain=True, own_return=True).kind == couriers.MOVING
    # taken at the customer's door on 18 Oct and never seen at a hub: seven of them stood on no list
    taken = track("UNKNOWN", ("2026-10-18T09:25:00", "OutForPickupEvent - Hub"), ("2026-10-18T19:39:00", "return_pickup_update - Hub"))
    assert couriers.word(taken, certain=True, own_return=True).kind == couriers.MOVING


def test_an_older_order_with_a_replacement_is_not_settled_by_its_order_id(monkeypatch, tmp_path):
    """The replacement came back and is booked in under the order id; the first piece is still out."""
    orders = pl.DataFrame({"fulfilment_type": ["NON_FBF"] * 2, "order_id": ["OD100000000000000100"] * 2, "order_item_id": ["OI:1", "OI:2"], "delivery_tracking_id": ["DTr:FMPP1", "DTr:FMPP2"],
                           "sku": ["S"] * 2, "quantity": ["1"] * 2, "order_date": [f"{ago(70)} 10:00:00"] * 2, "order_item_status": ["RETURN_REQUESTED", "RETURNED"],
                           "dispatched_date": [f"{ago(69)} 10:00:00"] * 2, "order_return_approval_date": [f"{ago(50)} 10:00:00"] * 2})
    returns = pl.DataFrame({"return_id": ["1", "2"], "order_item_id": ["OI:1", "OI:2"], "return_status": ["init", "completed"], "return_completion_date": [None, "20/12/2026"],
                            "return_approval_date": [f"{ago(50)} 00:00:00.0"] * 2, "reverse_logistics_tracking_id": ["RTr:FMPR1", "RTr:FMPR2"]})
    monkeypatch.setattr("edots.workings.core.tables.read_excel_text", lambda path, sheet: {"Orders": orders, "Returns": returns}[sheet])
    monkeypatch.setattr("edots.workings.core.portal_reports.load", lambda portal, month, kind, dest: ["f"] if month == date(ago(70).year, ago(70).month, 1) else [])
    monkeypatch.setattr("edots.workings.return_recon.pipeline.flipkart_files", lambda today, dest, days: ["r"])
    older = sources.flipkart_older(ago(60), TODAY, tmp_path)
    assert older.select("ORDER", "AWB", "p_return_awb", "QTY", "p_order_qty").rows() == [("OD100000000000000100", "FMPP1", "FMPR1", 1.0, 2.0)]
    got, rows = judge([line("NEW", "Delivered", 10, "N1")], [seen("NEW", "DELIVERED", 10, "N1", p_delivered=True)], older=older.to_dicts(), orders=("OD100000000000000100",), words=silent(days=40))
    assert got["OD100000000000000100"] == steps.NOT_BACK and rows["QTY"].to_list() == [1.0]


def test_a_return_booked_in_by_its_order_id_alone_is_back():
    """The GRN line has no AWB, only an item id with the order in it (the ERP's Flipkart and AJIO lines)."""
    orders = {order_of_item("BIN-OD100000000000000100-1"), order_of_item("NAN-FN0123456789-1")}
    lines = [line("OD100000000000000103", "Return Init", 40, "A1"), line("OD200000000000000200", "Return Init", 40, "A2"),
             line("5000000001", "Return Init", 40, "A3", channel="AJIO API"),
             line("OD100000000000000100", "Return Init", 40, "B1", channel="Flipkart two"), line("OD100000000000000100", "Return Init", 40, "B2", channel="Flipkart two")]
    portal = [seen("OD100000000000000103", "RETURNED", 40, "A1", **BACK22), seen("OD200000000000000200", "RETURNED", 40, "A2", **BACK22),
              seen("5000000001", "Shipped", 40, "A3", "AJIO", **{**BACK22, "PORTAL ORDER ID": "FN0123456789"})]
    judged, _ = judge(lines, portal, words=silent(couriers.TURNED, 22, turned=ago(22)), orders=orders)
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


def test_a_piece_the_portal_holds_is_not_to_be_packed():
    """An exchange on Flipkart: the first size was delivered and comes back, the other size waits for Flipkart's approval."""
    lines = [line("O1", "Delivered", 11, "A1"), line("O1", "New", 11, sku="KURTA-1-L", sla=NOW - timedelta(days=1))]
    first = seen("O1", "RETURN_REQUESTED", 11, "A1", p_picked=ago(10), p_returned=True, p_return_day=ago(5), p_back=False)
    held = seen("O1", "APPROVAL_HOLD", 11, SKU="KURTA-1-L", p_hold=True)
    assert judge(lines, [first, held])[1].height == 0
    # the first size went out with another courier than OMSGuru shows
    assert judge(lines, [{**first, "AWB": "8230"}, held])[1].height == 0
    # released: it has to be packed; so has an order of which only one piece is held
    assert judge(lines, [first, {**held, "PORTAL STATUS": "APPROVED", "p_hold": False}])[1]["PORTAL STATUS", "STUCK AT"].rows() == [("APPROVED", steps.NOT_PACKED)]
    assert judge(lines[1:], [held, seen("O1", "APPROVED", 11)])[1]["STUCK AT"].to_list() == [steps.NOT_PACKED]
    # OMSGuru does not have it yet: nothing to bring in either
    others = [line(f"O{i}", "Delivered", 11, f"B{i}") for i in range(2, 22)]
    known = [seen(f"O{i}", "DELIVERED", 11, f"B{i}", p_delivered=True) for i in range(2, 22)]
    assert judge(others, [*known, held])[1].height == 0
    assert judge(others, [*known, {**held, "p_hold": False}])[1]["STUCK AT"].to_list() == [steps.NOT_IN_OMS]


def test_the_one_parcel_left_of_an_order_is_the_same_on_both_sides():
    """OMSGuru shows the pickup courier's number, Flipkart the one it was handed to: with two parcels the order id alone does not say which."""
    lines = [line("O1", "Delivered", 40, "A1"), line("O1", "Return Init", 40, "FMPP2")]
    back = seen("O1", "RETURNED", 40, "8230", p_picked=ago(38), p_returned=True, p_return_day=ago(30), p_back=True)
    portal = [seen("O1", "DELIVERED", 40, "A1", p_delivered=True), back]
    oms = steps.oms_parcels(lines, {})
    x, lost = steps.match(oms, steps.portal_parcels(pl.DataFrame(portal, schema=steps.PORTAL_SCHEMA)))
    assert x.select("AWB", "p_awb", "p_back").rows() == [("A1", "A1", None), ("FMPP2", "8230", True)] and not lost.height
    # two left on one side: nobody knows which is which
    x, _ = steps.match(oms, steps.portal_parcels(pl.DataFrame([*portal, {**back, "AWB": "8231"}], schema=steps.PORTAL_SCHEMA)))
    assert x["has_portal"].to_list() == [True, False]


def test_an_open_return_only_myntras_register_knows():
    """The order is over 30 days old, so Myntra's order report no longer has it, and OMSGuru never heard of the return."""
    lines = [line("O1", "Delivered", 40, "MYSP1", channel="Myntra MAIN")]
    back = seen("O1", "Ret Created", 40, "MYSP1", portal="MYNTRA", account="MAIN", p_returned=True, p_back=False, p_return_awb="MYSR1", p_return_day=ago(25))
    asked: list = []
    got, rows = judge(lines, words=silent(days=20), older=[{**back, "DAY": None}], opened={"MYSP1", "MYSR1"}, asked=asked)
    assert got["O1"] == steps.NOT_BACK and rows["STUCK SINCE"].to_list() == [ago(25)] and asked == ["MYSP1"]
    # the return began some days ago only, however old the order is
    assert judge(lines, words=silent(days=20), older=[{**back, "DAY": None, "p_return_day": ago(9)}], opened={"MYSP1"})[0]["O1"] == steps.ON_TIME
    # nothing in the register: delivered
    assert judge(lines, words=silent(days=20), opened=set())[0]["O1"] == steps.FINISHED


def test_the_log_names_an_open_return_that_is_not_listed(caplog):
    caplog.set_level("DEBUG", logger="bindal.order_recon")
    judge([line("O1", "Return Init", 40, "A1"), line("O2", "Return Init", 40, "A2")],
          [seen(o, "RETURNED", 40, a, **BACK22) for o, a in (("O1", "A1"), ("O2", "A2"))], grn=("A1",), words=silent(days=16))
    assert [r.getMessage().split(" | ")[1] for r in caplog.records if r.getMessage().startswith("Open at the portal")] == ["O1"]


def test_the_portal_reports_as_lines():
    fk = sources.flipkart_lines(pl.DataFrame({"order_item_id": ["OI:1", "OI:2"],
        "fulfilment_type": ["NON_FBF", "FBF"], "order_id": ["OD1", "OD2"], "delivery_tracking_id": ["DTr:FMP1", "DTr:FMP2"], "sku": ["S", "S"],
        "quantity": ["1", "1"], "order_date": ["2026-12-01 10:00:00"] * 2, "order_item_status": ["RETURNED", "DELIVERED"],
        "dispatched_date": ["2026-12-02 10:00:00", None], "order_return_approval_date": ["2026-12-09 10:00:00", None]}))
    assert fk["p_hold"].to_list() == [False]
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
    items = [f"OI:{n}00000000000000000" for n in range(1, 7)]
    new = pl.DataFrame({"return_id": ["1", "2", "3", "4", "5", "6"], "order_item_id": [*items[:4], items[3], items[4]],
                        "return_status": ["completed", "cancelled", "init", "cancelled", "init", "init"], "return_completion_date": ["20/12/2026", None, None, None, None, None],
                        "return_approval_date": ["2026-12-09 00:00:00.0"] * 6, "reverse_logistics_tracking_id": [f"RTr:R{i}" for i in range(1, 7)]})
    # a month's file saved weeks ago: its "init" can be back by now
    old = pl.DataFrame({"return_id": ["7"], "order_item_id": [items[5]], "return_status": ["init"], "return_completion_date": ["14/11/2026"],
                        "return_approval_date": ["2026-10-29 00:00:00.0"], "reverse_logistics_tracking_id": ["RTr:R7"]})
    old = pl.concat([old, new.head(1).with_columns(pl.lit("init").alias("return_status"), pl.lit("14/11/2026").alias("return_completion_date"))])
    monkeypatch.setattr("edots.workings.core.tables.read_excel_text", lambda path, sheet: {"old": old, "new": new}[path])
    orders = pl.DataFrame({"fulfilment_type": ["NON_FBF"] * 6, "order_id": [f"OD{n}" for n in range(6)], "order_item_id": items, "delivery_tracking_id": list("ABCDEF"),
                           "sku": ["S"] * 6, "quantity": ["1"] * 6, "order_date": ["2026-12-01 10:00:00"] * 6,
                           "order_item_status": ["RETURNED"] * 3 + ["DELIVERED"] * 2 + ["RETURNED"], "dispatched_date": ["2026-12-02 10:00:00"] * 6,
                           "order_return_approval_date": ["2026-12-08 10:00:00"] + [None] * 5})
    got = sources.flipkart_lines(orders, sources.flipkart_returns(["old", "new"], TODAY))
    assert got.select("p_returned", "p_delivered", "p_back", "p_return_awb", "p_return_day").rows() == [
        (True, False, True, "R1", date(2026, 12, 8)), (False, True, None, None, None), (True, False, False, "R3", date(2026, 12, 9)),
        # the order report still says DELIVERED; the first return was called off, the second is open
        (True, True, False, "R5", date(2026, 12, 9)), (True, True, False, "R6", date(2026, 12, 9)), (True, False, None, "R7", date(2026, 10, 29))]


def test_first_listed_is_kept():
    lines = [line("P1", "Ready to ship", 9, "P1")]
    _, first = judge(lines, [seen("P1", "APPROVED", 9, "P1")], words=NEVER)
    part = first.drop("WHAT TO DO", "FIRST LISTED").with_columns(pl.lit(None, dtype=pl.Utf8).alias("TODO"))
    again = steps.finish([part], first.select(*steps.ID).with_columns(pl.lit(ago(3)).alias("FIRST LISTED")), TODAY)
    assert again.select("STUCK AT", "ORDER ID", "FIRST LISTED").rows() == [(steps.NOT_PICKED, "P1", ago(3))]
    # the number the courier knows it by, or the pieces still missing, can change: the row stays the one of yesterday
    for change in ({"AWB": "OTHER"}, {"SKU": "OTHER", "PORTAL ORDER ID": "OTHER"}):
        before = first.with_columns(pl.lit(v).alias(c) for c, v in change.items()).select(*steps.ID).with_columns(pl.lit(ago(3)).alias("FIRST LISTED"))
        assert steps.finish([part], before, TODAY)["FIRST LISTED"].to_list() == [ago(3)]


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
    monkeypatch.setattr(sources, "returns_known", lambda *a: sources.Returns({"MYNTRA": None, "MYNTRA EXIM": None}))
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
