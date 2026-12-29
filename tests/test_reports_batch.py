"""The morning reports batch (9 AM): every report the workings read is asked for once and saved (Flipkart's Orders,
AJIO's returns / credit notes / orders); the workings only read what it saved and name what is missing, never ask
again; the work schedule keeps the old times on the days before."""
import argparse
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl
import pytest

from edots.workings.core import daily_reports as dr
from edots.workings.portal_sale import pipeline as ps
from edots.workings.reports import pipeline as batch
from edots.workings.work_schedule import pipeline as schedule

D = date


class Folder:
    """A Drive folder in memory: name -> meta."""
    def __init__(self, names=()):
        self.files = {n: {"id": f"id-{n}", "name": n, "mimeType": "x"} for n in names}
        self.trashed = []

    def children(self):
        return dict(self.files)

    def put(self, src, mime="application/octet-stream"):
        self.files[src.name] = {"id": f"id-{src.name}", "name": src.name, "mimeType": "x"}
        return self.files[src.name]["id"]

    def download(self, name, dest):
        if name not in self.files:
            return None
        dest.write_bytes(b"x")
        return dest


def use(monkeypatch, folder):
    monkeypatch.setattr(dr, "_folder", lambda portal, create=False: folder)

    def trash(f, file_id, name):
        f.trashed.append(name)
        f.files.pop(name)
    import edots.workings.core.portal_reports as pr
    monkeypatch.setattr(pr, "_trash", trash)


def test_file_names_say_their_days():
    name = dr.file_name("FLIPKART", "orders", D(2026, 10, 16), D(2026, 12, 14))
    assert name == "FLIPKART ORDER REPORT 2026-10-16 TO 2026-12-14.xlsx"
    assert dr.days_of("FLIPKART", "orders", name) == (D(2026, 10, 16), D(2026, 12, 14))
    assert dr.days_of("FLIPKART", "orders", "FLIPKART SALE NOV-26.xlsx") is None
    assert dr.days_of("AJIO", "orders", name) is None


def test_a_saved_file_replaces_older_ones_but_never_a_newer_one(monkeypatch, tmp_path):
    older = dr.file_name("FLIPKART", "orders", D(2026, 10, 15), D(2026, 12, 13))
    newer = dr.file_name("FLIPKART", "orders", D(2026, 10, 17), D(2026, 12, 15))
    folder = Folder([older, newer, "NOTES.txt"])
    use(monkeypatch, folder)
    src = tmp_path / "Orders.xlsx"
    src.write_bytes(b"x")
    name = dr.save("FLIPKART", "orders", D(2026, 10, 16), D(2026, 12, 14), src)
    assert name == dr.file_name("FLIPKART", "orders", D(2026, 10, 16), D(2026, 12, 14))
    assert folder.trashed == [older] and set(folder.files) == {name, newer, "NOTES.txt"}
    assert dr.have("FLIPKART", "orders", D(2026, 10, 16), D(2026, 12, 14))
    assert not dr.have("FLIPKART", "orders", D(2026, 10, 16), D(2026, 12, 13))
    got = dr.latest("FLIPKART", "orders", tmp_path)
    assert (got.first, got.last) == (D(2026, 10, 17), D(2026, 12, 15))


def test_the_second_try_does_not_ask_flipkart_again(monkeypatch):
    first, last = ps.live_days(D(2026, 12, 15))
    folder = Folder([dr.file_name("FLIPKART", "orders", first, last)])
    use(monkeypatch, folder)
    import edots.workings.core.clients as clients
    monkeypatch.setattr(clients, "flipkart", lambda: (_ for _ in ()).throw(AssertionError("must not ask")))
    assert "already saved" in batch.flipkart_orders(D(2026, 12, 15))
    assert last == D(2026, 12, 14) and (last - first).days >= 59   # the portal sale's 60 days to yesterday


def test_a_failed_part_is_named_and_the_other_is_still_done(monkeypatch, capsys):
    done = []
    monkeypatch.setattr(batch, "myntra_reports", lambda args: done.append("myntra") or 0)
    monkeypatch.setattr(batch, "ajio_reports", lambda today: done.append("ajio") or "saved")
    monkeypatch.setattr(batch, "flipkart_reports", lambda today: (_ for _ in ()).throw(RuntimeError("quota used up")))
    code = batch.run(argparse.Namespace(date=None, only=None, no_telegram=True))
    assert code == 1 and sorted(done) == ["ajio", "myntra"]
    assert "Flipkart: quota used up" in capsys.readouterr().out


