"""AJIO SPF courier pickup check: AWBs whose answer cannot change are not tracked every day (13 Dec 2026: the check
took 57 of the run's 74 minutes and grew with every open return), and the master still reads the same."""
from datetime import date, datetime, timedelta

from openpyxl import Workbook, load_workbook

from edots.workings.ajio_spf import claims, pickup
from edots.workings.ajio_spf import master_engine as engine
from edots.workings.awb_tracker import Job, models as m
from edots.workings.awb_tracker.registry import CourierRegistry
from edots.workings.awb_tracker.runner import track_all

TODAY = date(2026, 12, 14)
HEAD = ["RETURN ORDER NUMBER", "Return Created Date", "Return AWB No", "Return Carrier Name", "FWD AWB",
        "FWD Carrier Name", "3PL Delivery Status", "OMSGURU STATUS", "MANUAL RETURN STATUS", "COURIER PICKUP",
        "PICKUP DATE", "COURIER STATUS", "COURIER UPDATED", "FWD COURIER STATUS", "FWD COURIER UPDATED"]


def day_for(awb: str, tried: bool) -> date:
    """A day on which `awb` is (tried=True) or is not (tried=False) on its weekly retry."""
    return next(d for d in (TODAY + timedelta(days=i) for i in range(7)) if pickup.weekly(awb, d) == tried)


def row(rt, created, ret, fwd="", pickup_="", status="", fwd_status="", ajio="", oms=""):
    return {"RETURN ORDER NUMBER": rt, "Return Created Date": created, "Return AWB No": ret,
            "Return Carrier Name": "SHADOWFAX", "FWD AWB": fwd, "FWD Carrier Name": "XPRESSBEES",
            "3PL Delivery Status": ajio, "OMSGURU STATUS": oms, "MANUAL RETURN STATUS": "",
            "COURIER PICKUP": pickup_, "PICKUP DATE": None, "COURIER STATUS": status, "COURIER UPDATED": None,
            "FWD COURIER STATUS": fwd_status, "FWD COURIER UPDATED": None}


def test_forward_awb_that_is_delivered_returned_or_cancelled_is_not_tracked():
    for text in ("Order Delivered", "DELIVERED", "DELIVERED_SELLER", "Returned Back to Origin", "RETURNED",
                 "RTO Delivered", "Cancelled"):
        assert pickup.fwd_final({"FWD COURIER STATUS": text}), text
    for text in ("", "Shipped", "Delivery Failed", "Out For Delivery", "Undelivered", "In Transit",
                 "Door step delivery not attempted", "UNKNOWN", "NOT_FOUND", "Return to Origin Intransit"):
        assert not pickup.fwd_final({"FWD COURIER STATUS": text}), text


def test_plan_leaves_out_settled_and_final_awbs_and_retries_not_found_weekly():
    old = TODAY - timedelta(days=90)
    rows = [
        row("RT1", old, "R1", "F1", pickup_="PICKED UP", status="Return Delivered", fwd_status="Delivered"),
        row("RT2", old, "R2", "F2", pickup_="PICKED UP", status="InTransit", fwd_status="NOT_FOUND"),
        row("RT3", old, "R3", pickup_="NO TRACKING", status="NOT_FOUND"),
        row("RT4", TODAY - timedelta(days=10), "R4", pickup_="NO TRACKING", status="NOT_FOUND"),
        row("RT5", old, "R5", "F5", status="", fwd_status="Shipped"),
        row("RT6", old, "R6", "F6", oms="Return Received ERP"),          # received: nothing tracked
    ]
    off = next(d for d in (TODAY + timedelta(days=i) for i in range(7))     # neither F2's nor R3's retry day
               if not pickup.weekly("F2", d) and not pickup.weekly("R3", d))
    jobs, stale, skipped = pickup.plan(rows, off)
    assert [j.awb for j in jobs] == ["R2", "R4", "R5", "F5"]
    assert stale == {"R3"}
    assert skipped == {"return settled": 1, "return not found (weekly)": 1, "forward final": 1,
                       "forward not found (weekly)": 1}

    jobs, stale, _ = pickup.plan(rows[1:2], day_for("F2", tried=True))
    assert [j.awb for j in jobs] == ["R2", "F2"]                     # its weekly day: tried again
    jobs, stale, _ = pickup.plan(rows[2:3], day_for("R3", tried=True))
    assert [j.awb for j in jobs] == ["R3"] and not stale


