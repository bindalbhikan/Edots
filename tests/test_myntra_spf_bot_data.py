"""The bot's TICKETS / INPUT LOG live in MYNTRA SPF BOT DATA.xlsx, not in the master (owner, 9 Dec 2026)."""
from datetime import date, datetime

import xlsxwriter

from edots.workings.myntra_spf import engine, pipeline, tickets


def _book(path, sheet, rows):
    wb = xlsxwriter.Workbook(str(path))
    ws = wb.add_worksheet(sheet)
    for r, row in enumerate(rows):
        ws.write_row(r, 0, row)
    wb.close()


def test_tickets_read_from_the_data_file_else_the_master(tmp_path, monkeypatch):
    master, data = tmp_path / "MYNTRA SPF MASTER.xlsx", tmp_path / engine.DATA_NAME
    _book(master, "TICKETS", [["TICKET ID", "STATUS"], [1, "OLD"]])
    monkeypatch.setattr(engine, "MASTER", str(master))
    monkeypatch.setattr(engine, "DATA", str(data))
    # before the first run with the data file: the master's sheet
    assert tickets.read_details(master)["1"]["STATUS"] == "OLD"
    assert engine.read_old_tickets()[0]["STATUS"] == "OLD"
    _book(data, "TICKETS", [["TICKET ID", "STATUS"], [2, "NEW"]])
    assert list(tickets.read_details(master)) == ["2"]
    assert engine.read_old_tickets()[0]["STATUS"] == "NEW"
    assert engine.read_input_log() == []


def test_an_account_without_a_row_in_the_master_is_left_out_not_shown_as_zero(tmp_path):
    wb = xlsxwriter.Workbook(str(tmp_path / "m.xlsx"), {"default_date_format": "yyyy-mm-dd"})
    ws = wb.add_worksheet("MAIN")
    ws.write_row(0, 0, ["order_line_id", "return_created_date", "ORDER AMOUNT"])
    ws.write(1, 0, 1)
    ws.write_datetime(1, 1, datetime(2026, 12, 1))
    ws.write(1, 2, 500)
    wb.add_worksheet("FMCC").write_row(0, 0, ["order_line_id"])
    wb.close()
    got = pipeline.master_stats(tmp_path / "m.xlsx", date(2026, 12, 25))
    assert list(got) == ["MAIN"] and got["MAIN"]["rows"] == 1      # EXIM is on no sheet, FMCC's sheet has no row


def test_a_claim_not_due_yet_is_not_one_to_raise_now():
    """29 Dec 2026: 34 returns stood on the dashboard as "can be claimed now" though the bot had raised every claim that was due."""
    today = date(2026, 12, 29)
    back = lambda days: ({"order_line_id": 1, "deliver_to_seller_date": datetime(2026, 12, 29 - days)}, days)  # noqa: E731
    way = lambda day, age: ({"order_line_id": 2, "return_created_date": day}, age)  # noqa: E731
    say = lambda row: pipeline.claim_to_show(*row, today)  # noqa: E731
    assert [say(back(d)) for d in (0, 3, 4, 7, 8)] == ["WAITING", "WAITING", "ELIGIBLE", "ELIGIBLE", "EXPIRED"]
    assert [say(way(datetime(2026, 10, 31), 59)), say(way(datetime(2026, 10, 28), 62)), say(way(datetime(2026, 10, 27), 63))] == ["UPCOMING CLAIM", "WAITING", "ELIGIBLE"]
    assert say(({**back(5)[0], "TICKET ID": 11}, 5)) == "CLAIM DONE"
    assert pipeline.claim_status(*back(1)) == "ELIGIBLE"      # the master's own column stays the owner's
