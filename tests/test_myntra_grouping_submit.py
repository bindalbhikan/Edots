"""Myntra grouping submit (12 Dec 2026): the job list is read to an empty page; an account whose jobs were not read
gets no upload; a file just sent holds back a later file with any of its styles, also when its answer was lost."""
import polars as pl

from ultron.workings.core.xlsx import write_sheets
from ultron.workings.myntra_grouping import submit as sb
from ultron.workings.portals import myntra as mp
from ultron.workings.return_analysis import sources


class Portal:
    def __init__(self, jobs_pages=None, lose_answer=False):
        self.jobs_pages, self.lose_answer, self.sent = jobs_pages or [], lose_answer, []

    def style_grouping_jobs(self, size, page):
        return self.jobs_pages[page - 1] if page <= len(self.jobs_pages) else []

    def style_grouping_submit(self, name, data):
        self.sent.append(name)
        if self.lose_answer:
            raise mp.PortalUnsure("portal down: HTTP 504; the portal may have done it, not sent again")
        return 100 + len(self.sent)

    def cookies(self):
        return []


def _install(monkeypatch, portals):
    def portal_of(account):
        p = portals[account]
        if isinstance(p, Exception):
            raise p
        return p
    monkeypatch.setattr(sources, "myntra_portal", portal_of)
    monkeypatch.setattr(mp, "save_to_worker", lambda *a, **k: True)


def _job(i):
    return {"id": i, "status": "COMPLETED", "totalRecords": 1, "processedRecords": 1, "erredRecords": 0,
            "createdAt": "2026-12-01T00:00:00Z"}


def test_jobs_are_read_to_an_empty_page(monkeypatch):
    # the portal gives 100 a page whatever is asked: the old "fewer than 200: last page" stopped after page 1
    _install(monkeypatch, {"MAIN": Portal([[_job(i) for i in range(100)], [_job(i) for i in range(100, 150)]])})
    record, problems, unread = sb.sync_jobs(sb.read_record(None), ["MAIN"])
    assert record.height == 150 and not problems and not unread


def test_the_same_page_again_ends_the_list(monkeypatch):
    same = [_job(i) for i in range(10)]
    _install(monkeypatch, {"MAIN": Portal([same, same, same])})
    record, _, _ = sb.sync_jobs(sb.read_record(None), ["MAIN"])
    assert record.height == 10


def _files(tmp_path, seller, *styles_per_file):
    acc = tmp_path / f"ACC-{seller}"
    acc.mkdir()
    for n, styles in enumerate(styles_per_file):
        write_sheets(acc / f"{n}_BRAND_Kurta.xlsx",
                     [("Sheet1", ["Unique ID", "Group Type", "Style ID"], [[f"U{n}", "COLOR", s] for s in styles])])


def test_an_account_whose_jobs_were_not_read_gets_no_upload(monkeypatch, tmp_path):
    seller = sb.SELLER_OF["MAIN"]
    _files(tmp_path, seller, ["1", "2"])
    portal = Portal()
    _install(monkeypatch, {"MAIN": portal})
    _, problems, unread = sb.sync_jobs(sb.read_record(None), ["MAIN"])
    _install(monkeypatch, {"MAIN": RuntimeError("down")})
    _, problems, unread = sb.sync_jobs(sb.read_record(None), ["MAIN"])
    assert unread == {"MAIN"}
    _install(monkeypatch, {"MAIN": portal})
    record, problems, n, _ = sb.submit(tmp_path, sb.read_record(None), pause=0, unread=unread)
    assert portal.sent == [] and n == 0 and any("not read" in p for p in problems)


def test_overlapping_files_do_not_both_go(monkeypatch, tmp_path):
    seller = sb.SELLER_OF["MAIN"]
    _files(tmp_path, seller, ["1", "2"], ["2", "3"], ["4"])
    portal = Portal()
    _install(monkeypatch, {"MAIN": portal})
    record, problems, n, skipped = sb.submit(tmp_path, sb.read_record(None), pause=0)
    assert portal.sent == ["0_BRAND_Kurta.xlsx", "2_BRAND_Kurta.xlsx"] and skipped["waiting on Myntra"] == 1


def test_a_lost_answer_holds_overlapping_files_back(monkeypatch, tmp_path):
    seller = sb.SELLER_OF["MAIN"]
    _files(tmp_path, seller, ["1", "2"], ["2", "3"])
    portal = Portal(lose_answer=True)
    _install(monkeypatch, {"MAIN": portal})
    record, problems, n, skipped = sb.submit(tmp_path, sb.read_record(None), pause=0)
    assert portal.sent == ["0_BRAND_Kurta.xlsx"] and n == 0
    assert record.filter(pl.col("JOB STATUS").str.starts_with("ANSWER LOST")).height == 1
