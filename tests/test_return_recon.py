"""Return reconciliation: a return delivered back is called missing only when no GRN piece answers it, and a source that
failed is named, never shown as 0. Every order, AWB and SKU here is made up."""
from datetime import date, datetime, timedelta, timezone

import polars as pl
import pytest

from edots.workings.awb_tracker import models as m
from edots.workings.core import tables
from edots.workings.core.xlsx import write_sheets
from edots.workings.return_recon import pipeline, recon, sources
from edots.workings.return_recon.recon import Register, Return

D = date
TODAY = D(2026, 12, 24)
OLD = D(2026, 12, 1)
OD = "OD100000000000000100"


def ret(**kw) -> Return:
    return Return(**{"portal": "Flipkart", "order": OD, "item": "1", "return_id": "R1", "sku": "FSH-KS-1-M", "return_awb": "AWB1",
                     "delivered": OLD, **kw})


def matched(returns, *pieces, grace=3):
    reg = Register()
    for awbs, order, sku, qty, day in pieces:
        reg.add(awbs, order, sku, qty, day)
    recon.match(returns, reg, TODAY, grace)
    return [(r.status, r.missing) for r in returns]


def test_one_booked_piece_answers_one_return_only():
    two = [ret(return_id="R1"), ret(return_id="R2")]
    assert matched(two, (("AWB1",), OD, "KS-1-M", 1, OLD)) == [(recon.RECEIVED, 0), (recon.SHORT, 1)]


def test_a_return_is_found_by_its_return_awb_its_forward_awb_or_its_order_with_the_same_sku():
    assert matched([ret()], (("RTr:awb1",), "", "OTHER", 1, OLD)) == [(recon.RECEIVED, 0)]
    assert matched([ret(return_awb="", forward_awb="F1")], (("F1",), "", "KS-1-M", 1, OLD)) == [(recon.RECEIVED, 0)]
    assert matched([ret()], ((), "OI:100000000000000103", "KS-1-M", 1, OLD)) == [(recon.RECEIVED, 0)]
    assert matched([ret()], ((), OD, "KS-1-L", 1, OLD)) == [(recon.MISSING, 1)]          # another size of the order


def test_a_replacements_piece_is_not_the_piece_it_replaced():
    """Flipkart's replacement is a second line of the same order and SKU: each comes back with its own AWB."""
    first, second = ret(return_id="R1", return_awb="A1"), ret(return_id="R2", return_awb="A2", delivered=D(2026, 12, 10))
    assert matched([first, second], (("A2",), OD, "KS-1-M", 1, D(2026, 12, 11))) == [(recon.SHORT, 1), (recon.RECEIVED, 0)]
    # booked with the order id and no AWB we know: the one that came back nearest before it
    pieces = [((), OD, "KS-1-M", 1, day) for day in (D(2026, 12, 2), D(2026, 12, 11))]
    assert matched([ret(return_id="R1"), ret(return_id="R2", delivered=D(2026, 12, 10))], pieces[1]) == [(recon.SHORT, 1), (recon.RECEIVED, 0)]
    assert matched([ret(return_id="R2", delivered=D(2026, 12, 10)), ret(return_id="R1")], pieces[0]) == [(recon.SHORT, 1), (recon.RECEIVED, 0)]
    assert matched([ret(return_id="R1"), ret(return_id="R2", delivered=D(2026, 12, 10))], *pieces) == [(recon.RECEIVED, 0)] * 2


def test_an_awb_with_two_items_gives_each_line_its_own_sku_first():
    two = [ret(return_id="R1", sku="FSH-KS-1-L"), ret(return_id="R2")]
    assert matched(two, (("AWB1",), "", "KS-1-M", 1, OLD)) == [(recon.SHORT, 1), (recon.RECEIVED, 0)]


def test_status_of_a_return_with_no_grn():
    assert matched([ret()]) == [(recon.MISSING, 1)]
    assert matched([ret(delivered=TODAY - timedelta(days=3))]) == [(recon.WAITING, 1)]
    assert matched([ret(delivered=None)]) == [(recon.CHECK, 1)]
    assert matched([ret(lost=True)]) == [(recon.LOST, 1)]
    assert matched([ret(received=True)]) == [(recon.RECEIVED, 0)]