def test_only_one_part_runs_when_asked(monkeypatch):
    done = []
    monkeypatch.setattr(batch, "myntra_reports", lambda args: done.append("myntra") or 0)
    monkeypatch.setattr(batch, "flipkart_reports", lambda today: done.append(today) or "saved")
    assert batch.run(argparse.Namespace(date="2026-12-14", only="flipkart", no_telegram=True)) == 0
    assert done == [D(2026, 12, 15)]


def portal_sale_with(monkeypatch, saved, rows_through):
    monkeypatch.setattr(ps.daily_reports, "latest", lambda portal, kind, dest: saved)
    monkeypatch.setattr(ps, "month_file", lambda *a, **k: None)
    monkeypatch.setattr(ps.n, "read_report", lambda path, needed: path)
    monkeypatch.setattr(ps.n, "flipkart_orders", lambda df: {"GROSS": Counter({(rows_through, "FLIPKART"): 3})})


def test_portal_sale_reads_only_the_saved_file(monkeypatch, tmp_path):
    chunks = [(D(2026, 11, 15), D(2026, 12, 14))]
    portal_sale_with(monkeypatch, dr.Saved(tmp_path / "f.xlsx", D(2026, 10, 16), D(2026, 12, 14)), D(2026, 12, 14))
    out = ps.flipkart_source(chunks, tmp_path, live=True)
    assert out.notes == [] and max(out.covered["FLIPKART"]) == D(2026, 12, 14)


def test_portal_sale_names_a_missing_or_old_batch_file(monkeypatch, tmp_path):
    chunks = [(D(2026, 11, 15), D(2026, 12, 14))]
    portal_sale_with(monkeypatch, None, D(2026, 12, 14))
    out = ps.flipkart_source(chunks, tmp_path, live=True)
    assert out.covered == {} and "no report from the 9 AM reports batch" in out.notes[0]
    portal_sale_with(monkeypatch, dr.Saved(tmp_path / "f.xlsx", D(2026, 10, 15), D(2026, 12, 13)), D(2026, 12, 13))
    out = ps.flipkart_source(chunks, tmp_path, live=True)
    assert max(out.covered["FLIPKART"]) == D(2026, 12, 13)          # the 14th is not shown as 0
    assert any("today's 9 AM report is missing" in note for note in out.notes)


def test_the_moved_morning_runs_keep_their_old_time_before_15_dec():
    by_name = {t.name: t for t in schedule.TASKS}
    assert by_name["Morning report"].slots_on(D(2026, 12, 14)) == (9 * 60 + 30,)
    assert by_name["Morning report"].slots_on(D(2026, 12, 15)) == (10 * 60,)
    assert by_name["Myntra SPF master"].slots_on(D(2026, 12, 14)) == (10 * 60,)
    assert by_name["Myntra SPF master"].slots_on(D(2026, 12, 15)) == (10 * 60,)
    disputes = by_name["AJIO SPF master + disputes due"]
    assert disputes.slots_on(D(2026, 12, 14)) == (9 * 60,) and disputes.slots_on(D(2026, 12, 15)) == (10 * 60,)
    old = by_name["Myntra daily reports"]
    assert old.slots_on(D(2026, 12, 14)) == (9 * 60 + 30,) and old.slots_on(D(2026, 12, 15)) == ()
    assert old.retired_by(D(2026, 12, 15)) and not old.retired_by(D(2026, 12, 1))
    assert by_name["Morning reports batch"].slots_on(D(2026, 12, 15)) == (9 * 60,)
    assert by_name["Morning reports batch"].slots_on(D(2026, 12, 14)) == ()      # not there before


def test_the_retired_run_counts_as_done_on_its_last_days():
    i = next(i for i, t in enumerate(schedule.TASKS) if t.name == "Myntra daily reports")
    done = schedule.done_slots(D(2026, 12, 14), D(2026, 12, 15),
                               {"myntra-reports.yml": [datetime(2026, 12, 14, 9, 30, 20)]})
    assert (i, D(2026, 12, 14), 0) in done and not any(k[0] == i and k[1] == D(2026, 12, 15) for k in done)


