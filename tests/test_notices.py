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
                       _ledger("ZK", "Something new", "-40", no="7"), _ledger("ZK", "OrderCancel Chg X'26NJ", "500.00"),
                       _ledger("ZK", "SPF Claim_X'26-Y'26", "-350", no="8")])        # claims AJIO paid as one sum: no penalty given back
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
                                                line(date(2026, 12, 10), "Breaches: tier", "null", "tier"), line(TODAY, "Breaches: tier", None, "tier"),
                                                line(date(2026, 12, 10), "Fines", "0", "low"), line(TODAY, "Fines", 0, "low"),
                                                line(TODAY, "New", "1", "low")], TODAY)}
    assert got["Seller tier"]["worse"] and not got["Returns"]["worse"] and got["New"]["before"] is None
    assert "Breaches: tier" not in got and got["Fines"]["value"] == 0                 # the word "null" is no tier, 0 is a value
    rows = st.ratings([], "MAIN", {"1": {"average": 4.2, "ratings": 40}, "2": {"average": 4, "ratings": 3}}, date(2026, 12, 10))
    rows = st.ratings(rows, "MAIN", {"1": {"average": 3.9, "ratings": 44}, "2": {"average": 1, "ratings": 4}}, TODAY)
    assert [r["STYLE ID"] for r in st.drops(rows, TODAY)] == ["1"]
    later = st.ratings(rows, "MAIN", {"1": {"average": 3.9, "ratings": 50}}, date(2027, 1, 20))
    assert next(r for r in later if r["STYLE ID"] == "1")["RATING BEFORE"] == 3.9


def test_flipkart_measures_leave_out_what_is_missing():
    got = st.flipkart_measures({"tier": "GOLD", "breaches": {"value": 0, "tier": "silver"}}, {"metrics_data": {"dbd_breach_units": 0}})
    assert got == [("Seller tier", "gold", "tier"), ("Breaches", 0, "low"), ("Breaches: tier", "silver", "tier"), ("Orders dispatched late", 0, "low")]
    assert not [m for m, v, _ in st.flipkart_measures({"tier": "GOLD", "returns": {"value": 3, "tier": "null"}}, {}) if m == "Returns: tier" and v is not None]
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
        def notifications(self): return [{"notificationDetailId": 5, "startDate": 1798070400000, "priority": 0,
                                          "requestJson": {"title": "Pickup slots", "notificationFragment": "New <b>slots</b>"}},
                                         {"notificationDetailId": 6, "startDate": 1798070400000, "requestJson": {"title": "Orders is generated"}}]
        def fines(self, start, end): return []

    class Ajio:
        def announcements(self): return [{"id": "s1", "subject": "Label size", "fromDate": "2026-12-20T10:00:00", "shortDesc": "<p>New size</p>"}]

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
    monkeypatch.setattr(pl.clients, "ajio", Ajio)
    monkeypatch.setattr(pl.money, "flipkart_open", lambda live, known, start: [])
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
    assert {(x["portal"], x["title"], x["priority"], x["new"]) for x in pushed[0][1]["notices"]} >= {
        ("FLIPKART", "Pickup slots", "HIGH", True), ("AJIO", "Label size", "", False)}
    assert "Orders is generated" not in str(pushed[0][1])
    assert "New deductions" not in sent[0] and pushed[0][0] == "notices"          # the first run lists nothing as new
    assert pushed[0][1]["months"][-1]["portals"]["AJIO"]["taken"] == 500
    lines.append(_ledger("ZK", "OrderCancel Chg", "250", "25.12.2026", "9"))
    assert _run("2026-12-25") == 0
    assert "₹250.00 (1)" in sent[1] and "Holiday list" not in sent[1]
    monkeypatch.setattr(pl.clients, "srm", lambda: (_ for _ in ()).throw(RuntimeError("SRM is down")))
    assert _run("2026-12-26") == 1
    assert "SRM is down" in sent[2] and pushed[2][1]["months"][-1]["portals"]["AJIO"]["taken"] == 750
    assert str(pushed[2][1]["months"][-1]["portals"]["AJIO"]["through"]) == "2026-12-25"


def _fine(no, day, amount):
    return {"transactionId": no, "transactionDate": day, "penalty": amount}


def test_flipkart_open_fines_only_when_the_list_agrees_with_the_payment_reports():
    row = lambda no, day, amount, of: dict(zip(money.COLS, (day, "FLIPKART", "", money.FINE, amount, no, f"Fine of {of}")))  # noqa: E731
    known = [row("t1", date(2026, 11, 20), 40.0, "2026-11-17"), row("t3", date(2026, 11, 27), -40.0, "2026-11-19"), row("t0", date(2026, 9, 4), 9.0, "2026-09-01")]
    start, back = date(2026, 10, 1), [_fine("t3", "2026-11-19", -40)]
    (one,) = money.flipkart_open([*back, _fine("t1", "2026-11-17", 40), _fine("t2", "2026-12-09", 25)], known, start)
    assert (one["REFERENCE"], one["AMOUNT"], one["DATE"]) == ("t2", 25.0, date(2026, 12, 9)) and money.OPEN in one["TEXT"]
    assert money.flipkart_open([*back, _fine("t1", "2026-11-17", 40), _fine("t2", "2026-12-09", 25)], [*known, one], start) == [one]
    for live in ([*back, _fine("t2", "2026-12-09", 25)], [*back, _fine("t1", "2026-11-17", 41)], [_fine("t1", "2026-11-17", 40), _fine("t3", "2026-11-19", 40)]):
        with pytest.raises(ValueError, match="does not agree"):
            money.flipkart_open(live, known, start)
    with pytest.raises(ValueError, match="no settled fine"):
        money.flipkart_open([_fine("t2", "2026-12-09", 25)], [], start)
    settled = row("t2", date(2027, 1, 5), 25.0, "2026-12-09")
    assert pl.new_penalties([one], [settled]) == []


