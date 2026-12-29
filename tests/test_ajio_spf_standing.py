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
    # an RTO the courier never took from us: AJIO calls it delivered back, no parcel ever left
    "R9": ({"Return Type": "RTO", "Return Status": "RETURN_DELIVERED", "COURIER PICKUP": "NOT PICKED UP", "TICKET ID": "2"}, claims.CALLED_OFF),
    # the money was taken back, so the return is real: a cancelled pickup is made again (29 Dec 2026: 189 of 219 had come back)
    "R11": ({"Return Type": "RVP", "COURIER PICKUP": "PICKUP CANCELLED", "3PL Delivery Status": "Shipment Pickup Cancelled", "IC REVERSE": 400}, claims.ON_WAY),
    "R12": ({"Return Type": "RTO", "COURIER PICKUP": "NOT PICKED UP", "IC REVERSE": 400}, claims.CALLED_OFF),
    "R10": ({"Return Type": "RVP", "COURIER PICKUP": "NOT PICKED UP"}, claims.ON_WAY),       # still at the customer's
}
ROWS = [{"RETURN ORDER NUMBER": k, "Return Created Date": "2026-12-20", "FWD B2B Invoice Amt": 400, **r}
        for k, (r, _) in CASES.items()]


def test_where_each_return_stands():
    for row, (_, want) in zip(ROWS, CASES.values()):
        assert (None if claims.is_received(row) else claims.where(row)) == want, row["RETURN ORDER NUMBER"]


def test_the_dashboard_counts_only_the_open_ones():
    ctx = {"errors": [], "pickup": {"tracked": 9}}
    d = pipeline.dashboard_data(ROWS, [], [], {}, ctx, False, TODAY)
    assert (d["returns"], d["received"], d["open"], d["open_with_ticket"]) == (12, 1, 6, 1)
    assert {k: v["count"] for k, v in d["stand"].items()} == {"not_here": 2, "on_way": 4, "settled": 1, "called_off": 4}
    assert d["received"] + sum(v["count"] for v in d["stand"].values()) == d["returns"]
    assert d["open_by_age"][0] == {"age": "0-30", "count": 6, "value": 2400, "not_here": 2}
    assert d["pickup"] == {"PICKED UP": 1, "NOT PICKED UP": 1, "PICKUP CANCELLED": 1}
    text = pipeline.summary(ROWS, [], [], {"dispute": 0, "transit": 0, "missed_dispute": 0}, ctx, False, TODAY)
    assert "Received 1 · 🚛 On the way 4" in text and "not with us <b>2</b>" in text