def test_the_batch_is_registered_everywhere():
    root = Path(__file__).resolve().parents[1]
    assert (root / ".github/workflows/reports.yml").exists()
    assert "Reports - Morning reports batch" in (root / ".github/workflows/agent-watch.yml").read_text(encoding="utf-8")
    assert '"20,31,45 4 * * *"' in (root / "worker/wrangler.toml").read_text(encoding="utf-8")
    worker = (root / "worker/src/worker.js").read_text(encoding="utf-8")
    for line in ('{ id: "reports", ist: "9:00 AM daily", cron: "30 3 * * *"',
                 '{ id: "morning", ist: "10:00 AM daily", cron: "30 4 * * *"',
                 '{ id: "myntraspf", ist: "10:00 AM daily", cron: "30 4 * * *"',
                 '{ id: "ajiospf-wed-sat", ist: "10:00 AM Wed, Sat", cron: "30 4 * * *"'):
        assert line in worker


def test_a_set_replaces_the_older_set_and_is_read_back_whole(monkeypatch, tmp_path):
    old = [dr.file_name("AJIO", "returns", D(2026, 9, 15), D(2026, 10, 14)),
           dr.file_name("AJIO", "returns", D(2026, 10, 15), D(2026, 11, 13))]
    folder = Folder(old)
    use(monkeypatch, folder)
    parts = []
    for i, (a, b) in enumerate([(D(2026, 10, 16), D(2026, 11, 14)), (D(2026, 11, 15), D(2026, 12, 14))]):
        f = tmp_path / f"p{i}.xlsx"
        f.write_bytes(b"x")
        parts.append((a, b, f))
    names = dr.save_set("AJIO", "returns", parts)
    assert sorted(folder.trashed) == sorted(old) and set(folder.files) == set(names)
    assert dr.covers("AJIO", "returns", D(2026, 10, 20), D(2026, 12, 14))
    assert not dr.covers("AJIO", "returns", D(2026, 10, 1), D(2026, 12, 14))
    got = dr.read("AJIO", "returns", D(2026, 11, 1), D(2026, 12, 15), tmp_path / "read")
    assert len(got.files) == 2 and got.missing == [D(2026, 12, 15)] and got.through == D(2026, 12, 14)
    assert dr.missing_text([D(2026, 12, 1), D(2026, 12, 2), D(2026, 12, 3), D(2026, 12, 5)]) == "01 Dec to 03 Dec, 05 Dec"


def test_the_ajio_part_saves_each_kind_once_and_not_on_the_second_try(monkeypatch, tmp_path):
    import edots.workings.ajio_spf.pipeline as spf
    import edots.workings.core.clients as clients
    folder = Folder()
    use(monkeypatch, folder)
    today = D(2026, 12, 15)
    monkeypatch.setattr(spf, "report_windows", lambda day, work, rec=None: (D(2026, 9, 1), D(2026, 8, 1)))

    class Ajio:
        asked = []

        def rtv_reports(self, a, b):
            self.asked.append(("rtv", a, b))
            return [(a, D(2026, 9, 30), b"r"), (D(2026, 10, 1), b, b"r")]

        def credit_note_reports(self, a, b):
            self.asked.append(("cn", a, b))
            return [(a, b, b"c")]

        def order_report_or_empty(self, a, b):
            self.asked.append(("orders", a, b))
            return b""
    client = Ajio()
    monkeypatch.setattr(clients, "ajio", lambda: client)
    batch.ajio_reports(today)
    kinds = [k for k, *_ in client.asked]
    assert kinds.count("rtv") == 1 and kinds.count("cn") == 1 and kinds.count("orders") == len(ps.live_chunks(today))
    assert client.asked[0] == ("rtv", D(2026, 9, 1), today)
    assert dr.covers("AJIO", "orders", *ps.live_days(today))
    client.asked.clear()
    assert "already saved" in batch.ajio_reports(today) and client.asked == []


