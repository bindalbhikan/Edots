"""SJIT / FBM rows leave the PPMP master for the bot's data file; the POD sheet is known without 'Source File'."""
from edots.workings.myntra_spf import engine as e


def test_pod_sheet_of_agent_work_is_known():
    assert e.detect_kind(["Tracking ID", "DATE", "TYPE"]) == "POD"


def test_not_worked_rows():
    assert e.not_worked_row({"model": "sjit"}) and e.not_worked_row({"model": "FBM"})
    assert not e.not_worked_row({"model": "PPMP"})
