"""awb_tracker models.to_iso: the couriers' dates, the comma cases included."""
from ultron.workings.awb_tracker.models import to_iso


def test_month_name_date_with_comma_is_one_date():
    # XpressBees' EDD: split at the comma, the year alone was read as epoch seconds (1970) until 20 Dec 2026
    assert to_iso("Dec 19, 2026") == "2026-12-19T00:00:00"
    assert to_iso("jun 18, 2026") == "2026-06-18T00:00:00"
    assert to_iso("Jun 18, 2026 16:12") == "2026-06-18T16:12:00"


def test_two_dates_in_one_field_keep_the_first():
    assert to_iso("18-04-2026, 22-04-2026") == "2026-04-18T00:00:00"
    assert to_iso("5 December 2026, Saturday") == "2026-12-05T00:00:00"


def test_a_year_after_a_comma_is_not_epoch_seconds():
    assert to_iso("soon, 2026") == "soon, 2026"


def test_epoch_and_iso_still_read():
    assert to_iso(1797309000) == "2026-12-15T10:00:00"
    assert to_iso("1797309000123") == "2026-12-15T10:00:00"
    assert to_iso("2026-12-15T10:00:00+05:30") == "2026-12-15T10:00:00"
    assert to_iso("not a date") == "not a date"
