from datetime import date

from edots.workings.myntra_payment.pipeline import _rs, last_month, message, month_total


def test_last_month_and_rupees():
    assert last_month(date(2026, 12, 3)) == (date(2026, 11, 1), date(2026, 11, 30))
    assert last_month(date(2027, 1, 3)) == (date(2026, 12, 1), date(2026, 12, 31))
    assert _rs(1235291.89) == "₹12,35,291.89"
    assert _rs(999.5) == "₹999.50"


def test_month_total_counts_each_utr_once_inside_the_month():
    pays = [
        {"utrNumber": "A", "paymentDate": "2026-11-30", "amount": 100.0, "paymentMethod": "prepaid"},
        {"utrNumber": "A", "paymentDate": "2026-11-30", "amount": 100.0, "paymentMethod": "prepaid"},
        {"utrNumber": "B", "paymentDate": date(2026, 11, 1), "amount": 50.5, "paymentMethod": "postpaid"},
        {"utrNumber": "C", "paymentDate": "2026-12-01", "amount": 999.0, "paymentMethod": "prepaid"},
        {"utrNumber": "D", "paymentDate": "2026-10-31", "amount": 999.0, "paymentMethod": "prepaid"},
    ]
    r = month_total(pays, date(2026, 11, 1), date(2026, 11, 30))
    assert r == {"total": 150.5, "prepaid": 100.0, "postpaid": 50.5, "other": 0, "payouts": 2}


def test_failed_account_is_named_not_zero():
    text = message(date(2026, 11, 1), {"MAIN": {"total": 10.0, "prepaid": 10.0, "postpaid": 0.0, "other": 0, "payouts": 1}},
                   {"DBCC": "login ended"})
    assert "Total (1 accounts): ₹10.00" in text and "DBCC: login ended" in text and "Not read" in text
