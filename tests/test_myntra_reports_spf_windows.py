"""The 9:30 AM reports run asks for the SPF master's extra report windows, so the 10 AM SPF run only reuses them."""
import sys
from datetime import date
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from edots.workings.myntra_reports import pipeline as rp
from edots.workings.myntra_spf import pipeline as spf
from edots.workings.portals import myntra as mp

DAY = date(2026, 12, 8)          # the 9:30 run's day = yesterday of the SPF run on 9 Dec


def test_extra_windows_are_spf_windows_minus_the_five():
    extra = set(rp.spf_windows(DAY))
    every = {(rid, a, b) for rid, ranges in spf._windows(date(2026, 12, 9)).items() for a, b in ranges}
    assert extra < every
    assert (mp.REPORT_ID, date(2026, 11, 9), DAY) not in extra          # the 9:30 orders job itself
    assert (mp.REPORT_ID, date(2026, 10, 10), date(2026, 11, 8)) in extra
    assert {rid for rid, _, _ in extra} == {mp.REPORT_ID, mp.SJIT_RETURNS_REPORT_ID}


def test_first_pass_skips_the_five_reports_and_never_waits():
    portal = mock.Mock()
    portal.jobs.return_value = []
    rp.ask_spf_windows(portal, "MAIN", DAY, first=True)
    asked = [c.args[2] for c in portal.schedule.call_args_list]
    assert asked and set(asked) == {mp.SJIT_RETURNS_REPORT_ID}
    assert all(c.kwargs["cooldown_wait"] == 0 for c in portal.schedule.call_args_list)


def test_second_pass_asks_the_rest_and_a_job_on_the_portal_is_reused():
    portal = mock.Mock()
    first, *rest = rp.spf_windows(DAY)
    rid, a, b = first
    portal.jobs.return_value = [{"reportId": rid, "status": "COMPLETED", "createdOn": 1,
                                 "queryParams": {"reportStartDate": f"{a}", "reportEndDate": f"{b}"}}]
    with mock.patch.object(mp, "job_range", side_effect=lambda j, r: (a, b) if r == rid else None):
        left = rp.ask_spf_windows(portal, "MAIN", DAY, first=False)
    assert left == []
    assert portal.schedule.call_count == len(rest)