def test_the_erps_item_id_holds_the_order_where_its_order_cell_is_empty():
    ids = {"BIN-OD100000000000000100-1": "OD1000000000000001", "BIN-OD100000000000000100@2-1": "OD1000000000000001", "NAN-FN0123456789-1": "FN0123456789",
           "1000001-1000002-1000003-2": "100000110000021000003", "100000000000000001_1": "100000000000000001", "Ex-100000000000000001_2": "100000000000000001",
           "406-1000000-1000001-2": "406-1000000-1000001", "DSBYTOPS100000001": "", "": "", None: ""}
    assert {k: recon.order_of_item(k) for k in ids} == ids
    reg = Register()
    reg.add(("SF1",), "", "KS-1-M", 1, OLD, "BIN-OD100000000000000100-1")           # OMSGuru did not find it: no ORDER ID, the courier's own AWB
    one = ret()
    recon.match([one], reg, TODAY, 3)
    assert (one.status, one.booked) == (recon.RECEIVED, OLD) and not reg.no_id


def test_a_piece_booked_with_no_id_makes_one_return_of_its_batch_a_question_not_a_loss():
    def seen(*returns, batch=OLD):
        reg = Register()
        reg.add((), "", "KS-1-M", 1, OLD + timedelta(days=2), batch=batch)
        recon.match(list(returns), reg, TODAY, 3)
        for r in returns:
            r.status = recon.OMS_ONLY if r.kind == "omsguru" else r.status
        n = recon.without_id(list(returns), reg)
        return n, [(r.status, r.missing) for r in returns]
    assert seen(ret(), ret(return_id="R2")) == (1, [(recon.CHECK, 1), (recon.MISSING, 1)])          # it answers one return only
    assert seen(ret(sku="FSH-KS-1-L")) == seen(ret(), batch=OLD - timedelta(days=9)) == (0, [(recon.MISSING, 1)])
    assert seen(ret(), batch=None) == (1, [(recon.CHECK, 1)])                                        # no batch day: booked within the days a GRN takes
    assert seen(ret(ticket="77")) == (0, [(recon.MISSING, 1)])                                       # its claim is at the portal
    # what OMSGuru received is that piece: nothing is left to book in the ERP, nor for another return
    assert seen(ret(), ret(return_id="R2", kind="omsguru")) == (0, [(recon.MISSING, 1), (recon.RECEIVED, 0)])


def test_text_scanned_from_a_label_is_no_awb_and_its_piece_makes_a_return_a_question(tmp_path):
    """29 Dec 2026: "(30 X 25 X 3) CM" in the AWB cell hid a piece that was here, and its return stood as a claim to raise."""
    from edots.workings.erp_oms_return.pipeline import SHEET
    size, fsn = "(30 X 25 X 3) CM", "DREABC1D2E3FGH4J"
    assert [recon.clean_awb(x) for x in (size, "91 CM", "PREPAID: DO NOT COLLECT CASH", "-", "nan", None, "0", "RTr:fmpp12", "SF-12/3")] == [""] * 7 + ["FMPP12", "SF-12/3"]
    head = ["GRN DATE", "FWD AWB", "RT AWB", "ORDER ID", "ITEM ID", "SKU", "QTY", "ERP REMARK"]
    path = write_sheets(tmp_path / "erp.xlsx", [(SHEET, head, [
        [f"{OLD}", size, None, None, fsn, "KS-1-M", 1, "MYNTRA RTN 21-12-2026"],
        [f"{OLD}", size, None, None, fsn, "KS-1-M", 1, "FBF RTO 10-12-2026"],               # stock back from Flipkart's warehouse: no return
        [f"{OLD}", "86 CM", None, None, "AABBTOP123456789", "KS-2-M", 1, "SJIT RTO 28-11-2026"]])])
    reg, _ = sources.grn_register(path)
    assert not reg.by_awb and {k: len(v) for k, v in reg.no_id.items()} == {"KS-1-M": 1}
    piece, back = reg.no_id["KS-1-M"][0], OLD - timedelta(days=2)
    assert piece.flipkart and reg.could_be(["KS-1-M"], back, portal="AJIO") is None         # its label holds Flipkart's product number
    assert reg.could_be(["KS-1-M"], back, portal="Flipkart") is piece                       # booked two days after, another batch day


def test_the_grn_lines_prove_nothing_in_days_when_many_pieces_were_booked_with_no_id():
    reg = Register()
    for day, bare in ((OLD, 2), (TODAY, 1)):
        reg.add((), "", "KS-1-M", bare, day)
        reg.add(("A",), "", "KS-1-M", 5, day)
    assert reg.unsure(OLD) and not reg.unsure(TODAY)


