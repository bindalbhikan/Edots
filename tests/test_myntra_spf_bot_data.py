"""The bot's TICKETS / INPUT LOG live in MYNTRA SPF BOT DATA.xlsx, not in the master (owner, 9 Dec 2026)."""
import xlsxwriter

from edots.workings.myntra_spf import engine, tickets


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
