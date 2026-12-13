"""The AJIO pickup form goes once a day per courier: a form is sent only after the day's log names it on Drive,
so a log that cannot be read or saved sends nothing (a second run would send it again)."""
import json
from datetime import datetime, timedelta

import pytest

from ultron.workings.ajio_tat import pickup_form as pf
from ultron.workings.ajio_tat import pipeline as pp

NOW = datetime(2026, 12, 12, 15, 0)
DONE = [{"Courier Site": "not picked", "Pickup Deadline": NOW - timedelta(days=2), "Courier": "Bluedart"},
        {"Courier Site": "not picked", "Pickup Deadline": NOW - timedelta(days=1), "Courier": "Delhivery"}]


class Folder:
    def __init__(self, log=None, put_fails=False, read_fails=False):
        self.log, self.put_fails, self.read_fails, self.puts = log, put_fails, read_fails, []

    def download(self, name, dest):
        if self.read_fails:
            raise RuntimeError("drive down")
        if self.log is None:
            return None
        dest.write_text(json.dumps(self.log), encoding="utf-8")
        return dest

    def put(self, src, mime):
        if self.put_fails:
            raise RuntimeError("drive down")
        self.puts.append(json.loads(src.read_text(encoding="utf-8")))
        self.log = self.puts[-1]


@pytest.fixture
def live(monkeypatch):
    sent = []
    import os
    vals = {"AJIO_PICKUP_FORM": "1", "AJIO_FORM_CONTACT": "x", "TAT_DRIVE_FOLDER_ID": "f",
            **{k: os.environ[k] for k in ("AJIO_PICKUP_FORM_URL", "AJIO_PICKUP_FORM_QUESTIONS")}}
    monkeypatch.setattr(pf, "env", lambda k, d="": vals.get(k, d))
    monkeypatch.setattr(pp, "env", lambda k, d="": vals.get(k, d))
    monkeypatch.setattr(pf, "submit", lambda courier, since: sent.append((courier, len(sent))))
    monkeypatch.setattr(pp, "datetime", type("D", (), {"now": staticmethod(lambda: NOW)}))
    return vals, sent


def _use(monkeypatch, folder):
    import ultron.workings.core.drive as drive
    monkeypatch.setattr(drive, "DriveFolder", lambda fid: folder)


def test_a_log_that_cannot_be_saved_sends_no_form(live, monkeypatch):
    _, sent = live
    _use(monkeypatch, Folder(put_fails=True))
    lines = pp.pickup_forms(DONE, dry=False)
    assert sent == []
    assert any("not sent" in x for x in lines)


def test_a_log_that_cannot_be_read_sends_no_form(live, monkeypatch):
    _, sent = live
    _use(monkeypatch, Folder(read_fails=True))
    pp.pickup_forms(DONE, dry=False)
    assert sent == []


def test_no_log_folder_sends_no_form(live, monkeypatch):
    vals, sent = live
    vals.pop("TAT_DRIVE_FOLDER_ID")
    lines = pp.pickup_forms(DONE, dry=False)
    assert sent == []
    assert any("TAT_DRIVE_FOLDER_ID" in x for x in lines)


def test_the_log_names_a_courier_before_its_form_goes(live, monkeypatch):
    _, sent = live
    folder = Folder()
    seen_at_send = []
    monkeypatch.setattr(pf, "submit", lambda courier, since: seen_at_send.append(
        (courier, courier in (folder.log or {}).get(f"{NOW.date()}", []))))
    _use(monkeypatch, folder)
    pp.pickup_forms(DONE, dry=False)
    assert seen_at_send == [("Bluedart", True), ("Delhivery", True)]
    # a second run that day sends nothing
    seen_at_send.clear()
    pp.pickup_forms(DONE, dry=False)
    assert seen_at_send == []


def test_a_form_that_failed_is_taken_off_the_log(live, monkeypatch):
    folder = Folder()

    def submit(courier, since):
        if courier == "Delhivery":
            raise RuntimeError("form not accepted: HTTP 400")
    monkeypatch.setattr(pf, "submit", submit)
    _use(monkeypatch, folder)
    pp.pickup_forms(DONE, dry=False)
    assert folder.log[f"{NOW.date()}"] == ["Bluedart"]


def test_without_the_folder_a_dry_list_still_shows(live, monkeypatch):
    vals, sent = live
    vals.pop("TAT_DRIVE_FOLDER_ID")
    vals.pop("AJIO_PICKUP_FORM")
    lines = pp.pickup_forms(DONE, dry=False)
    assert sent == [] and len([x for x in lines if "would send" in x]) == 2


def test_without_the_form_settings_no_form_goes(live, monkeypatch):
    vals, sent = live
    vals.pop("AJIO_PICKUP_FORM_QUESTIONS")
    folder = Folder()
    _use(monkeypatch, folder)
    lines = pp.pickup_forms(DONE, dry=False)
    assert sent == [] and folder.puts == []
    assert any("AJIO_PICKUP_FORM_QUESTIONS" in x for x in lines), lines