def test_a_value_that_is_not_known_is_not_zero_and_covers_the_missing_pieces_only():
    rows = [ret(qty=2, value=1000.0), ret(return_id="R2", return_awb="AWB2", sku="FSH-KS-2-M", value=None, ticket="77")]
    matched(rows, (("AWB1",), "", "KS-1-M", 1, OLD))
    [s] = recon.summary(rows, TODAY)
    assert (s["delivered"], s["received"], s["missing"], s["value"], s["valued"], s["claimed"]) == (3, 1, 2, 500.0, 1, 1)
    matched(rows[1:])
    assert recon.summary(rows[1:], TODAY)[0]["value"] is None


def test_the_open_rows_come_back_from_the_workbook_as_they_were(tmp_path):
    rows = [ret(qty=2, value=999.5), ret(portal="AJIO", return_id="R2", return_awb="000123456789", ticket="55")]
    matched(rows, (("AWB1",), "", "KS-1-M", 1, OLD))
    path = pipeline.workbook(tmp_path / pipeline.FILE, recon.summary(rows, TODAY), rows, ["a note"], TODAY)
    short, whole = sorted(pipeline.last_open(path), key=lambda r: r.portal, reverse=True)
    assert whole.key == rows[1].key and whole.return_awb == "000123456789" and whole.ticket == "55" and whole.delivered == OLD
    # one of its two pieces is left: the piece booked before must not answer it again, one booked later does
    assert short.qty == 1 and short.since == TODAY
    assert matched([short], (("AWB1",), "", "KS-1-M", 1, OLD)) == [(recon.SHORT, 1)]
    assert matched([short], (("AWB1",), "", "KS-1-M", 1, TODAY + timedelta(days=1))) == [(recon.RECEIVED, 0)]


def test_rows_a_source_no_longer_shows_stay_open_but_not_those_of_a_whole_master():
    old = [ret(), ret(return_id="R2"), ret(portal="AJIO", return_id="R3")]
    kept = pipeline.carried(old, [ret()], {("Flipkart", "R1")}, {"AJIO"})
    assert [r.return_id for r in kept] == ["R2"]


FK = {"return_id": "R1", "order_item_id": "OI:100000000000000103", "sku": "SKU:FSH-KS-1-M", "quantity": "1", "return_type": "customer_return",
      "reverse_logistics_tracking_id": "RTr:FMPR001", "return_completion_date": "05/12/2026", "return_status": "completed",
      "return_completion_type": "", "fulfilment_type": "NON_FBF"}


def test_flipkart_takes_completed_returns_to_our_own_warehouse_and_the_newest_line(monkeypatch):
    files = {"old": [{**FK, "return_status": "in_transit", "return_completion_date": ""}],
             "new": [FK, {**FK, "return_id": "R2", "fulfilment_type": "FBF"}, {**FK, "return_id": "R3", "return_status": "cancelled"},
                     {**FK, "return_id": "R4", "return_type": "courier_return", "return_completion_type": "lost"}]}
    monkeypatch.setattr(sources, "read_excel_text", lambda f, sheet: pl.DataFrame(files[f]))
    got, seen = sources.flipkart(["old", "new"], {("OD1000000000000001", "KS-1-M"): 640.0})
    assert [(r.return_id, r.kind, r.lost) for r in got] == [("R1", "Customer return", False), ("R4", "RTO", True)]
    assert got[0].order == OD and got[0].return_awb == "FMPR001" and got[0].delivered == D(2026, 12, 5) and got[0].value == 640.0
    assert ("Flipkart", "R3") in seen          # read, so an old open row of it is not carried on


def test_myntra_reads_below_its_heading_rows_and_leaves_sjit_out(tmp_path, monkeypatch):
    from edots.workings.myntra_spf import pipeline as spf
    head = ["order_line_id", "return_id", "STORE ORDER ID", "type", "return_tracking_number", "deliver_to_seller_date", "ORDER AMOUNT", "TICKET ID", "MARK"]
    path = write_sheets(tmp_path / "m.xlsx", [("MAIN", ["title", *[""] * 8], [
        head, ["11", "21", "S1", "RETURN", "MYSR1", "2026-12-01", "700", "", "open"], ["12", "22", "S2", "RTO", "MYSR2", "2026-12-02", "", "9", "paid"],
        ["13", "23", "S3", "RTO", "MYSR3", "2026-12-02", "", "", "sjit"]])])
    monkeypatch.setattr(spf, "not_worked", lambda d: d["MARK"] == "sjit")
    monkeypatch.setattr(spf, "final_status", lambda d: {"open": "Open", "paid": "SPF Paid"}[d["MARK"]])
    got = sources.myntra(path)
    assert [(r.portal, r.item, r.kind, r.received, r.value) for r in got] == [
        ("Myntra MAIN", "11", "Customer return", False, 700.0), ("Myntra MAIN", "12", "RTO", True, None)]
    assert got[0].delivered == D(2026, 12, 1) and got[0].return_awb == "MYSR1"