def test_ajio_spf_reads_the_batch_files_and_names_missing_days(monkeypatch, tmp_path):
    import pytest

    import edots.workings.ajio_spf.pipeline as spf
    folder = Folder([dr.file_name("AJIO", "returns", D(2026, 9, 1), D(2026, 9, 30)),
                     dr.file_name("AJIO", "returns", D(2026, 10, 1), D(2026, 12, 14))])
    use(monkeypatch, folder)
    spf.saved_reports("returns", D(2026, 9, 10), D(2026, 12, 14), tmp_path, lambda a, b: f"{a:%Y-%m-%d} to {b:%Y-%m-%d}.xlsx")
    assert sorted(p.name for p in tmp_path.glob("*.xlsx")) == ["2026-09-10 to 2026-09-30.xlsx", "2026-10-01 to 2026-12-14.xlsx"]
    monkeypatch.setenv("REPORTS_WAIT_MINUTES", "0")
    with pytest.raises(RuntimeError, match="no AJIO returns report for 15 Dec"):
        spf.saved_reports("returns", D(2026, 9, 10), D(2026, 12, 15), tmp_path, lambda a, b: f"{a}.xlsx")


class Portal:
    """A Myntra portal whose jobs cover nothing: asking would call schedule."""
    def jobs(self, n=100):
        return []

    def schedule(self, *a, **k):
        raise AssertionError("must not ask Myntra")


def test_no_myntra_working_asks_for_a_report(monkeypatch):
    import pytest

    from edots.workings.core import myntra_listings
    from edots.workings.portals import myntra as mp
    import edots.workings.core.clients as clients
    portal = Portal()
    files, covered = mp.MyntraPortal.reports(portal, [D(2026, 12, 13), D(2026, 12, 14)], wait_minutes=0, ask=False)
    assert files == [] and covered == set()
    monkeypatch.setattr(clients, "myntra", lambda account: portal)
    with pytest.raises(RuntimeError, match="no MAIN listings report"):
        myntra_listings.listings_report("MAIN", D(2026, 12, 14))


def test_portal_sale_leaves_ajio_out_when_the_batch_saved_no_orders(monkeypatch, tmp_path):
    import pytest
    today = D(2026, 12, 15)
    chunks = ps.live_chunks(today)
    folder = Folder([dr.file_name("AJIO", "returns", chunks[0][0] - timedelta(days=30), today)])
    use(monkeypatch, folder)
    monkeypatch.setattr(ps, "month_file", lambda *a, **k: None)
    monkeypatch.setattr(ps.n, "read_report", lambda path, column: pl.DataFrame({"x": [1]}))
    import edots.workings.core.clients as clients
    monkeypatch.setattr(clients, "ajio", lambda: (_ for _ in ()).throw(AssertionError("must not ask AJIO")))
    with pytest.raises(RuntimeError, match="no AJIO orders report from the 9 AM reports batch"):
        ps.ajio_source(chunks, today - timedelta(days=1), tmp_path, live=True)


def test_the_parts_are_loaded_before_they_run_side_by_side():
    """15 Dec 2026: openpyxl first imported by two parts at once broke, Flipkart and AJIO were not saved."""
    import subprocess
    import sys
    code = ("import sys\nfrom edots.workings.reports import pipeline as b\nseen = []\n"
            "b.flipkart_reports = b.ajio_reports = lambda today: seen.append('openpyxl.styles' in sys.modules"
            " and 'edots.workings.ajio_spf.pipeline' in sys.modules) or 'saved'\n"
            "b.myntra_reports = lambda args: 0\n"
            "assert b.run(__import__('argparse').Namespace(date=None, only=None, no_telegram=True)) == 0\n"
            "assert seen == [True, True], seen\n")
    got = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)
    assert got.returncode == 0, got.stderr[-800:]


def test_a_window_that_has_only_just_begun_is_held_by_the_newest_file():
    """24 Dec 2026: AJIO had no credit note yet for the week of 20 Dec, the SPF run read it as a missing report."""
    one, two = Path("a.xlsx"), Path("b.xlsx")
    parts = [(D(2026, 12, 6), D(2026, 12, 12), one), (D(2026, 12, 13), D(2026, 12, 19), two)]
    assert batch.up_to(parts, D(2026, 12, 24)) == [parts[0], (D(2026, 12, 13), D(2026, 12, 24), two)]
    assert batch.up_to(parts, D(2026, 12, 19)) == parts
    assert batch.up_to(parts, D(2026, 12, 27)) == parts          # longer than a window: named as missing
    assert batch.up_to([], D(2026, 12, 24)) == []


