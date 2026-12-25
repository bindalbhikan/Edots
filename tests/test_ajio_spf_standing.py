"""Only a return that is on its way, or that AJIO delivered and the warehouse never got, is open (25 Dec 2026: the
dashboard's 735 "still open" also held 178 returns AJIO had paid and never taken back and 53 cancelled ones)."""
from datetime import date

from edots.workings.ajio_spf import claims, pipeline

TODAY = date(2026, 12, 25)
CASES = {
    "R1": ({"OMSGURU STATUS": "Return Received ERP", "Return Status": "RETURN_DELIVERED"}, None),
    "R2": ({"Return Status": "RETURN_DELIVERED", "Delivery Challan Date": "2026-08-01", "G4 PAYMENT": 400, "IC REVERSE": 400,
            "TICKET ID": "1"}, claims.NOT_HERE),
    "R3": ({"3PL Delivery Status": "Return Delivered", "Return Delivered Date": "2026-12-01", "G4 PAYMENT": 400}, claims.NOT_HERE),
    "R4": ({"3PL Delivery Status": "Return Intransit", "COURIER PICKUP": "PICKED UP"}, claims.ON_WAY),
    "R5": ({"G4 PAYMENT": 400, "COURIER PICKUP": "PICKUP CANCELLED"}, claims.SETTLED),
    "R6": ({"3PL Delivery Status": "Shipment Pickup Cancelled"}, claims.CALLED_OFF),
    "R7": ({"COURIER PICKUP": "PICKUP CANCELLED"}, claims.CALLED_OFF),
    "R8": ({"G4 PAYMENT": 400, "IC REVERSE": 400}, claims.ON_WAY),       # taken back, the parcel is still to come
}
ROWS = [{"RETURN ORDER NUMBER": k, "Return Created Date": "2026-12-20", "FWD B2B Invoice Amt": 400, **r}
        for k, (r, _) in CASES.items()]


def test_where_each_return_stands():
    for row, (_, want) in zip(ROWS, CASES.values()):
        assert (None if claims.is_received(row) else claims.where(row)) == want, row["RETURN ORDER NUMBER"]


def test_the_dashboard_counts_only_the_open_ones():
    ctx = {"errors": [], "pickup": {"tracked": 9}}
    d = pipeline.dashboard_data(ROWS, [], [], {}, ctx, False, TODAY)
    assert (d["returns"], d["received"], d["open"], d["open_with_ticket"]) == (8, 1, 4, 1)
    assert {k: v["count"] for k, v in d["stand"].items()} == {"not_here": 2, "on_way": 2, "settled": 1, "called_off": 2}
    assert d["received"] + sum(v["count"] for v in d["stand"].values()) == d["returns"]
    assert d["open_by_age"][0] == {"age": "0-30", "count": 4, "value": 1600, "not_here": 2}
    assert d["pickup"] == {"PICKED UP": 1}
    text = pipeline.summary(ROWS, [], [], {"dispute": 0, "transit": 0, "missed_dispute": 0}, ctx, False, TODAY)
    assert "Received 1 · 🚛 On the way 2" in text and "not with us <b>2</b>" in text
