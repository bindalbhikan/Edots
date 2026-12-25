"""Penalties and notices: only what the portals' own files call a charge, signs included, and unknown is never 0."""
from datetime import date
from pathlib import Path

import pytest

from edots.workings.core.xlsx import write_sheets
from edots.workings.notices import money, pipeline as pl, standing as st

TODAY = date(2026, 12, 24)


def _ledger(kind, text, amount, day="03.11.2026", no="1"):
    return {"DOC_TYPE": kind, "ITEM_TEXT": text, "amount": amount, "DOC_DATE": day, "DOC_NO": no, "FISC_YEAR": "2026", "type": kind}


def test_ajio_charges_without_marketing_and_transfers():
    rows = money.ajio([_ledger("ZK", "OrderCancel Chg X'26NJ", "500.00"), _ledger("ZK", "Minimum ASP_X'26_NJ", "300.5", no="2"),
                       _ledger("ZK", "TOT Mkt Contrn_ X 26-NJ", "900", no="3"), _ledger("G4", "", "-900", no="4"),
                       _ledger("ZK", "Balance Trf from A to B", "70", no="5"), _ledger("KG", "*GST TAX HOLD", "9", no="6"),
                       _ledger("ZK", "Something new", "-40", no="7"), _ledger("ZK", "OrderCancel Chg X'26NJ", "500.00")])
    assert [(r["KIND"], r["AMOUNT"]) for r in rows] == [(money.CANCEL, 500.0), (money.ASP, 300.5), (money.OTHER, -40.0)]
    assert rows[0]["DATE"] == date(2026, 11, 3)


def _settled(path: Path, fines) -> Path:
    group = ["Payment Details"]
    return write_sheets(path, [
        ("Orders", group, [["NEFT ID", " Payment Date", "Order ID", "Order item ID", "Product  Cancellation Fee (Rs.)"],
                           ["N1", "2026-11-02", "OD1", "11", "-7.5"], ["N1", "2026-11-02", "OD2", "12", "0"], ["N1", "2026-11-03", "OD3", "13", "5"]]),
        ("Fines", group, [["NEFT ID", "Payment Date", "Settlement Value(Rs.) ", "Transaction ID", "Transaction Date"], *fines])])


def test_flipkart_takes_as_a_minus_and_gives_back_as_a_plus(tmp_path):
    path = _settled(tmp_path / "f.xlsx", [["N1", "2026-11-06", "-40", "t1", "2026-11-04"], ["N2", "2026-11-20", "15", "t2", "2026-11-17"]])
    assert [(r["KIND"], r["AMOUNT"]) for r in money.flipkart(path)] == [(money.FINE, 40.0), (money.FINE, -15.0), (money.CANCEL, 7.5), (money.CANCEL, -5.0)]
    assert [r["KIND"] for r in money.flipkart(_settled(tmp_path / "none.xlsx", []))] == [money.CANCEL, money.CANCEL]


def test_flipkart_new_layout_stops(tmp_path):
    with pytest.raises(ValueError, match="Fines"):
        money.flipkart(write_sheets(tmp_path / "f.xlsx", {"Orders": (["NEFT ID"], [])}))


def test_myntra_unexplained_is_no_penalty_and_blind_payouts_are_named(tmp_path):
    path = tmp_path / "p.csv"
    path.write_text("paymentDate,utrNumber,paymentAmount,Order_Type,NOD_Comment,Settled_Amount\n"
                    "2026-11-20,U1,10,NOD,spf_rbnr,50\n2026-11-20,U1,10,NOD,M27KAIN100001MI,-321\n2026-11-20,U1,10,NOD,FMReimb1,88\n"
                    "2026-11-20,U1,10,NOD,SplitNOD19Nov2026MI,-700\n2026-11-20,U1,10,NOD,SLA breach penalty,-90\n"
                    "2026-11-20,U1,10,Forward,,400\n2026-11-21,U2,1234,,,\n", encoding="utf-8")
    rows, note = money.myntra(path, "MAIN")
    assert [(r["KIND"], r["AMOUNT"]) for r in rows] == [(money.UNEXPLAINED, 700.0), (money.FINE, 90.0)]
    assert note == "1 payouts without their lines (₹1,234)"


def test_myntra_month_without_nod_lines_has_no_comment_column(tmp_path):
    path = tmp_path / "p.csv"           # FMCC, Sep 2026: Myntra left NOD_Comment out
    path.write_text("paymentDate,utrNumber,paymentAmount,Order_Type,Settled_Amount\n2026-09-20,U1,10,Forward,400\n", encoding="utf-8")
    assert money.myntra(path, "FMCC") == ([], "")
    path.write_text("paymentDate,utrNumber,paymentAmount,Order_Type\n2026-09-20,U1,10,Forward\n", encoding="utf-8")
    with pytest.raises(ValueError, match="Settled_Amount"):
        money.myntra(path, "FMCC")


