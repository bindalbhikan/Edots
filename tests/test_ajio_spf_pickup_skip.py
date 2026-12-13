"""AJIO SPF courier pickup check: AWBs whose answer cannot change are not tracked every day (13 Dec 2026: the check
took 57 of the run's 74 minutes and grew with every open return), and the master still reads the same."""
from datetime import date, timedelta

from openpyxl import Workbook, load_workbook

from ultron.workings.ajio_spf import claims, pickup
from ultron.workings.awb_tracker import Job, models as m
from ultron.workings.awb_tracker.registry import CourierRegistry
from ultron.workings.awb_tracker.runner import track_all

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
