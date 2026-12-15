"""The daily portal sale and an account with no order in an older window: EXIM sells since 20 Nov 2026, on 15 Dec its
empty 16 Oct to 14 Nov orders report left every Myntra account out."""
from datetime import date, datetime, timedelta

import pytest

from ultron.workings.portal_sale import pipeline as ps
from ultron.workings.portals import myntra as mp
from ultron.workings.return_analysis import sources

HEAD = "created on,order status,po_type,rto creation date,return creation date\n"
TODAY = date.today()


class Job(tuple):
    """A window (first, last) that also stands for its report job."""
    def get(self, key, default=None):
        return default


OLD = Job((TODAY - timedelta(days=60), TODAY - timedelta(days=31)))
NEW = Job((TODAY - timedelta(days=30), TODAY - timedelta(days=1)))


def run(monkeypatch, tmp_path, files, chunks=(OLD, NEW)):
    """myntra_source with two accounts whose report of a window is files[account, window]."""
    class Portal:
        def __init__(self, account):
            self.account = account

        def jobs(self, n):
            return list(chunks)

        def collect(self, job, wait):
            return "r.csv", files[self.account, job].encode()

        def cookies(self):
            return []
    monkeypatch.setattr(ps, "ACCOUNTS", ["MAIN", "EXIM"])
    monkeypatch.setattr(ps, "month_file", lambda *a, **k: None)
    monkeypatch.setattr(sources, "myntra_portal", Portal)
    monkeypatch.setattr(mp, "covering_job", lambda jobs, report, first, last: Job((first, last)))
    monkeypatch.setattr(mp, "job_range", lambda job, *a: job)
    monkeypatch.setattr(mp, "save_to_worker", lambda *a: None)
    return ps.myntra_source(chunks, tmp_path, live=True)


def order(day):
    return f"{datetime.combine(day, datetime.min.time()).replace(hour=20):%Y-%m-%d %H:%M:%S},C,PPMP,,\n"


def test_an_account_without_orders_yet_does_not_stop_the_others(monkeypatch, tmp_path):
    files = {("MAIN", OLD): HEAD + order(OLD[1]), ("MAIN", NEW): HEAD + order(NEW[1]),
             ("EXIM", OLD): HEAD, ("EXIM", NEW): HEAD + order(NEW[1])}
    out = run(monkeypatch, tmp_path, files)
    assert len(out.notes) == 1 and "EXIM" in out.notes[0] and "no order" in out.notes[0]


@pytest.mark.parametrize("bad", ["", "Internal error\n", "created on\n"])
def test_a_file_that_is_not_a_report_still_leaves_myntra_out(monkeypatch, tmp_path, bad):
    files = {("MAIN", OLD): HEAD + order(OLD[1]), ("MAIN", NEW): HEAD + order(NEW[1]),
             ("EXIM", OLD): bad, ("EXIM", NEW): HEAD + order(NEW[1])}
    with pytest.raises(RuntimeError, match="EXIM"):
        run(monkeypatch, tmp_path, files)


def test_an_empty_report_of_the_latest_days_still_leaves_myntra_out(monkeypatch, tmp_path):
    files = {("MAIN", OLD): HEAD + order(OLD[1]), ("MAIN", NEW): HEAD + order(NEW[1]),
             ("EXIM", OLD): HEAD, ("EXIM", NEW): HEAD}
    with pytest.raises(RuntimeError, match="EXIM"):
        run(monkeypatch, tmp_path, files)