def test_one_bad_month_does_not_stop_the_others(monkeypatch, tmp_path):
    r = pl.Run(_book(), TODAY, 4, tmp_path)
    monkeypatch.setattr(r, "saved", lambda portal, account, month: tmp_path / f"{month:%Y-%m}.csv")

    def read(path):
        if path.stem == "2026-10":
            raise KeyError("x")
        return [], ""
    r.closed_months("MYNTRA", "FMCC", read)
    assert [c["MONTH"] for c in r.book["COVERAGE"]] == ["2026-09", "2026-11"]
    assert list(r.failed) == ["MYNTRA FMCC penalties of Oct 2026"]


def test_the_quarter_is_named_in_words():
    got = st.scorecard({"data": [{"evalQuarter": "2026-10-01T00:00+05:30[Asia/Kolkata]", "totalStars": 3, "finalSellerTier": "GOLD"}]})
    assert [m for m, _, _ in got] == ["Stars, quarter from Oct 2026", "Seller tier, quarter from Oct 2026"]
    assert st.quarter_name("Returns %") == "Returns %"


def _book(**sheets):
    return {**{s: [] for s in pl.SHEETS}, **sheets}


def test_months_unread_are_missing_not_zero_and_a_month_is_replaced():
    book, fine = _book(), lambda amount, day: dict(zip(money.COLS, (day, "AJIO", "", money.FINE, amount, "r", "t")))
    pl.put_month(book, "AJIO", "", date(2026, 11, 1), [fine(5, date(2026, 11, 3)), fine(9, date(2026, 12, 3))], date(2026, 11, 30))
    pl.put_month(book, "AJIO", "", date(2026, 11, 1), [fine(6, date(2026, 11, 3)), fine(-2, date(2026, 11, 4))], date(2026, 11, 30))
    pl.put_month(book, "MYNTRA", "MAIN", date(2026, 11, 1), [], date(2026, 11, 30))
    nov, dec = pl.by_month(book, TODAY, 2)
    assert (nov["portals"]["AJIO"]["taken"], nov["portals"]["AJIO"]["back"]) == (6, 2)
    assert "without DBCC, FMCC, EXIM" in nov["portals"]["MYNTRA"]["note"] and "FLIPKART" not in nov["portals"]
    assert dec["portals"] == {}
    assert pl.wanted(book, "AJIO", "", TODAY, 3) == [date(2026, 10, 1), date(2026, 11, 1), date(2026, 12, 1)]


def test_the_workbook_comes_back_as_it_was_written(tmp_path):
    book = _book(PENALTIES=[dict(zip(money.COLS, (date(2026, 11, 3), "AJIO", "", money.CANCEL, 500.0, "1040", "x")))],
                 NOTICES=st.announcements([{"id": 7, "createdOn": 1798070400000, "misc": {"title": "A &amp; B", "content": "<p>One</p><p>Two</p>"}}], "MAIN", TODAY),
                 STANDING=[dict(zip(st.STANDING_COLS, (TODAY, "FLIPKART", "", "Seller tier", "gold", "tier")))],
                 **{"STYLE RATINGS": st.ratings([], "MAIN", {"12": {"average": 4.1, "ratings": 30}}, TODAY)},
                 COVERAGE=[dict(zip(pl.COVER_COLS, ("AJIO", "", "2026-11", date(2026, 11, 30), "")))])
    assert book["NOTICES"][0]["TITLE"] == "A & B" and book["NOTICES"][0]["TEXT"] == "One\nTwo"
    assert pl.read_book(pl.write_book(tmp_path / "b.xlsx", book)) == book
    assert pl.new_penalties(pl.read_book(tmp_path / "b.xlsx")["PENALTIES"], book["PENALTIES"]) == []


def test_a_notice_is_new_once_and_shown_once_for_all_accounts():
    one = [{"id": 1, "activationDate": "2026-12-20T00:00:00", "misc": {"title": "New policy"}}]
    old, fresh = st.merge([], st.announcements(one, "MAIN", date(2026, 12, 21)))
    assert len(fresh) == 1
    rows, fresh = st.merge(old, st.announcements(one, "MAIN", TODAY) + st.announcements(one, "DBCC", TODAY))
    assert [r["ACCOUNT"] for r in fresh] == ["DBCC"]
    (shown,) = pl.open_notices(rows, TODAY)
    assert shown["accounts"] == ["MAIN", "DBCC"] and shown["seen"] == date(2026, 12, 21)
    assert pl.open_notices([{**rows[0], "EXPIRES": date(2026, 12, 23)}], TODAY) == []