def test_an_ajio_rto_the_courier_never_took_from_us_is_named_and_not_called_missing(tmp_path):
    head = ["Cust Order No", "RETURN ORDER NUMBER", "JioCode", "SELLER SKU", "Return QTY", "Return AWB No", "FWD AWB", "Return Type", "Return Delivered Date",
            "Delivery Challan Date", "FWD B2B Invoice Amt", "TICKET ID", "STATUS", "OMSGURU STATUS", "MANUAL RETURN STATUS", "COURIER PICKUP"]
    line = lambda n, kind, pickup, oms="": [f"FN{n}", f"RT{n}", "1", "KS-1-M", "1", f"R{n}", f"F{n}", kind, "2026-12-05", "", "500", "", "", oms, "", pickup]  # noqa: E731
    path = write_sheets(tmp_path / "a.xlsx", {"RETURN DELIVERED": (head, [line(1, "RTO", "PICKED UP"), line(2, "RTO", "NOT PICKED UP"), line(3, "RVP", "PICKUP CANCELLED"),
                                                                          line(4, "RTO", "NOT PICKED UP", "Return Received ERP")])})
    notes = []
    got = sources.ajio(path, notes)
    assert [(r.order, r.received) for r in got] == [("FN1", False), ("FN3", False), ("FN4", True)]
    assert len(notes) == 1 and "AJIO: 1 return is not listed" in notes[0] and "FN2" in notes[0]


def test_exim_takes_the_day_from_the_delivery_report():
    line = {"model": "PPMP", "return_id": "5", "seller_sku_code": "KS-1-M", "quantity": "1", "type": "RETURN", "status": "IN_TRANSIT",
            "forward_tracking_number": "F1", "return_tracking_number": "B1", "seller_order_id": "S1"}
    returns = pl.DataFrame([{"order_line_id": "1", **line}, {"order_line_id": "2", **line}, {"order_line_id": "3", **line, "model": "SJIT"}])
    delivery = pl.DataFrame({"order_line_id": ["1", "3"], "deliver_to_seller_date": ["2026-12-05", "2026-12-05"]})
    assert [(r.item, r.delivered) for r in sources.myntra_exim_rows(returns, delivery)] == [("1", D(2026, 12, 5))]


def track(status, raw=""):
    return m.TrackResult(awb="A", partner="X", ok=True, status=status, status_raw=raw)


def test_a_forward_awb_delivered_is_the_customers_delivery_not_a_return():
    assert sources.came_back(track(m.DELIVERED), own_awb=True) is True
    assert sources.came_back(track(m.DELIVERED), own_awb=False) is False
    assert sources.came_back(track(m.RETURN_DELIVERED), own_awb=False) is True
    assert sources.came_back(track(m.RTO, "RTO Delivered"), own_awb=False) is True
    assert sources.came_back(track(m.RTO, "RTO in transit"), own_awb=False) is False
    assert sources.came_back(track(m.NOT_FOUND), own_awb=True) is None and sources.came_back(None, True) is None


class Lookup:
    def __init__(self, client):
        pass

    def lookup_many(self, asks):
        done = {"received_row": {"Received On": datetime(2026, 12, 3)}, "status": "Return Received"}
        return [(asks[0], done), (asks[1], {"received_row": None, "status": "Return Init"})], [asks[2]]


def test_omsguru_is_asked_before_a_return_is_called_missing(monkeypatch):
    from edots.workings.portals import omsguru_returns
    monkeypatch.setattr(omsguru_returns, "ReturnLookup", Lookup)
    rows = [ret(return_id=str(i), return_awb=f"A{i}") for i in range(3)]
    master = ret(return_id="9", return_awb="A9", source="AJIO SPF master")
    matched([*rows, master])
    pipeline.ask_omsguru(object(), [*rows, master])
    assert [r.status for r in rows] == [recon.OMS_ONLY, recon.MISSING, recon.CHECK] and master.status == recon.MISSING
    matched(rows)
    monkeypatch.setattr(Lookup, "lookup_many", lambda _s, asks: ([(a, {"received_row": None, "status": ""}) for a in asks], []))
    pipeline.ask_omsguru(object(), rows)                   # the order is there without this SKU: not known either
    assert {(r.status, r.note) for r in rows} == {(recon.CHECK, "OMSGuru has this order without this SKU")}
    matched(rows)
    pipeline.ask_omsguru(None, rows)                       # OMSGuru not reached: not known, never "missing"
    assert {r.status for r in rows} == {recon.CHECK}