def test_a_cancelled_pickup_is_asked_again_while_the_return_is_young():
    """29 Dec 2026: 18 parcels under way stood as RETURN CANCELLED by the word on an earlier pickup."""
    rows = [row("RT1", TODAY - timedelta(days=10), "R1", pickup_="PICKUP CANCELLED", status="RPCancel"),
            row("RT2", TODAY - timedelta(days=90), "R2", pickup_="PICKUP CANCELLED", status="RPCancel"),
            {**row("RT3", TODAY - timedelta(days=90), "R3", pickup_="PICKUP CANCELLED", status="RPCancel"), "IC REVERSE": 400}]     # its money is taken
    jobs, _, skipped = pickup.plan(rows, TODAY)
    assert [j.awb for j in jobs] == ["R1", "R3"] and skipped["return settled"] == 1


def test_a_new_return_awb_drops_the_couriers_word_on_the_old_one(tmp_path, monkeypatch):
    heads = list(dict.fromkeys([*engine.REQUIRED_HEADERS, "Return Status", "Return AWB No", "SELLER SKU", "FWD B2B INVOICE No", "FWD AWB", "Return Delivered Date",
                                engine.IMPORTED_HEADER, engine.SUMMARY_ACCOUNT_HEADER, *pickup.COLUMNS, *HEAD]))
    report_heads = ["RETURN ORDER NUMBER", "FWD B2B INVOICE No", "SELLER SKU", "Return Created Date", "Return Status", "Return AWB No", "FWD AWB", "POB ID"]

    def master(rt, invoice, awb, fwd):
        r = dict.fromkeys(heads)
        r.update({"RETURN ORDER NUMBER": rt, "FWD B2B INVOICE No": invoice, "SELLER SKU": "S", "Return Created Date": date(2026, 12, 8), "FWD AWB": fwd,
                  "Return Status": "RETURN_CREATED", "Return AWB No": awb, "COURIER PICKUP": "PICKUP CANCELLED", "COURIER STATUS": "RPCancel"})
        return [r[h] for h in heads]

    rows = [master("RT1", "I1", "OLD1", "F1"), master("RT2", "I2", "OLD2", "F2"), master("RT3", "I3", "SAME", "F3")]
    wb = Workbook()
    wb.worksheets[0].append(report_heads)
    for line in (["RT1", "I1", "S", datetime(2026, 12, 8), "RETURN_CREATED", "NEW1", "F1", "P"],        # the same return, a new pickup
                 ["RT9", "I2", "S", datetime(2026, 12, 12), "RETURN_CREATED", "NEW2", "F2", "P"],       # a later return of the same piece
                 ["RT3", "I3", "S", datetime(2026, 12, 8), "RETURN_DELIVERED", "SAME", "F3", "P"]):
        wb.worksheets[0].append(line)
    wb.save(tmp_path / "r.xlsx")
    monkeypatch.setattr(engine, "input_files", lambda: [tmp_path / "r.xlsx"])
    engine.ingest_input(heads, rows)
    at = {h: i for i, h in enumerate(heads)}
    assert [(r[at["Return AWB No"]], r[at["COURIER PICKUP"]], r[at["COURIER STATUS"]]) for r in rows] == [
        ("NEW1", None, None), ("NEW2", None, None), ("SAME", "PICKUP CANCELLED", "RPCancel")]


