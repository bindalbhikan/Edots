"""Myntra TAT: the SLA is Myntra's pack-by time from the Seller API, OMSGuru's (by AWB) when the API has none.
Live check 23 Nov 2026: 1,259 orders scored, 58 late both ways, every SLA equal."""
from datetime import date, datetime

import polars as pl

from edots.workings.myntra_tat import pipeline as tat

NOW = datetime(2026, 11, 23, 18, 30)
REP = pl.DataFrame({
    "account": ["MAIN", "MAIN", "MAIN"], "awb": ["A1", "A2", "A3"], "courier": ["EK", "EK", "XB"],
    "status": ["C", "C", "C"], "so": ["s1", "s2", "s3"], "po": ["PPMP", "PPMP", "FBM"],
    "created": [datetime(2026, 11, 18, 10)] * 3, "packed": [datetime(2026, 11, 19, 9)] * 3,
    "pickup": [datetime(2026, 11, 19, 15), datetime(2026, 11, 20, 15), datetime(2026, 11, 19, 15)],
    "cancelled": pl.Series([None, None, None], dtype=pl.Datetime("us"))})
OMS = {"A1": datetime(2026, 11, 19, 12), "A2": datetime(2026, 11, 21, 12), "A3": datetime(2026, 11, 20, 12)}


def test_the_api_sla_wins_and_omsguru_fills_the_rest():
    api = {"s1": datetime(2026, 11, 20, 12), "s2": datetime(2026, 11, 19, 12)}   # s3 (FBM) not in the API
    df = tat.score(REP, OMS, date(2026, 11, 16), date(2026, 11, 21), NOW, api).sort("awb")
    assert df["sla"].to_list() == [api["s1"], api["s2"], OMS["A3"]]
    assert df["late"].to_list() == [False, True, False]


def test_without_the_api_omsguru_scores_as_before():
    df = tat.score(REP, OMS, date(2026, 11, 16), date(2026, 11, 21), NOW).sort("awb")
    assert df["sla"].to_list() == [OMS["A1"], OMS["A2"], OMS["A3"]]
    assert df["late"].to_list() == [False, False, False]                 # A1: picked up at 3 PM of its pack-by day


def test_late_is_packed_after_the_pack_by_time_or_picked_up_on_a_later_day():
    sla, day = datetime(2026, 11, 20, 12), lambda d, h: datetime(2026, 11, d, h)  # noqa: E731
    lines = {"in time": (day(19, 18), day(20, 15)), "next day": (day(19, 18), day(21, 9)), "packed late": (day(20, 13), day(20, 15)),
             "not picked": (day(19, 18), None), "not packed": (None, None), "fbm": (day(19, 18), None)}
    rep = pl.DataFrame([{"account": "MAIN", "awb": k, "courier": "ML", "status": "", "so": k, "po": "FBM" if k == "fbm" else "PPMP",
                         "created": day(18, 10), "packed": a, "pickup": b, "cancelled": None} for k, (a, b) in lines.items()],
                       schema_overrides={"cancelled": pl.Datetime("us")}, infer_schema_length=None)
    score = lambda now: {r["awb"]: (r["on_time"], r["late"], r["ours"]) for r in tat.score(  # noqa: E731
        rep, dict.fromkeys(lines, sla), date(2026, 11, 16), date(2026, 11, 21), now).iter_rows(named=True)}
    assert score(NOW) == {"in time": (True, False, False), "next day": (False, True, False), "packed late": (False, True, True),
                          "not picked": (False, True, False), "not packed": (False, True, True)}       # Myntra's warehouse sends an FBM order
    assert score(day(20, 11))["not picked"] == score(day(20, 11))["not packed"] == (False, False, False)      # its day is not over