def test_flipkart_asks_for_both_reports_and_names_the_one_that_failed(monkeypatch):
    """24 Dec 2026: the Returns report joined the batch for the return reconciliation."""
    def flipkart_orders(today):
        raise RuntimeError("quota used up")
    monkeypatch.setattr(batch, "flipkart_orders", flipkart_orders)
    done = []
    monkeypatch.setattr(batch, "flipkart_returns", lambda today: done.append(today) or "returns saved")
    with pytest.raises(RuntimeError, match="^orders: quota used up$"):
        batch.flipkart_reports(D(2026, 12, 15))
    assert done == [D(2026, 12, 15)]


def test_the_flipkart_returns_of_135_days_are_asked_for_once_a_day(monkeypatch):
    """25 Dec 2026: with 45 days only, a return that came back late stayed open for good; 29 Dec 2026: with 90, an open return left
    the stuck orders on its 91st day. An older window failing leaves the others saved, and the second try asks only for what is missing."""
    import edots.workings.core.clients as clients
    folder = Folder([dr.file_name("FLIPKART", "returns", D(2026, 10, 30), D(2026, 12, 13)), dr.file_name("FLIPKART", "returns", D(2026, 9, 15), D(2026, 10, 29))])
    use(monkeypatch, folder)
    new, older, oldest, today = (D(2026, 10, 31), D(2026, 12, 14)), (D(2026, 9, 16), D(2026, 10, 30)), (D(2026, 8, 2), D(2026, 9, 15)), D(2026, 12, 15)

    class Flipkart:
        asked, down = [], True

        def report(self, name, first, last, wait):
            self.asked.append((first, last))
            if self.down and (first, last) == older:
                raise RuntimeError("quota used up")
            return "returns.xlsx", b"x"
    fk = Flipkart()
    monkeypatch.setattr(clients, "flipkart", lambda: fk)
    with pytest.raises(RuntimeError, match="returns of 16 Sep to 30 Oct not saved: quota used up"):
        batch.flipkart_returns(today)
    assert fk.asked == [new, older, oldest] and set(folder.files) == {dr.file_name("FLIPKART", "returns", *w) for w in (new, oldest)}
    fk.asked.clear()
    fk.down = False
    assert "saved" in batch.flipkart_returns(today)
    assert fk.asked == [older] and set(folder.files) == {dr.file_name("FLIPKART", "returns", *w) for w in (new, older, oldest)}
    fk.asked.clear()
    assert "already saved" in batch.flipkart_returns(today) and fk.asked == []


def test_the_reconciliations_read_every_saved_returns_file_oldest_first(monkeypatch, tmp_path):
    from edots.workings.core import portal_reports
    from edots.workings.return_recon import pipeline as rr
    new, older, oldest = (D(2026, 10, 31), D(2026, 12, 14)), (D(2026, 9, 16), D(2026, 10, 30)), (D(2026, 8, 2), D(2026, 9, 15))
    use(monkeypatch, Folder([dr.file_name("FLIPKART", "returns", *w) for w in (new, older, oldest)]))
    monkeypatch.setattr(portal_reports, "load", lambda portal, month, kind, work: [tmp_path / f"{month:%b}.xlsx"])
    names = [f.name for f in rr.flipkart_files(D(2026, 12, 15), tmp_path)]
    assert names == ["Sep.xlsx", "Oct.xlsx", "Nov.xlsx", "Dec.xlsx", *[dr.file_name("FLIPKART", "returns", *w) for w in (older, new)]]
    # the order reconciliation follows an order for 120 days
    assert [f.name for f in rr.flipkart_files(D(2026, 12, 15), tmp_path, 120)][4:] == [dr.file_name("FLIPKART", "returns", *w) for w in (oldest, older, new)]
    with pytest.raises(RuntimeError, match="no Returns report after 14 Dec"):
        rr.flipkart_files(D(2026, 12, 18), tmp_path)
