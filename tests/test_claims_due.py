"""Claims to raise in time (workings/claims_due) and the claim window of the payment reconciliation. Made-up orders."""
from datetime import date, datetime

import polars as pl
import pytest

from edots.workings.claims_due import pipeline, sources
from edots.workings.core.xlsx import write_sheets
from edots.workings.payment_recon import dash, recon, report

TODAY = date(2026, 12, 24)
NONE = {"FWD SETTLED AMT": None, "FWD PAYMENT DATE": None, "NET SETTLEMENT": None, "COMMISSION": None, "FWD LOGISTICS": None,
        "TCS + TDS": None}


def at(day: int, month: int = 12) -> datetime:
    return datetime(2026, month, day)


def myntra(rows) -> pl.DataFrame:
    base = {"ACCOUNT": "MAIN", "ORDER DATE": at(1), "ORDER MONTH": at(1), "STORE ORDER ID": "", "ORDER LINE ID": "", "SELLER SKU CODE": "S",
            "QTY": 1, "SALE PRICE (FINAL AMOUNT)": 1000.0, "PORTAL ORDER STATUS": "C", "FINAL STATUS": "Delivered",
            "DELIVERED DATE": at(5), "RETURN CREATED DATE": None, "RTO DATE": None, "FWD SETTLED AMT": 800.0, "FWD PAYMENT DATE": at(20),
            "COMMISSION": -150.0, "FWD LOGISTICS": -40.0, "TCS + TDS": -10.0, "REVERSE SETTLED AMT": None, "REVERSE PAYMENT DATE": None,
            "RETURN LOGISTICS FEE": None, "SPF / NOD AMT": None, "NET SETTLEMENT": 800.0, "PAYMENT STATUS": "Settled"}
    return pl.DataFrame([{**base, "ORDER LINE ID": r["STORE ORDER ID"], **r} for r in rows], infer_schema_length=None)


def paid(day: int, n: int, **more) -> list[dict]:
    return [{"STORE ORDER ID": f"ok-{day}-{i}-{more.get('ACCOUNT', '')}", "DELIVERED DATE": at(day), **more} for i in range(n)]


def by_order(rec: recon.Recon) -> dict:
    return {r["ORDER ID"]: (r["PROBLEM"], r["CLAIM WINDOW"], r["LAST DATE"], r["LAST DATE FROM"]) for r in rec.problems.iter_rows(named=True)}


