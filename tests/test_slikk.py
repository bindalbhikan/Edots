from datetime import date, datetime, timedelta

from edots.workings.portals import slikk

MSG = "USE OTP: {} to log into your Slikk account and start shopping the latest trends - Sliksync Technologies"


def test_otp_newest_after_send_time():
    since = datetime(2026, 12, 5, 12, 50, tzinfo=slikk.IST)
    rows = [
        ["12/5/2026 12:40:00", "JX-SLKCLB-T", MSG.format("111111")],   # before the code was asked for
        ["12/5/2026 12:51:15", "JX-SLKCLB-T", MSG.format("702477")],
        ["12/5/2026 12:51:20", "AX-OTHERS", "OTP: 999999 for your bank"],
        ["bad date", "JX-SLKCLB-T", MSG.format("222222")],
    ]
    assert slikk.otp_in(rows, since) == "702477"
    assert slikk.otp_in(rows[:1], since) is None


class FakeSlikk:
    def __init__(self, rows):
        self.rows, self.asked = rows, None

    def sales(self, start, end):
        self.asked = (start, end)
        return self.rows


def test_units_by_order_date_from_a_wider_window():
    days = [date(2026, 12, 1), date(2026, 12, 2)]
    fake = FakeSlikk([
        {"sku": "A", "order_date": "2026-11-30", "total_quantity": 1},   # outside the report days
        {"sku": "B", "order_date": "2026-12-01", "total_quantity": 2},
        {"sku": "C", "order_date": "2026-12-01", "total_quantity": 1.0},
    ])
    units = slikk.units_by_day(days, fake)
    assert units == {date(2026, 12, 1): 3, date(2026, 12, 2): 0}
    assert fake.asked[0] == date(2026, 11, 30)
    assert fake.asked[1] <= min(date(2026, 12, 4), date.today() + timedelta(days=1))


def test_expires_reads_jwt_exp():
    import base64
    import json
    claims = base64.urlsafe_b64encode(json.dumps({"exp": 1797751277}).encode()).decode().rstrip("=")
    assert slikk.expires(f"x.{claims}.y").year == 2026
    assert slikk.expires("not-a-jwt") is None