def test_check_writes_tracked_rows_keeps_skipped_ones_and_refreshes_stale_from_ajio(tmp_path, monkeypatch):
    old = TODAY - timedelta(days=90)
    rows = [
        row("RT1", old, "R1", "F1", pickup_="PICKED UP", status="InTransit", fwd_status="Delivered"),
        row("RT3", old, "R3", pickup_="NO TRACKING", status="NOT_FOUND", ajio="Return Intransit"),
    ]
    day = next(d for d in (TODAY + timedelta(days=i) for i in range(7)) if not pickup.weekly("R3", d))
    path = tmp_path / "AJIO MASTER.xlsx"
    wb = Workbook()
    wb.remove(wb.worksheets[0])
    ws = wb.create_sheet("RETURN DELIVERED")
    ws.append(HEAD)
    for r in rows:
        ws.append([r[h] for h in HEAD])
    wb.save(path)

    asked = []

    def fake_track_all(jobs, registry, workers=8, progress=True, on_result=None, timings=None):
        asked.extend(j.awb for j in jobs)
        res = m.TrackResult(awb="R1", partner="SHADOWFAX", ok=True, status_raw="Return Delivered",
                            last_update="2026-12-12T10:00:00")
        return [res.finalize()]

    monkeypatch.setattr(pickup, "track_all", fake_track_all)
    monkeypatch.setattr(pickup, "project_registry", lambda: None)
    counts = pickup.check(path, today=day)

    assert asked == ["R1"]                                       # F1 delivered, R3 old not found: not tracked
    got = {r["RETURN ORDER NUMBER"]: r for r in claims.read_sheet(path)}
    assert got["RT1"]["COURIER STATUS"] == "Return Delivered"
    assert got["RT1"]["FWD COURIER STATUS"] == "Delivered"        # kept as it was
    assert got["RT3"]["COURIER PICKUP"] == pickup.PICKED          # AJIO's "Return Intransit", as a fresh miss gives
    assert got["RT3"]["COURIER STATUS"] == "NOT_FOUND"
    assert pickup.verdict(m.TrackResult(awb="R3", partner="SHADOWFAX", status=m.NOT_FOUND),
                          "Return Intransit") == pickup.PICKED
    assert counts["PICKED UP"] == 2 and counts["tracked"] == 1
    assert load_workbook(path).sheetnames == ["RETURN DELIVERED"]


class _Courier:
    name, batch_size = "FAKE", 1

    def fetch(self, awb):
        return m.TrackResult(awb=awb, partner="FAKE", ok=awb != "B").finalize()


class _Registry(CourierRegistry):
    def get(self, partner, awb=None):
        return _Courier()

    def alternatives(self, awb, exclude=""):
        return []


def test_track_all_reports_time_per_courier():
    timings = {}
    out = track_all([Job("A", "FAKE"), Job("B", "FAKE")], _Registry(), workers=2, progress=False, timings=timings)
    assert [r.awb for r in out] == ["A", "B"]
    assert timings["FAKE"]["awbs"] == 2 and timings["FAKE"]["failed"] == 1 and timings["FAKE"]["seconds"] >= 0


def _blue_dart(*scans):
    res = m.TrackResult(awb="B1", partner="BLUEDART", ok=True, status_raw=scans[-1][1])
    res.events = [m.TrackEvent(timestamp=when, status=text) for when, text in scans]
    return res.finalize()


def test_an_order_to_bring_a_parcel_back_is_no_pickup():
    """Blue Dart, 27 Dec 2026: an employee went for the parcel, then AJIO ordered it back. It never left the customer."""
    tried = ("2026-10-03T09:44:00", "Pickup Employee Is Out To P/U Shipment")
    ordered = ("2026-10-13T13:06:00", "Shipper Instructed To Rto The Shipment")
    never = _blue_dart(tried, ordered)
    assert pickup.verdict(never) == pickup.NOT_PICKED and pickup.pickup_date(never) is None

    picked = _blue_dart(tried, ("2026-10-04T18:00:00", "Shipment Picked Up"), ordered)      # picked up first: it is on its way back
    assert pickup.verdict(picked) == pickup.PICKED and pickup.pickup_date(picked) == date(2026, 10, 4)

    # a row written as picked up before this rule is asked again, one that is really back is not
    assert not pickup.settled(row("RT1", TODAY, "B1", pickup_="PICKED UP", status=ordered[1]), TODAY)
    assert pickup.settled(row("RT1", TODAY, "B1", pickup_="PICKED UP", status="RTO Delivered"), TODAY)


def test_no_ticket_for_a_return_the_courier_never_took():
    created = TODAY - timedelta(days=70)
    r = row("RT1", created, "B1", pickup_=pickup.PICKED, status="Shipper Instructed To Rto The Shipment")
    assert claims.decide(r, TODAY, claims.Rules())
    assert claims.decide({**r, "COURIER PICKUP": pickup.NOT_PICKED}, TODAY, claims.Rules()) is None