def test_an_old_file_is_not_todays_truth():
    now = datetime(2026, 12, 24, 21, 0, tzinfo=timezone.utc)
    sources.fresh("f", "2026-12-24T14:30:00.000Z", now)
    for modified in (None, "2026-12-21T14:30:00.000Z"):
        with pytest.raises(sources.Stale):
            sources.fresh("f", modified, now)


def test_the_message_names_a_portal_left_out_and_never_gives_it_a_zero():
    rows = [ret()]
    matched(rows)
    text = "\n".join(p for p in pipeline.message(recon.summary(rows, TODAY), rows, ["AJIO left out today: old file"], TODAY) if isinstance(p, str))
    assert "AJIO left out today" in text and "AJIO  " not in text and "1 pieces missing, sale value not known" in text


def test_the_batch_day_is_read_from_the_erps_remark():
    days = {"FL AJIO MEESHO RTN 19-12-2026": D(2026, 12, 19), "MYNTRA TLPL RTN - 21-07-26": D(2026, 7, 21), "CANCLE 16-10-2026 NEW BARCODE": D(2026, 10, 16),
            "RTO 41-12-2026": None, "WRONG RTN": None}
    assert {k: sources.batch_day(k) for k in days} == days


def test_the_register_needs_its_columns(tmp_path):
    from edots.workings.erp_oms_return.pipeline import SHEET
    head = ["GRN DATE", "FWD AWB", "RT AWB", "ORDER ID", "SKU", "QTY"]
    path = write_sheets(tmp_path / "erp.xlsx", [(SHEET, head, [["2026-11-02", "F1", "B1", OD, "KS-1-M", 2]])])
    reg, first = sources.grn_register(path)
    assert first == D(2026, 11, 2) and len(reg.by_awb["B1"]) == 2 and tables.sheet_names(path) == [SHEET]
    with pytest.raises(RuntimeError, match="columns missing"):
        sources.grn_register(write_sheets(tmp_path / "bad.xlsx", [(SHEET, head[:5], [["2026-11-02", "F1", "B1", OD, "KS-1-M"]])]))


def test_a_piece_is_found_by_our_own_sku_and_one_booked_under_another_is_a_question():
    """The ERP books by MasterSheet's MASTER SKU: a design listed again as KS-9 is KS-1 there."""
    def seen(one, *pieces):
        reg = Register()
        for ids, sku, day in pieces:
            reg.add((), ids, sku, 1, day)
        recon.match([one], reg, TODAY, 3)
        recon.without_id([one], reg)
        return one.status
    came = OLD + timedelta(days=1)
    again = dict(sku="FSH-KS-9-M", return_awb="AWB9")
    assert seen(ret(**again), (OD, "KS-1-M", came)) == recon.CHECK                         # another SKU of the order: is it this one?
    assert seen(ret(**again, ours="KS-1-M"), (OD, "KS-1-M", came)) == recon.RECEIVED
    assert seen(ret(**again, ours="KS-1-M"), ("", "KS-1-M", came)) == recon.CHECK          # booked with no id
    assert seen(ret(**again), (OD, "KS-1-M", OLD - timedelta(days=5))) == recon.MISSING    # it came before this return did
    one, other = ret(**again), ret(return_id="R2", return_awb="AWB8", sku="FSH-KS-1-M")
    reg = Register()
    reg.add((), OD, "KS-1-M", 1, came)
    recon.match([one, other], reg, TODAY, 3)
    recon.without_id([one, other], reg)
    assert (one.status, other.status) == (recon.MISSING, recon.RECEIVED)                   # the order's piece is the other return's


def test_flipkart_reads_our_sku_and_the_value_by_it(monkeypatch):
    monkeypatch.setattr(sources, "read_excel_text", lambda f, sheet: pl.DataFrame([FK]))
    [r], _ = sources.flipkart(["f"], {("OD1000000000000001", "KS-7-M"): 500.0}, {"FSH-KS-1-M": "KS-7-M"})
    assert (r.ours, r.value) == ("KS-7-M", 500.0)


