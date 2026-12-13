"""AJIO SPF: transit tickets and replies only on Wednesday and Saturday in India (AGENTS.md); a full run started on
any other day (/ajiospf, a manual dispatch, the agent) raises only the delivery disputes due (12 Dec 2026: the rule
was only in the worker's cron)."""
from datetime import datetime, timedelta, timezone

import pytest

from ultron.workings.ajio_spf.pipeline import run_mode

IST = timezone(timedelta(hours=5, minutes=30))


@pytest.mark.parametrize("day, mode", [(9, "full"), (12, "full"),                  # Wed 9 Dec, Sat 12 Dec 2026
                                       (7, "disputes"), (8, "disputes"), (10, "disputes"), (11, "disputes"),
                                       (13, "disputes")])
def test_full_only_on_wednesday_and_saturday(day, mode):
    assert run_mode(False, False, datetime(2026, 12, day, 9, 0, tzinfo=IST)) == mode


def test_india_time_decides_the_day():
    # Tuesday 20:00 UTC is Wednesday 01:30 in India
    assert run_mode(False, False, datetime(2026, 12, 8, 20, 0, tzinfo=timezone.utc)) == "full"
    # Saturday 19:00 UTC is Sunday 00:30 in India
    assert run_mode(False, False, datetime(2026, 12, 12, 19, 0, tzinfo=timezone.utc)) == "disputes"


def test_the_asked_narrower_mode_stays():
    wed = datetime(2026, 12, 9, 9, 0, tzinfo=IST)
    assert run_mode(True, False, wed) == "master" and run_mode(False, True, wed) == "disputes"
    assert run_mode(True, True, wed) == "master"
