"""agent_tools.daily_returns (the chat's "kal ka return") and the OTP bot's way of adding rows."""
from datetime import datetime

from edots.workings import agent_tools
from edots.workings.myntra_otp import pipeline as otp
from edots.workings.sale import returns

ROWS = [["DATE", "PORTAL", "COUNT", "OTP", "STATUS", "Name"],
        ["22-12-2026", "Ajio_Shadowfax", "35", "1", "RETURN", "A"], ["22-12-2026", "Ajio_Delivery", "21", "2", "RETURN", "A"],
        ["22-12-2026", "Myntra_Main_TLPL_FL", "37", "3", "RETURN", "A"], ["22-12-2026", "Myntra_Main_TLPL_FL", "68", "4", "PICKUP", "A"],
        ["22-12-2026", "Myntra_Exim_EK", "4", "5", "RETURN", "A"], ["23-12-2026", "Flipkart_EK", "", "6", "RETURN", "A"],
        ["23-12-2026", "Flipkart", "1", "7", "RETURN", "A"], ["23-12-2026", "Shopsy_X", "2", "8", "RETURN", "A"]]


def test_a_days_returns_by_portal_and_courier(monkeypatch):
    monkeypatch.setattr(returns, "otp_rows", lambda: ROWS)
    text = agent_tools.daily_returns("2026-12-22")
    assert "AJIO B2C: 56 (Ajio_Shadowfax 35, Ajio_Delivery 21)" in text
    assert "MYNTRA: 37 (" in text and "MYNTRA EXIM: 4 (" in text and "Total: 97" in text      # a pickup never counts


def test_a_missing_count_or_day_is_named_never_zero(monkeypatch):
    monkeypatch.setattr(returns, "otp_rows", lambda: ROWS)
    text = agent_tools.daily_returns("2026-12-23")
    assert "FLIPKART:" not in text and "23 Dec FLIPKART" in text and "not complete" in text and "Shopsy_X" in text
    assert "No return row with a count" in agent_tools.daily_returns("2026-12-24")
    assert "24 Dec" in agent_tools.daily_returns("2026-12-22 to 2026-12-24")


def test_an_unread_sheet_is_not_known(monkeypatch):
    def fail():
        raise RuntimeError("503")
    monkeypatch.setattr(returns, "otp_rows", fail)
    assert "not known" in agent_tools.daily_returns("2026-12-22")


def test_new_codes_are_inserted_never_written_over_rows(monkeypatch):
    calls = []

    class Sheet:
        def get_all_values(self):
            return ROWS

        def append_rows(self, rows, **kw):
            calls.append((rows, kw))
    monkeypatch.setattr(otp, "otp_sheet", Sheet)
    otp.write_sheet([("TLPL", "Return", {"MYE": "123456"})], datetime(2026, 12, 24, 11, 0))
    assert len(calls[0][0]) == 1 and calls[0][1]["insert_data_option"] == "INSERT_ROWS"