def test_tier_and_rating_falls():
    line = lambda day, m, v, better: dict(zip(st.STANDING_COLS, (day, "FLIPKART", "", m, v, better)))  # noqa: E731
    got = {s["measure"]: s for s in st.compare([line(date(2026, 12, 10), "Seller tier", "gold", "tier"), line(TODAY, "Seller tier", "silver", "tier"),
                                                line(date(2026, 12, 10), "Returns", "12", "low"), line(TODAY, "Returns", "11", "low"),
                                                line(TODAY, "New", "1", "low")], TODAY)}
    assert got["Seller tier"]["worse"] and not got["Returns"]["worse"] and got["New"]["before"] is None
    rows = st.ratings([], "MAIN", {"1": {"average": 4.2, "ratings": 40}, "2": {"average": 4, "ratings": 3}}, date(2026, 12, 10))
    rows = st.ratings(rows, "MAIN", {"1": {"average": 3.9, "ratings": 44}, "2": {"average": 1, "ratings": 4}}, TODAY)
    assert [r["STYLE ID"] for r in st.drops(rows, TODAY)] == ["1"]
    later = st.ratings(rows, "MAIN", {"1": {"average": 3.9, "ratings": 50}}, date(2027, 1, 20))
    assert next(r for r in later if r["STYLE ID"] == "1")["RATING BEFORE"] == 3.9


def test_flipkart_measures_leave_out_what_is_missing():
    got = st.flipkart_measures({"tier": "GOLD", "breaches": {"value": 0, "tier": "silver"}}, {"metrics_data": {"dbd_breach_units": 0}})
    assert got == [("Seller tier", "gold", "tier"), ("Breaches", 0, "low"), ("Breaches: tier", "silver", "tier"), ("Orders dispatched late", 0, "low")]
    with pytest.raises(ValueError):
        st.flipkart_measures({}, {})


def _portals(monkeypatch, tmp_path, ajio):
    sent, pushed = [], []

    class Myntra:
        def announcements(self): return [{"id": 1, "createdOn": 1798070400000, "misc": {"title": "Holiday list"}}]
        def style_ratings(self): return {"1": {"average": 4.2, "ratings": 40}}, 1
        def tier_overview(self): return {"data": {"order_performance": {"returns": {"pct": 20}}}}
        def scorecard(self): raise RuntimeError("param missing")

    class Flipkart:
        def seller_tier(self): return {"tier": "gold"}
        def tier_metrics(self): return {}

    class Srm:
        def statement(self, *_): return ajio()

    class Folder:
        def download(self, name, dest):
            f = tmp_path / name
            return Path(dest).write_bytes(f.read_bytes()) and Path(dest) if f.exists() else None
        def put(self, src, mime): (tmp_path / src.name).write_bytes(src.read_bytes())

    def payments(portal, start, end, path):
        path.write_text("paymentDate,utrNumber,paymentAmount\n", encoding="utf-8")
        return {"payouts": 0}
    monkeypatch.setattr(pl.clients, "myntra", lambda a: Myntra())
    monkeypatch.setattr(pl.clients, "myntra_done", lambda *a: True)
    monkeypatch.setattr(pl.clients, "flipkart", Flipkart)
    monkeypatch.setattr(pl.clients, "srm", Srm)
    monkeypatch.setattr(pl, "agent_folder", lambda *a, **k: Folder())
    monkeypatch.setattr(pl, "output_dir", lambda bot: tmp_path / "..")
    monkeypatch.setattr(pl.portal_reports, "month_folder", lambda *a: None)
    monkeypatch.setattr("edots.workings.myntra_spf.payments.account_payments", payments)
    monkeypatch.setattr(pl.telegram, "send", sent.append)
    monkeypatch.setattr(pl.dashboard, "publish", lambda key, data: pushed.append((key, data)))
    return sent, pushed


def _run(day):
    import argparse
    return pl.run(argparse.Namespace(today=day, no_upload=False, no_telegram=False))


def test_two_runs_then_a_failed_source_keeps_what_was_known(monkeypatch, tmp_path):
    lines = [_ledger("ZK", "OrderCancel Chg", "500", "03.12.2026")]
    drive = tmp_path / "drive"
    drive.mkdir()
    sent, pushed = _portals(monkeypatch, drive, lambda: lines)
    assert _run("2026-12-24") == 0
    assert "New deductions" not in sent[0] and pushed[0][0] == "notices"          # the first run lists nothing as new
    assert pushed[0][1]["months"][-1]["portals"]["AJIO"]["taken"] == 500
    lines.append(_ledger("ZK", "OrderCancel Chg", "250", "25.12.2026", "9"))
    assert _run("2026-12-25") == 0
    assert "₹250.00 (1)" in sent[1] and "Holiday list" not in sent[1]
    monkeypatch.setattr(pl.clients, "srm", lambda: (_ for _ in ()).throw(RuntimeError("SRM is down")))
    assert _run("2026-12-26") == 1
    assert "SRM is down" in sent[2] and pushed[2][1]["months"][-1]["portals"]["AJIO"]["taken"] == 750
    assert str(pushed[2][1]["months"][-1]["portals"]["AJIO"]["through"]) == "2026-12-25"
