"""--from / --to of the business report take a month (YYYY-MM) or a full date (YYYY-MM-DD)."""
from datetime import date

import pytest

from ultron.workings.business_report.pipeline import month_of


def test_month_and_full_date_give_the_same_month():
    assert month_of("2026-11") == date(2026, 11, 1)
    assert month_of("2026-11-30") == date(2026, 11, 1)
    assert month_of(" 2025-01-05 ") == date(2025, 1, 1)


@pytest.mark.parametrize("bad", ["2026", "2026-13", "2026-02-30", "Nov-26", "2026-11-01-01", ""])
def test_anything_else_is_refused(bad):
    with pytest.raises(ValueError):
        month_of(bad)
