"""A complete VMS run must publish Polars SLA dates, including orders without a scan."""
import json
from datetime import date
from types import SimpleNamespace
from unittest.mock import Mock

import polars as pl
import pytest

from edots.workings.core.xlsx import write_sheets
from edots.workings.vms import pipeline as P
from edots.workings.vms.workbook import FIRST_ROW, VmsWorkbook


@pytest.mark.parametrize("scanned", [(True, True), (False, True), (False, False)])
def test_run_saves_and_publishes_orders_with_date_slas(tmp_path, monkeypatch, scanned):
    day = date(2026, 11, 19)
    path = tmp_path / "vms.xlsx"
    # An existing month sheet with its three header rows and one report day.
    write_sheets(path, {"NOV-26": (["November"] + [""] * 12, [["", "TLPL", "", "", "MMRJ", "", "", "BOAT", "", "", "TOTAL", "", ""],
                                                         ["DATE", *["ORDER COUNT", "VMS COUNT", "%"] * 4], [day, *[""] * 12]])})
    frame = pl.DataFrame({
        "SLA Date": pl.Series([day, day], dtype=pl.Date),
        "Code": ["TLPL", "TLPL"],
        "Myntra AWB": ["TEST-AWB-1", "TEST-AWB-2"],
        "In VMS": list(scanned),
    })
    monkeypatch.setattr(P, "report_dates", lambda args: [day])
    drive = SimpleNamespace(upload=Mock())
    monkeypatch.setattr(P, "open_book", lambda args: (drive, path))
    monkeypatch.setattr(P, "collect", lambda dates, cache, chans: (frame, [], []))
    monkeypatch.setattr(P.clients, "omsguru", lambda: None)
    monkeypatch.setattr(P, "channels", lambda client: {"1": "TLPL", "2": "MMRJ", "3": "BOAT", "4": "EXIM"})
    monkeypatch.setattr(P, "output_dir", lambda bot: tmp_path)
    send, publish = Mock(), Mock()
    monkeypatch.setattr(P.telegram, "send", send)
    monkeypatch.setattr(P.dashboard, "publish", publish)
    args = SimpleNamespace(snapshot=None, erp_only=False, only_no_vms=False,
                           no_erp=True, no_telegram=False)

    assert P.run(args) == 0

    drive.upload.assert_called_once_with(path)
    send.assert_called_once()
    publish.assert_called_once()
    key, payload = publish.call_args.args
    assert key == "vms"
    expected = [{"date": day, "code": "TLPL", "awb": f"TEST-AWB-{i}"}
                for i, in_vms in enumerate(scanned, 1) if not in_vms]
    assert payload["no_vms"] == expected
    # Exercise the same date serialization used by the dashboard HTTP publisher.
    encoded = json.loads(json.dumps(payload, default=P.dashboard._default))
    assert encoded["no_vms"] == [{**row, "date": day.isoformat()} for row in expected]
    assert encoded["days"] == [{"date": day.isoformat(), "codes": {
        "TLPL": [2, sum(scanned)], "MMRJ": [0, 0], "BOAT": [0, 0], "EXIM": [0, 0],
    }}]

    saved = VmsWorkbook(path)
    ws = saved.wb["NOV-26"]
    assert (ws.cell(FIRST_ROW, 2).value, ws.cell(FIRST_ROW, 3).value) == (2, sum(scanned))
    assert [ws.cell(2, c).value for c in (2, 5, 8, 11, 14)] == ["TLPL", "MMRJ", "BOAT", "EXIM", "TOTAL"]
    assert [ws.cell(FIRST_ROW, c).value for c in (11, 13, 14, 16)] == [0, "=IFERROR(L4/K4,0)", "=B4+E4+H4+K4", "=IFERROR(O4/N4,0)"]
    rows = list(saved.wb["NO VMS"].iter_rows(min_row=2, values_only=True))
    assert [(r[0].date(), r[1], r[2], r[3]) for r in rows] == [
        (day, "TLPL", r["awb"], "NO VMS") for r in expected
    ]