def test_flipkart_this_month_and_what_an_older_report_did_not_hold(monkeypatch, tmp_path):
    book = _book(COVERAGE=[dict(zip(pl.COVER_COLS, ("FLIPKART", "", "2026-11", date(2026, 11, 30), "")))])
    r = pl.Run(book, TODAY, 6, tmp_path)
    rows = [money._row(day, "FLIPKART", "", money.FINE, 10.0, no, f"x, {money.OPEN}") for no, day in (("a", date(2026, 11, 29)), ("b", date(2026, 12, 9)))]
    fk = type("Fk", (), {"seller_tier": lambda s: {"tier": "gold"}, "tier_metrics": lambda s: {}, "notifications": lambda s: [], "fines": lambda s, a, b: []})
    monkeypatch.setattr(pl.clients, "flipkart", fk)
    monkeypatch.setattr(pl.money, "flipkart_open", lambda *a: rows)
    r.flipkart_portal()
    assert not r.failed and [x["REFERENCE"] for x in r.book["PENALTIES"]] == ["b"]
    assert {c["MONTH"]: c["NOTE"] for c in r.book["COVERAGE"]} == {"2026-11": "", "2026-12": pl.OPEN_NOTE}
    assert r.notes == ["Flipkart: 1 fines of earlier months, ₹10.00, are not settled yet"]


def test_a_portal_read_for_the_first_time_has_nothing_new():
    r = pl.Run(_book(), TODAY, 6, None)
    note = lambda no: {"id": no, "subject": f"S{no}", "fromDate": "2026-12-01"}  # noqa: E731
    r.announced("AJIO", "", st.ajio_announcements([note(1)], TODAY))
    assert r.new_notices == [] and r.book["NOTICES"][0]["FIRST SEEN"] == date(2026, 12, 1)
    r.announced("AJIO", "", st.ajio_announcements([note(1), note(2)], TODAY))
    assert [x["ID"] for x in r.new_notices] == ["2"]
    with pytest.raises(ValueError, match="readable date"):
        st.ajio_announcements([{**note(3), "fromDate": "soon"}], TODAY)


def _answers(client, bodies):
    asked = []

    class R:
        status_code, text = 200, ""
        def __init__(self, body): self.body = body
        def json(self): return self.body
    import json as _json

    def get(*a, params=None, **kw):
        asked.append((a[-1], params))
        r = R(bodies[len(asked) - 1])
        r.content = _json.dumps(r.body).encode()
        return r
    return asked, get


def test_the_portal_calls_only_read(monkeypatch):
    from edots.workings.core.shapes import PortalChanged
    from edots.workings.portals import ajio, flipkart
    monkeypatch.setattr("edots.core.http.json_of", lambda r: r.json())
    a = ajio.AjioClient("u", "p")
    asked, get = _answers(a, [{"result": {"sellers": [{"additionalInfo": {"tenant": "AJIO"}, "defaultMargins": [{"category": ["A", "B"]}, {"category": ["B"]}],
                                                       "vendorBusinessDetails": [{"businessModel": ["B2B", "B2C"]}]}]}},
                              {"result": [{"id": 1, "subject": "S", "fromDate": "2026-12-01"}]}])
    monkeypatch.setattr(a, "_req", lambda method, path, **kw: get(method, path, params=kw["params"]))
    assert [x["id"] for x in a.announcements()] == [1] and (asked[1][1]["category"], asked[1][1]["user"]) == ("A,B", "B2B_AND_B2C")
    f = flipkart.FlipkartClient("u", "p")
    card = lambda no: {"notificationDetailId": no, "startDate": 1, "requestJson": {"title": "T"}}  # noqa: E731
    asked, get = _answers(f, [{"notifications": [card(1)], "searchMetadataAfter": "x"}, {"notifications": [card(2)]},
                              {"penalties": [_fine("t", "2026-12-01", "4.5")]}, {"penalties": []}, {"notifications": [{"id": 3}]}])
    monkeypatch.setattr(f.s, "get", get)
    assert [x["notificationDetailId"] for x in f.notifications()] == [1, 2] and ("after", "x") in asked[1][1]
    assert [x["kind"] for x in f.fines(date(2026, 12, 1), TODAY)] == ["DBD_BREACH"]
    with pytest.raises(PortalChanged, match="notificationDetailId"):
        f.notifications()