def test_a_return_its_master_received_but_the_erp_never_booked_is_to_book_in():
    today, first, back = date(2026, 12, 25), date(2026, 8, 1), date(2026, 12, 10)
    here = {"source": "AJIO SPF master", "received": True, "delivered": back, "sku": "A-1"}
    rows = [ret(order="1", return_awb="R1", **here), ret(order="2", return_awb="R2", **here), ret(order="3", **here, settled=True),
            ret(order="4", **{**here, "delivered": date(2026, 7, 20)}), ret(order="5", **{**here, "delivered": date(2026, 12, 24)}),
            ret(order="6", **{**here, "delivered": None})]
    reg = Register()
    reg.add(["R1"], "1", "A-1", 1, back)
    recon.match(rows, reg, today, 3, first)
    assert [r.status for r in rows] == [recon.RECEIVED, recon.OMS_ONLY] + [recon.RECEIVED] * 4      # booked; paid; before the register; just came; no day
    assert rows[1].missing == 1 and "AJIO SPF master" in rows[1].note
    recon.match(rows, reg, today, 3)
    assert {r.status for r in rows} == {recon.RECEIVED}                                             # the first day not known: nothing is said
    reg.add([], "", "B-1", 9, back)                                                                 # days whose pieces mostly have no id
    recon.match(rows, reg, today, 3, first)
    assert rows[1].status == recon.RECEIVED
    assert sources.nothing_to_book("Cancel Init (Received) pickup not done", "") and sources.nothing_to_book("Return Received ERP", "")
    assert not sources.nothing_to_book("Return Received POD", "Return Received")


def test_a_return_omsguru_received_whose_piece_has_no_order_id_is_received_and_told_to_the_orders_master(tmp_path):
    one, lost = ret(ours="KS-1-M"), ret(return_id="R2", return_awb="AWB8", sku="FSH-ZZ-1-M")
    reg = Register()
    reg.add((), "", "KS-1-M", 1, OLD)
    recon.match([one, lost], reg, TODAY, 3)
    one.status = recon.OMS_ONLY                                 # what ask_omsguru found
    recon.without_id([one, lost], reg)
    assert (one.status, one.no_id, lost.status, lost.no_id) == (recon.RECEIVED, True, recon.MISSING, False)
    path = pipeline.workbook(tmp_path / pipeline.FILE, recon.summary([one, lost], TODAY), [lost], [], TODAY, [one])
    from edots.workings.orders_master.sources import looked
    assert list(looked("FLIPKART", path).values()) == [{"AWB1": "RECEIVED"}, {"AWB8": "NOT RECEIVED"}]
    assert [r.key for r in pipeline.last_open(path)] == [lost.key]          # the next run takes only the open ones back


def test_a_flipkart_return_whose_claim_is_paid_is_settled(tmp_path):
    master = write_sheets(tmp_path / "FLIPKART ORDERS MASTER.xlsx", [("ORDERS", ["ORDER ID", "SKU", "SALE VALUE", "CLAIM RECEIVED"], [
        [OD, "FSH-KS-1-M", 500, 300], ["OD200000000000000100", "FSH-KS-1-M", 500, 28], ["OD300000000000000100", "FSH-KS-1-M", 500, None]])])
    paid = sources.flipkart_claims([master])
    assert paid == {("OD1000000000000001", "FSH-KS-1-M"): [300.0]}          # 28 of 500 is a fee given back, not a claim

    lost, again = ret(return_id="R1", lost=True), ret(return_id="R2")            # a replacement: the same order and SKU, one claim paid
    fee, other = ret(return_id="R3", order="OD200000000000000100"), ret(return_id="R4", sku="FSH-KS-1-L")
    came = ret(return_id="R5", return_awb="AWB5", order="OD500000000000000100")
    rows = [again, lost, fee, other, came]
    matched(rows, (("AWB5",), "", "KS-1-M", 1, OLD))
    assert recon.claims_paid(rows, paid) == [300.0]
    assert [(r.status, r.missing) for r in rows] == [(recon.MISSING, 1), (recon.RECEIVED, 0), (recon.MISSING, 1), (recon.MISSING, 1), (recon.RECEIVED, 0)]
    assert lost.settled and "300.00" in lost.note and not came.settled and paid[("OD1000000000000001", "FSH-KS-1-M")] == [300.0]