def test_a_short_paid_order_is_claimed_within_7_days_of_its_settlement_long_before_30_days_from_the_order():
    raw = myntra(paid(5, 6) + [
        {"STORE ORDER ID": "short", "NET SETTLEMENT": 700.0, "FWD SETTLED AMT": 700.0},
        {"STORE ORDER ID": "edge", "NET SETTLEMENT": 700.0, "FWD SETTLED AMT": 700.0, "FWD PAYMENT DATE": at(17)},
        {"STORE ORDER ID": "late", "NET SETTLEMENT": 700.0, "FWD SETTLED AMT": 700.0, "FWD PAYMENT DATE": at(16)}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert by_order(rec) == {"short": ("Short paid", "Open", date(2026, 12, 27), recon.OWN_DAY),
                             "edge": ("Short paid", "Open", TODAY, recon.OWN_DAY),               # the last day itself still counts
                             "late": ("Short paid", "Over", date(2026, 12, 23), recon.OWN_DAY)}
    assert rec.claims["ORDER ID"].to_list() == ["short", "edge"] and rec.too_late["ORDER ID"].to_list() == ["late"]
    # 29 Dec 2026: the problem list told "Raise payment ticket" on 730 lines nobody can claim any more
    told = recon.problem_list(rec).select("ORDER ID", "WHAT TO DO").rows()
    assert sorted(told) == [("edge", "Raise payment ticket"), ("late", recon.LATE), ("short", "Raise payment ticket")]
    assert recon.claim_list(rec, rec.too_late)["WHAT TO DO"].to_list() == [recon.LATE]
    shown = {(k["name"], k["todo"]): k["count"] for k in dash.summary(rec, TODAY)["problems"]}
    assert shown == {("Short paid", "Raise payment ticket"): 2, ("Short paid", recon.LATE): 1}
    total = recon.summary(rec).tail(1)
    assert total["TO CLAIM"].item() == 200.0 and total["TOO LATE TO CLAIM"].item() == 100.0
    # judged early only for a claim: the good lines are still not due
    assert total["NOT DUE YET"].item() == 6


def test_an_order_never_paid_counts_from_the_payout_of_the_other_orders_of_its_delivery_day():
    raw = myntra(paid(5, 9, **{"FWD PAYMENT DATE": at(20)}) + paid(9, 9, **{"FWD PAYMENT DATE": at(23)}) + [
        {"STORE ORDER ID": "missed", **NONE},
        {"STORE ORDER ID": "next", "DELIVERED DATE": at(9), **NONE},             # its day was paid on the latest payment day: may still come
        {"STORE ORDER ID": "waiting", "DELIVERED DATE": at(15), **NONE}])        # no payout of that day yet
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert by_order(rec) == {"missed": ("Not paid", "Open", date(2026, 12, 27), recon.PEERS_DAY)}
    assert rec.claims["CLAIM AMOUNT"].item() == 800.0


def test_an_order_with_no_delivery_date_counts_from_its_order_date_and_the_longest_usual_time():
    lost = {"DELIVERED DATE": None, **NONE}
    raw = myntra(paid(5, 25, **{"FWD PAYMENT DATE": at(20)}) + [                    # 19 days from the order
        {"STORE ORDER ID": "old", "ORDER DATE": at(1, 9), "ORDER MONTH": at(1, 9), **lost},
        {"STORE ORDER ID": "new", "ORDER DATE": at(1), **lost}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    # the old one is over, the recent one is not a claim yet: a guessed day never makes a claim
    assert by_order(rec) == {"old": ("Not paid", "Over", date(2026, 9, 27), recon.ORDER_DAY)}
    assert rec.claims.height == 0 and rec.too_late["ORDER ID"].to_list() == ["old"]


def test_a_day_with_few_deliveries_takes_the_accounts_usual_days_and_no_history_means_not_known():
    history = paid(1, 25, **{"FWD PAYMENT DATE": at(16)})                         # 15 days
    lone = {"STORE ORDER ID": "lone", "DELIVERED DATE": at(4), **NONE}
    raw = myntra(history + paid(8, 5, **{"FWD PAYMENT DATE": at(23)}) + [lone])
    assert by_order(recon.reconcile("MYNTRA", raw, TODAY)) == {"lone": ("Not paid", "Open", date(2026, 12, 26), recon.PEERS_DAY)}
    # an old order of an account that tells nothing: still listed, its last date not known, never called too late
    old = {"STORE ORDER ID": "old", "ORDER DATE": at(1, 9), "ORDER MONTH": at(1, 9), "DELIVERED DATE": at(5, 9), "ACCOUNT": "FMCC", **NONE}
    rec = recon.reconcile("MYNTRA", myntra(paid(5, 6) + [old]), TODAY)
    assert by_order(rec) == {"old": ("Not paid", "Not known", None, None)} and rec.claims.height == 1
    shown = dash.summary(rec, TODAY)
    assert shown["window"] == 7 and shown["undated"]["count"] == 1 and shown["late"] == {"count": 0, "valued": 0, "amount": 0.0}


def test_a_return_taken_back_before_its_sale_is_paid_is_not_charged_too_much_yet():
    back = {"STORE ORDER ID": "back", "FINAL STATUS": "Customer Return", "RETURN CREATED DATE": at(12), "REVERSE SETTLED AMT": -900.0,
            "REVERSE PAYMENT DATE": at(22), "RETURN LOGISTICS FEE": -60.0}
    first = {**back, **NONE, "NET SETTLEMENT": -900.0}
    assert by_order(recon.reconcile("MYNTRA", myntra(paid(5, 6) + [first]), TODAY)) == {}
    over = {**back, "NET SETTLEMENT": -100.0 - 300.0}
    assert by_order(recon.reconcile("MYNTRA", myntra(paid(5, 6) + [over]), TODAY)) == {
        "back": ("Charged more than return fee", "Open", date(2026, 12, 29), recon.OWN_DAY)}


def test_flipkart_money_taken_back_before_its_sale_is_paid_is_not_charged_too_much_yet():
    base = {"ORDER DATE": at(10), "ORDER MONTH": at(1), "QTY": 1, "SKU": "S", "SALE VALUE": 440.0, "SETTLED SALE": 440.0, "DELIVERED DATE": at(14),
            "RETURN DATE": at(16), "PAYMENT DATE": at(21), "MARKETPLACE FEE": -50.0, "REVERSE SHIPPING FEE": 0.0, "REFUND": -400.0,
            "TCS": 0.0, "TDS": 0.0, "NET SETTLEMENT": -360.0, "PAYMENT STATUS": "Settled"}
    raw = lambda **more: pl.DataFrame([{**base, "ORDER ID": s, "ORDER ITEM ID": s, "FINAL STATUS": s, **more}   # noqa: E731
                                       for s in ("Customer Return", "RTO")], infer_schema_length=None)
    assert by_order(recon.reconcile("FLIPKART", raw(**{"SETTLED SALE": None}), TODAY)) == {}      # its sale value known from the tax report
    assert by_order(recon.reconcile("FLIPKART", raw(), TODAY)) == {
        "Customer Return": ("Charged more than return fee", "Open", date(2026, 12, 28), recon.OWN_DAY),
        "RTO": ("Charged more than RTO fee", "Open", date(2026, 12, 28), recon.OWN_DAY)}
    # an RTO charge with no money taken back needs no sale payment
    fee = raw(**{"SETTLED SALE": None, "REFUND": 0.0, "NET SETTLEMENT": -200.0})
    assert list(by_order(recon.reconcile("FLIPKART", fee, TODAY))) == ["RTO"]


def test_ajio_has_no_window():
    raw = pl.DataFrame([{"ORDER DATE": at(5, 9), "ORDER MONTH": at(1, 9), "CUST ORDER NO": "A", "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 600.0,
                         "INVOICE VALUE": 500.0, "INVOICE PAID": 400.0, "CREDIT NOTE DEBIT": None, "PAYMENT DATE": at(20), "OMS STATUS": "",
                         "FINAL STATUS": "Delivered", "PAYMENT STATUS": "Settled"}])
    rec = recon.reconcile("AJIO", raw, TODAY)
    assert rec.claims.height == 1 and rec.too_late.height == 0 and "LAST DATE" not in recon.claim_list(rec).columns
    assert dash.summary(rec, TODAY)["window"] is None


def test_the_claim_file_keeps_what_is_too_late_on_a_sheet_of_its_own(tmp_path):
    from python_calamine import CalamineWorkbook
    raw = myntra(paid(5, 6) + [{"STORE ORDER ID": "short", "NET SETTLEMENT": 700.0}, {"STORE ORDER ID": "late", "NET SETTLEMENT": 700.0,
                                                                                     "FWD PAYMENT DATE": at(10)}])
    book = CalamineWorkbook.from_path(str(report.write_claims(recon.reconcile("MYNTRA", raw, TODAY), tmp_path / "c.xlsx")))
    rows = {s: book.get_sheet_by_name(s).to_python() for s in book.sheet_names}
    assert list(rows) == ["CLAIM", "TOO LATE"] and [r[1] for r in rows["CLAIM"][1:]] == ["short"] and [r[1] for r in rows["TOO LATE"][1:]] == ["late"]


# ------------------------------------------------------------------ the daily list
def claims(today: date = TODAY) -> pl.DataFrame:
    raw = myntra(paid(5, 6) + [
        {"STORE ORDER ID": "a", "NET SETTLEMENT": 700.0},
        {"STORE ORDER ID": "b", "NET SETTLEMENT": 500.0, "ACCOUNT": "DBCC", "FWD PAYMENT DATE": at(18)}])
    return pipeline.open_claims("MYNTRA", raw, today)[0]


def test_first_listed_is_kept_and_an_account_not_read_keeps_its_orders_until_their_last_date(tmp_path):
    first = pipeline.merge("MYNTRA", claims(), None, {}, TODAY)
    assert first["ORDER ID"].to_list() == ["b", "a"]                                # the nearest last date first
    path = write_sheets(tmp_path / "x.xlsx", [("MYNTRA", first.columns, first.rows()), ("FLIPKART", first.columns, [])])
    before = pipeline.previous(path)
    assert before["MYNTRA"].equals(first) and before["FLIPKART"].height == 0
    tomorrow = date(2026, 12, 25)
    now = claims(tomorrow)
    assert pipeline.merge("MYNTRA", now, before["MYNTRA"], {}, tomorrow)["FIRST LISTED"].to_list() == [TODAY, TODAY]
    only_main = now.filter(pl.col("ACCOUNT") == "MAIN")
    assert pipeline.merge("MYNTRA", only_main, before["MYNTRA"], {}, tomorrow)["ORDER ID"].to_list() == ["a"]
    failed = {"MYNTRA DBCC": "x"}
    assert pipeline.merge("MYNTRA", only_main, before["MYNTRA"], failed, tomorrow)["ORDER ID"].to_list() == ["b", "a"]
    assert pipeline.merge("MYNTRA", None, before["MYNTRA"], {"MYNTRA": "x"}, tomorrow)["ORDER ID"].to_list() == ["b", "a"]
    assert pipeline.merge("MYNTRA", None, before["MYNTRA"], {"MYNTRA": "x"}, date(2026, 12, 26))["ORDER ID"].to_list() == ["a"]


def test_message_and_page_say_what_is_near_and_what_was_not_read():
    lists = {"MYNTRA": pipeline.merge("MYNTRA", claims(), None, {}, TODAY), "FLIPKART": pipeline.merge("FLIPKART", None, None, {}, TODAY)}
    text = pipeline.message(lists, {"FLIPKART": "quota"}, [], TODAY, saved=True)
    assert "2 orders, ₹400" in text and "1 of them by 26 Dec, ₹300" in text and "Flipkart not read" in text
    shown = pipeline.dashboard_data(lists, {"FLIPKART": "quota"}, [], TODAY, {})
    assert [p["portal"] for p in shown["portals"]] == ["MYNTRA"]                    # not read, no list: unknown, never 0
    assert [o["order"] for o in shown["orders"]] == ["b", "a"] and not shown["orders"][0]["guess"]
    empty = {p: lists["FLIPKART"] for p in pipeline.PORTALS}
    assert pipeline.message(empty, {}, [], TODAY, saved=True) == ""


@pytest.mark.parametrize("today, saved, want", [
    (date(2026, 12, 24), date(2026, 11, 1), [(date(2026, 12, 1), date(2026, 12, 24))]),
    (date(2027, 1, 1), date(2026, 11, 1), [(date(2026, 12, 1), date(2026, 12, 31)), (date(2027, 1, 1), date(2027, 1, 1))])])
def test_no_settlement_is_read_twice(today, saved, want):
    files = [{"kind": "PAYMENT", "account": "MAIN", "month": saved}, {"kind": "ORDER", "account": "MAIN", "month": date(2026, 12, 1)}]
    assert sources.open_periods(files, "MAIN", today, today) == want
