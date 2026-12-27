"""AJIO TAT: the pickup time is a pickup, or the first movement of a parcel; AJIO's order to bring it back is neither."""
from datetime import datetime, timedelta

import polars as pl

from edots.workings.ajio_tat import pipeline, tat_engine
from edots.workings.awb_tracker import models as m

TRIED, ORDERED = "Pickup Employee Is Out To P/U Shipment", "Shipper Instructed To Rto The Shipment"
DAY = datetime(2026, 10, 3, 9)
CALL = DAY + timedelta(days=10)
SCANS = {"NEVER": [(DAY, TRIED), (CALL, ORDERED)],
         "TAKEN": [(DAY, TRIED), (DAY + timedelta(days=1), "Shipment Picked Up"), (CALL, ORDERED)],
         "MOVED": [(DAY, TRIED), (DAY + timedelta(days=2), "Shipment Arrived At Hub")]}


def _events(*awbs):
    return pl.DataFrame([{"AWB": a, "ts": ts, "STATUS": s} for a in awbs for ts, s in SCANS[a]])


def _master(**picked):
    rows = [{"Invoice No": f"I{i}", "Order ID": str(i), "AWB": a, "Courier": "BLUEDART", "Order Time": DAY - timedelta(days=1),
             "Dispatch Deadline": DAY + timedelta(days=1), "Processed Time": DAY, "RTS Time": DAY, "RTS Exact": True, "Pickup Time": t,
             "OMS Item Status": "Delivered", "Courier Status": "RTO"} for i, (a, t) in enumerate(picked.items())]
    return pl.DataFrame(rows, schema_overrides=tat_engine.SCHEMA).with_columns(
        pl.lit(None, dtype=t).alias(c) for c, t in tat_engine.SCHEMA.items() if c not in rows[0])


def test_an_order_to_bring_a_parcel_back_is_no_pickup():
    ev = _events("NEVER", "TAKEN", "MOVED")
    got = {r["AWB"]: r for r in tat_engine.pickup_times(ev).iter_rows(named=True)}
    assert got["NEVER"]["Pickup Time"] is None and got["NEVER"]["Pickup Source"] == "No pickup scan"
    assert got["TAKEN"]["Pickup Time"] == DAY + timedelta(days=1)
    assert got["MOVED"]["Pickup Time"] == DAY + timedelta(days=2)
    assert tat_engine.called_back(ev).rows() == [("NEVER", CALL)]


def test_a_parcel_called_back_before_any_pickup_is_cancelled_and_its_false_pickup_goes():
    ev = _events("NEVER", "TAKEN")
    summ = pl.DataFrame({"AWB": ["NEVER", "TAKEN"], "STATUS": ["RTO", "RTO"]})
    # the master of before: the order to bring it back stood there as its pickup
    df = tat_engine.apply_tracking(_master(NEVER=CALL, TAKEN=DAY + timedelta(days=1)), summ, ev)
    df = tat_engine.apply_status(df, CALL)
    rows = {r["AWB"]: (r["Pickup Time"], r["Courier Status"], r["Pickup Status"], r["TAT Result"]) for r in df.iter_rows(named=True)}
    assert rows == {"NEVER": (None, "CANCELLED", "Cancelled", "CANCELLED"), "TAKEN": (DAY + timedelta(days=1), "RTO", "On Time", "CORRECT")}
    # AJIO's own pickup time, before the order to bring it back, stands
    kept = tat_engine.apply_tracking(_master(NEVER=DAY + timedelta(days=3)), summ, ev)
    assert kept["Pickup Time"].to_list() == [DAY + timedelta(days=3)]


def test_no_pickup_ticket_for_a_parcel_called_back(monkeypatch):
    def answers(pairs):
        out = []
        for awb in pairs["AWB"]:
            r = m.TrackResult(awb=awb, partner="BLUEDART", ok=True, status_raw=SCANS[awb][-1][1])
            r.events = [m.TrackEvent(timestamp=ts.isoformat(), status=s) for ts, s in SCANS[awb]]
            out.append(r.finalize())
        return out
    monkeypatch.setattr(pipeline, "track_results", answers)
    assert pipeline.courier_pickup_check(_master(NEVER=None, TAKEN=None)) == {"NEVER": "called back", "TAKEN": "picked"}


def test_an_order_asked_for_by_hand_is_tracked_again_though_the_master_calls_it_picked():
    old = tat_engine.apply_status(_master(NEVER=CALL, TAKEN=CALL), CALL)
    none = pl.DataFrame()
    assert pipeline.awbs_to_track(none, old)["AWB"].to_list() == []
    assert pipeline.awbs_to_track(none, old, ["0"])["AWB"].to_list() == ["NEVER"]
    assert pipeline.awbs_to_track(none, old, ["TAKEN"])["AWB"].to_list() == ["TAKEN"]
