"""The morning reports batch (9:40 AM): Flipkart's Orders report is asked for once and saved; the portal sale only
reads the saved file and names a missing or old one; the work schedule keeps the old times on the days before."""
import argparse
from collections import Counter
from datetime import date, datetime
from pathlib import Path

from ultron.workings.core import daily_reports as dr
from ultron.workings.portal_sale import pipeline as ps
from ultron.workings.reports import pipeline as batch
from ultron.workings.work_schedule import pipeline as schedule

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
    import ultron.workings.core.portal_reports as pr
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
    import ultron.workings.core.clients as clients
    monkeypatch.setattr(clients, "flipkart", lambda: (_ for _ in ()).throw(AssertionError("must not ask")))
    assert "already saved" in batch.flipkart_orders(D(2026, 12, 15))
    assert last == D(2026, 12, 14) and (last - first).days >= 59   # the portal sale's 60 days to yesterday


def test_a_failed_part_is_named_and_the_other_is_still_done(monkeypatch, capsys):
    done = []
    monkeypatch.setattr(batch, "myntra_reports", lambda args: done.append("myntra") or 0)
    monkeypatch.setattr(batch, "flipkart_orders", lambda today: (_ for _ in ()).throw(RuntimeError("quota used up")))
    code = batch.run(argparse.Namespace(date=None, only=None, no_telegram=True))
    assert code == 1 and done == ["myntra"]
    assert "Flipkart: quota used up" in capsys.readouterr().out


def test_only_one_part_runs_when_asked(monkeypatch):
    done = []
    monkeypatch.setattr(batch, "myntra_reports", lambda args: done.append("myntra") or 0)
    monkeypatch.setattr(batch, "flipkart_orders", lambda today: done.append(today) or "saved")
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
    assert out.covered == {} and "no report from the 9:40 AM reports batch" in out.notes[0]
    portal_sale_with(monkeypatch, dr.Saved(tmp_path / "f.xlsx", D(2026, 10, 15), D(2026, 12, 13)), D(2026, 12, 13))
    out = ps.flipkart_source(chunks, tmp_path, live=True)
    assert max(out.covered["FLIPKART"]) == D(2026, 12, 13)          # the 14th is not shown as 0
    assert any("today's 9:40 AM report is missing" in note for note in out.notes)


def test_the_moved_morning_runs_keep_their_old_time_before_15_dec():
    by_name = {t.name: t for t in schedule.TASKS}
    assert by_name["Morning report"].slots_on(D(2026, 12, 14)) == (9 * 60 + 30,)
    assert by_name["Morning report"].slots_on(D(2026, 12, 15)) == (10 * 60 + 45,)
    assert by_name["Myntra SPF master"].slots_on(D(2026, 12, 14)) == (10 * 60,)
    assert by_name["Myntra SPF master"].slots_on(D(2026, 12, 15)) == (10 * 60 + 45,)
    old = by_name["Myntra daily reports"]
    assert old.slots_on(D(2026, 12, 14)) == (9 * 60 + 30,) and old.slots_on(D(2026, 12, 15)) == ()
    assert old.retired_by(D(2026, 12, 15)) and not old.retired_by(D(2026, 12, 1))
    assert by_name["Morning reports batch"].slots_on(D(2026, 12, 15)) == (9 * 60 + 40,)


def test_the_retired_run_counts_as_done_on_its_last_days():
    i = next(i for i, t in enumerate(schedule.TASKS) if t.name == "Myntra daily reports")
    done = schedule.done_slots(D(2026, 12, 14), D(2026, 12, 15),
                               {"myntra-reports.yml": [datetime(2026, 12, 14, 9, 30, 20)]})
    assert (i, D(2026, 12, 14), 0) in done and not any(k[0] == i and k[1] == D(2026, 12, 15) for k in done)


def test_the_batch_is_registered_everywhere():
    root = Path(__file__).resolve().parents[1]
    assert (root / ".github/workflows/reports.yml").exists()
    assert "Reports - Morning reports batch" in (root / ".github/workflows/agent-watch.yml").read_text(encoding="utf-8")
    assert '"10,15,20,31,45 4,5 * * *"' in (root / "worker/wrangler.toml").read_text(encoding="utf-8")