@pytest.mark.parametrize("erp_only, sheet", [(False, "NOV-26"), (True, "ERP VS VMS NOV-26")])
def test_snapshot_pictures_the_vms_or_the_erp_vs_vms_sheet(tmp_path, monkeypatch, erp_only, sheet):
    import edots.workings.core.snapshot as snapshot
    path = tmp_path / "vms.xlsx"
    write_sheets(path, {"NOV-26": (["x"], [["y"]]), "ERP VS VMS NOV-26": (["x"], [["y"]])})
    monkeypatch.setattr(P, "open_book", lambda args: (None, path))
    monkeypatch.setattr(P, "output_dir", lambda bot: tmp_path)
    png = Mock(return_value=tmp_path / "s.png")
    monkeypatch.setattr(snapshot, "sheet_png", png)
    send = Mock()
    monkeypatch.setattr(P.telegram, "send_file", send)

    assert P.run_snapshot(SimpleNamespace(snapshot="2026-11", erp_only=erp_only, no_telegram=False)) == 0

    assert png.call_args.args[1] == sheet
    assert sheet in send.call_args_list[0].args[1]


def test_snapshot_of_a_missing_erp_vs_vms_sheet_is_named(tmp_path, monkeypatch):
    path = tmp_path / "vms.xlsx"
    write_sheets(path, {"NOV-26": (["x"], [["y"]])})
    monkeypatch.setattr(P, "open_book", lambda args: (None, path))
    with pytest.raises(RuntimeError, match="No ERP VS VMS sheet for 11-2026"):
        P.run_snapshot(SimpleNamespace(snapshot="2026-11", erp_only=True, no_telegram=True))


def test_a_new_myntra_account_of_omsguru_is_mapped_by_itself(monkeypatch):
    monkeypatch.setenv("MYNTRA_CHANNELS", "1:TLPL,2:MMRJ")

    def ch(i, name, login):
        return {"id": i, "channel": name, "account": login}
    listed = [ch("1", "MYNTRA", "a@x"), ch("2", "Myntra DressBerry CC", "b@x"), ch("3", "Myntra PPMP", "A@x"),
              ch("4", "MYNTRA EXIM", "c@x"), ch("5", "MYNTRA EXIM TWO", "d@x"), ch("6", "Flipkart", "e@x")]
    assert P.channels(SimpleNamespace(channels=lambda: listed)) == {"1": "TLPL", "2": "MMRJ", "4": "EXIM", "5": "5"}
    assert P.channels(SimpleNamespace(channels=Mock(side_effect=RuntimeError("down")))) == {"1": "TLPL", "2": "MMRJ"}


@pytest.mark.parametrize("told", [lambda p: {"totalPages": 0, "hasNext": p < 2}, lambda p: {"totalPages": 3}])
def test_every_page_of_vms_scans_is_read(told):
    from edots.workings.vms.vms import VmsClient
    vms = VmsClient("u", "p")
    vms._scans_page = lambda start, end, page: {"list": [{"awb": f"A{page}", "linkedTrackingIds": [f"L{page}"]}], **told(page)}
    assert vms.scanned_awbs(date(2026, 12, 1), date(2026, 12, 3)) == {"A0", "A1", "A2", "L0", "L1", "L2"}


def test_blank_days_are_counted_again_keeping_what_they_have(tmp_path):
    """A day left blank (missed run, a channel added mid-month) is found and filled; filled cells stay."""
    d1, d2 = date(2026, 11, 18), date(2026, 11, 19)
    path = tmp_path / "vms.xlsx"
    write_sheets(path, {"NOV-26": (["November"] + [""] * 6, [["", "TLPL", "", "", "TOTAL", "", ""],
                                                        ["DATE", *["ORDER COUNT", "VMS COUNT", "%"] * 2],
                                                        [d1, 5, "", "", "", "", ""], [d2, 7, 6, "", "", "", ""]])})
    book = VmsWorkbook(path, ["TLPL"])
    assert book.blank_days(date(2026, 11, 1), d2) == [d1]
    book.write_day(d1, {"TLPL": (9, 0)}, only_blank=True)
    ws = book.wb["NOV-26"]
    assert (ws.cell(FIRST_ROW, 2).value, ws.cell(FIRST_ROW, 3).value) == (5, 0)
    assert book.blank_days(date(2026, 11, 1), d2) == []
