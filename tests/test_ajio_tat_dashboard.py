"""What the AJIO TAT working sends to the dashboard: a parcel that missed its time was late by us or by the courier."""
from datetime import datetime, timedelta

import polars as pl

from edots.workings.ajio_tat import pipeline


def order(n: int, process: str | None, tat: str | None, status: str = "Picked On Time", **more) -> dict:
    return {"AWB": f"TEST{n}", "Courier": "BLUEDART", "Order Time": datetime.now() - timedelta(days=1), "Process Status": process,
            "Pickup Status": status, "TAT Result": tat, "Dispatch Deadline": None, "RTS Time": None, "Pickup Time": None, **more}


def test_late_parcels_are_split_between_us_and_the_courier():
    noon = datetime(2026, 12, 23, 12)
    rows = [order(1, "On Time", "CORRECT", **{"Dispatch Deadline": noon, "Pickup Time": noon - timedelta(hours=1)}),
            order(2, "On Time", "NOT CORRECT", **{"Dispatch Deadline": noon, "Pickup Time": noon + timedelta(hours=5)}), order(3, "Late", "NOT CORRECT"),
            order(4, None, "NOT CORRECT"),                                   # no packing time: ours, as the scorecard counts it
            order(5, "Not Processed", "PENDING"), order(6, "Late", "NOT CORRECT", status="Cancelled")]
    day, = pipeline.dashboard_data(pl.DataFrame(rows, infer_schema_length=None, schema_overrides={c: pl.Datetime for c in ("Dispatch Deadline", "RTS Time", "Pickup Time")}))["days"]
    assert {k: day[k] for k in ("orders", "correct", "not_correct", "ours", "pending", "same_day")} == {
        "orders": 5, "correct": 1, "not_correct": 3, "ours": 2, "pending": 1, "same_day": 2}
