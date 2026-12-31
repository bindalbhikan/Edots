"""AJIO's delay penalty: a piece not picked up by the end of its ship date, with whose fault it was."""
from datetime import date, datetime

import polars as pl

from edots.workings.ajio_tat import penalty as N
from edots.workings.ajio_tat import tat_engine as T
from edots.workings.core.xlsx import write_sheets

TODAY = date(2026, 12, 18)


def _t(day, hour=0, minute=0):
    return datetime(2026, 12, day, hour, minute)


def _master(rows):
    base = dict.fromkeys(T.DATA_COLS)
    df = pl.DataFrame([{**base, "Courier": "BLUEDART", "RTS Exact": True, "OMS Item Status": "Ready", **r} for r in rows], schema=T.SCHEMA)
    return T.apply_status(df.with_columns(T.dispatch_deadlines(df)), datetime(2026, 12, 18, 18))


def _report(rows):
    return pl.DataFrame([{"FWD Seller Order NO": k, "Brand": "LEIA", "Order Qty": str(q), "Cancelled Qty": "0", "Status": s,
                          "Cust Order Date": "Tue Dec 15 08:00:00 IST 2026"} for k, q, s in rows])


def _all():
    ready = {"RTS Time": _t(15, 9), "Processed Time": _t(15, 9), "Order Time": _t(15, 8)}
    m = _master([{"Order ID": "1", "Invoice No": "1", **ready, "Pickup Time": _t(15, 23)},          # after 12:00, still the ship date
                 {"Order ID": "2", "Invoice No": "2", **ready, "Pickup Time": _t(16, 1), "Pickup Ticket": "77"},
                 {"Order ID": "3", "Invoice No": "3", **ready, "RTS Time": _t(16, 9), "Pickup Time": _t(16, 15)},
                 {"Order ID": "4", "Invoice No": "4", **ready, "RTS Time": _t(15, 14)},             # still waiting
                 {"Order ID": "5", "Invoice No": "5", **ready, "OMS Item Status": "Delivered"},      # picked, time not known
                 {"Order ID": "7", "Invoice No": "7", **ready, "Order Time": _t(18, 8), "RTS Time": _t(18, 9)}])
    r = _report([("1", 1, "Shipped"), ("2", 2, "Shipped"), ("3", 1, "Shipped"), ("4", 1, "PO created"), ("5", 1, "Delivered"),
                 ("6", 1, "Shipped"), ("7", 3, "PO created"), ("2", 1, "Cancelled")])
    return m, r


def test_a_piece_is_late_only_after_the_end_of_its_ship_date():
    m, r = _all()
    x, missing = N.pieces(r, m, TODAY)
    assert missing == 1                                    # order 6 is not in the master: named, not guessed
    d = N.day_rows(x, TODAY).row(0, named=True)
    assert (d["PIECES"], d["PICKED ON TIME"], d["BREACHED"], d["PENALTY RS"], d["DISPUTE RS"]) == (6, 1, 4, 150, 450)
    assert (d[N.OURS], d[N.AFTER], d[N.COURIER], d["BREACHED WITH TICKET"], d["PICKUP TIME NOT KNOWN"]) == (1, 1, 2, 2, 1)
    o = {r["ORDER ID"]: r for r in N.order_rows(x).iter_rows(named=True)}
    assert set(o) == {"2", "3", "4"} and o["2"]["PICKUP TICKET"] == "77" and o["4"]["DAYS LATE"] == 3
    assert {k: (v["PENALTY RS"], v["DISPUTE RS"]) for k, v in o.items()} == {"2": (0, 300), "3": (150, 0), "4": (0, 150)}    # courier late: no penalty


class Folder:
    def __init__(self, path=None):
        self.path, self.put_path = path, None

    def download(self, name, to):
        return self.path

    def put(self, path, mime):
        self.put_path = path


def test_todays_waiting_pieces_are_said_and_older_days_stay(tmp_path):
    m, r = _all()
    f = Folder()
    text = N.update(r, m, date(2026, 11, 20), f, datetime(2026, 12, 18, 18))
    assert "waiting for the courier: 3 pieces" in text and "Penalty ₹150</b> · packed late by us 1" in text and "charges it: ₹450" in text and "6 pieces · 4 late" in text and "1 AJIO order lines" in text
    # a later run whose report starts after those days keeps them
    g = Folder(f.put_path)
    N.update(r, m, date(2026, 12, 17), g, datetime(2026, 12, 20, 18))
    days = pl.read_excel(g.put_path, sheet_name="DAYS")
    assert days["PSD"].to_list() == [date(2026, 12, 15)] and pl.read_excel(g.put_path, sheet_name="ORDERS").height == 3


def test_a_workbook_with_changed_headings_is_not_overwritten(tmp_path):
    import pytest
    m, r = _all()
    f = Folder(write_sheets(tmp_path / "old.xlsx", [("DAYS", ["PSD"], [[date(2026, 12, 15)]]), ("ORDERS", ["PSD"], [])]))
    with pytest.raises(RuntimeError, match="no column"):
        N.update(r, m, date(2026, 11, 20), f, datetime(2026, 12, 18, 18))
    assert f.put_path is None
