"""The yearly orders master (workings/orders_master): one line per order with our status, its money, claim and profit. Made-up orders."""
from datetime import date, datetime
from types import SimpleNamespace

import polars as pl
import pytest

from edots.workings.core.xlsx import write_sheets
from edots.workings.orders_master import pipeline, rows, sources
from edots.workings.return_recon.recon import Register, order_key

TODAY = date(2026, 12, 24)
FIRST_GRN = date(2026, 8, 1)
COSTS = {"KS-1": 300.0}


def at(day: int, month: int = 11) -> datetime:
    return datetime(2026, month, day)


UNPAID = {"FWD SETTLED AMT": None, "FWD PAYMENT DATE": None, "NET SETTLEMENT": None, "COMMISSION": None, "FWD LOGISTICS": None,
          "TCS + TDS": None, "PAYMENT STATUS": "Payment Pending"}
RETURNED = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": at(12, 9), "FWD SETTLED AMT": 800.0, "REVERSE SETTLED AMT": -860.0,
            "REVERSE PAYMENT DATE": at(20, 9), "RETURN LOGISTICS FEE": -60.0, "NET SETTLEMENT": -60.0}
CANCELLED = {"FINAL STATUS": "Cancelled", "PORTAL ORDER STATUS": "F", "PICKED UP DATE": None, "DELIVERED DATE": None, "CANCELLED DATE": at(5, 9), **UNPAID}


def myntra(lines: list[dict]) -> pl.DataFrame:
    base = {"ACCOUNT": "MAIN", "ORDER DATE": at(3, 9), "ORDER MONTH": at(1, 9), "STORE ORDER ID": "", "ORDER LINE ID": "", "SELLER ORDER ID": "",
            "ORDER RELEASE ID": "", "SELLER SKU CODE": "BRAND-KS-1-M", "FINAL SKU": "KS-1-M", "FINAL MY SKU": "KS-1", "BRAND": "B", "PO TYPE": "PPMP",
            "QTY": 1, "SALE PRICE (FINAL AMOUNT)": 1000.0, "PORTAL ORDER STATUS": "C", "FINAL STATUS": "Delivered", "PICKED UP DATE": at(4, 9),
            "DELIVERED DATE": at(7, 9), "RETURN CREATED DATE": None, "RTO DATE": None, "CANCELLED DATE": None, "RETURN PORTAL STATUS": None,
            "FWD SETTLED AMT": 800.0, "FWD PAYMENT DATE": at(20, 9), "FWD UTR": "UTR1", "COMMISSION": -150.0, "FWD LOGISTICS": -40.0,
            "TCS + TDS": -10.0, "REVERSE SETTLED AMT": None, "REVERSE PAYMENT DATE": None, "RETURN LOGISTICS FEE": None, "SPF / NOD AMT": None,
            "NET SETTLEMENT": 800.0, "PAYMENT STATUS": "Settled", "COURIER": None, "FWD AWB": "", "RETURN AWB": ""}
    return pl.DataFrame([{**base, "ORDER LINE ID": r["STORE ORDER ID"], "SELLER ORDER ID": r["STORE ORDER ID"].upper(),
                          "ORDER RELEASE ID": r["STORE ORDER ID"], **r} for r in lines], infer_schema_length=None)


def booked(*orders: str, sku: str = "KS-1-M") -> Register:
    reg = Register()
    for o in orders:
        reg.add((), o.upper(), sku, 1, date(2026, 9, 25))
    return reg


def masters(*lines: tuple) -> pl.DataFrame:
    return pl.DataFrame([(*x, *(None,) * (len(sources.MASTER_SCHEMA) - len(x))) for x in lines], schema=sources.MASTER_SCHEMA, orient="row")


def build(raw: pl.DataFrame, portal: str = "MYNTRA", **more) -> dict[str, dict]:
    d = rows.build(portal, raw, TODAY, first_grn=FIRST_GRN, costs=COSTS, **{"register": booked(), **more})
    return {r["ORDER"]: r for r in d.iter_rows(named=True)}


def test_every_order_is_one_of_the_owners_scenarios_and_says_what_is_back_with_us():
    d = build(myntra([
        {"STORE ORDER ID": "kept"},
        {"STORE ORDER ID": "cancelled", **CANCELLED},
        {"STORE ORDER ID": "after-pickup", **CANCELLED, "PICKED UP DATE": at(4, 9)},        # cancelled once it had left: it comes back
        {"STORE ORDER ID": "rto-lost", **CANCELLED, "FINAL STATUS": "RTO", "RTO DATE": at(9, 9), "PICKED UP DATE": at(4, 9)},
        {"STORE ORDER ID": "back", **RETURNED},
        {"STORE ORDER ID": "lost", **RETURNED},
        {"STORE ORDER ID": "coming", **RETURNED, "RETURN CREATED DATE": at(20, 12)},
        {"STORE ORDER ID": "old", **RETURNED, "RETURN CREATED DATE": at(20, 7)},             # before the first GRN line: nobody knows
        {"STORE ORDER ID": "sjit", **RETURNED, "PO TYPE": "SJIT"},
        {"STORE ORDER ID": "packed", **UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed", "DELIVERED DATE": None, "PICKED UP DATE": None},
        {"STORE ORDER ID": "packed-there", **UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed", "DELIVERED DATE": None, "PICKED UP DATE": None,
         "PO TYPE": "FBM"},                                                                 # in Myntra's own warehouse, none of ours to look for
        {"STORE ORDER ID": "packed-gone", **UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed", "DELIVERED DATE": None},
        {"STORE ORDER ID": "moving", **UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "SH", "DELIVERED DATE": None},
        # packed, then cancelled, and no courier took it: Myntra's returns report calls it an RTO, the owner a cancelled order
        {"STORE ORDER ID": "never-left", **UNPAID, "FINAL STATUS": "RTO", "PORTAL ORDER STATUS": "Cancelled", "DELIVERED DATE": None,
         "PICKED UP DATE": None, "NEVER LEFT": True}]),
        register=booked("after-pickup", "back"))
    assert {k: (r["SCENARIO"], r["OUR STATUS"]) for k, r in d.items()} == {
        "kept": ("DELIVERED", "DELIVERED"), "cancelled": ("CANCELLED BEFORE DISPATCH", "NOT DISPATCHED"),
        "after-pickup": ("RTO", "RTO RECEIVED"), "rto-lost": ("RTO", "RTO NOT RECEIVED"), "back": ("CUSTOMER RETURN", "RETURN RECEIVED"),
        "lost": ("CUSTOMER RETURN", "RETURN NOT RECEIVED"), "coming": ("CUSTOMER RETURN", "RETURN ON THE WAY"),
        "old": ("CUSTOMER RETURN", "RETURN NOT KNOWN"), "sjit": ("CUSTOMER RETURN", "RETURN AT PORTAL WAREHOUSE"),
        "packed": ("IN TRANSIT", "TO DISPATCH"), "packed-there": ("IN TRANSIT", "AT PORTAL WAREHOUSE"), "packed-gone": ("IN TRANSIT", "WITH COURIER"), "moving": ("IN TRANSIT", "WITH COURIER"),
        "never-left": ("CANCELLED BEFORE DISPATCH", "NOT DISPATCHED")}
    assert d["back"]["BOOKED"] == date(2026, 9, 25) and d["lost"]["BOOKED"] is None


def test_without_the_grn_lines_no_piece_is_called_not_received_but_by_the_spf_master():
    raw = myntra([{"STORE ORDER ID": "a", **RETURNED}, {"STORE ORDER ID": "b", **RETURNED}])
    assert {r["OUR STATUS"] for r in build(raw, register=None).values()} == {"RETURN NOT KNOWN"}
    d = build(raw, register=None, masters=masters(("a", "", "", ""), ("b", "Return Received", "", "")))
    assert (d["a"]["OUR STATUS"], d["b"]["OUR STATUS"]) == ("RETURN NOT RECEIVED", "RETURN RECEIVED")


def test_a_return_nobody_can_say_was_not_received_is_not_known():
    def with_one_unknown_piece():
        reg = booked("x")
        reg.add(("A",), "", "KS-9-M", 9, date(2026, 9, 14))
        reg.add((), "", "KS-1-M", 1, date(2026, 9, 14), batch=date(2026, 9, 12))    # RETURNED's day, no order id: it could be one of them
        return reg
    raw = myntra([{"STORE ORDER ID": k, **RETURNED} for k in ("maybe", "lost", "asked", "omsguru", "claimed")])
    reg = with_one_unknown_piece()
    d = build(raw, register=reg, masters=masters(("claimed", "", "7", "OPEN")),
              looked={("ASKED", "BRAND-KS-1-M"): {"": rows.UNKNOWN}, ("OMSGURU", "BRAND-KS-1-M"): {"": rows.RECEIVED}})
    states = {k: r["OUR STATUS"] for k, r in d.items()}
    assert states["claimed"] == "RETURN NOT RECEIVED" and states["asked"] == "RETURN NOT KNOWN"
    # OMSGuru's is that piece; without its word one of the others could be
    assert states["omsguru"] == "RETURN RECEIVED" and states["maybe"] == states["lost"] == "RETURN NOT RECEIVED"
    reg = with_one_unknown_piece()
    d = build(myntra([{"STORE ORDER ID": k, **RETURNED} for k in ("maybe", "lost")]), register=reg)
    assert [d[k]["OUR STATUS"] for k in ("maybe", "lost")] == ["RETURN NOT KNOWN", "RETURN NOT RECEIVED"]
    # the return reconciliation gave that piece to another return: the one it calls missing is missing
    d = build(myntra([{"STORE ORDER ID": k, **RETURNED} for k in ("maybe", "lost")]), register=with_one_unknown_piece(),
              looked={("MAYBE", "BRAND-KS-1-M"): {"": rows.NOT_RECEIVED}})
    assert [d[k]["OUR STATUS"] for k in ("maybe", "lost")] == ["RETURN NOT RECEIVED", "RETURN NOT KNOWN"]
    reg.add((), "", "KS-9-M", 5, date(2026, 9, 14))                                 # most pieces of those days have no id
    assert build(myntra([{"STORE ORDER ID": "a", **RETURNED}]), register=reg)["a"]["OUR STATUS"] == "RETURN NOT KNOWN"


def test_the_return_reconciliations_open_rows_are_read_by_order_and_sku(tmp_path):
    head = ["PORTAL", "ORDER ID", "SKU"]
    path = write_sheets(tmp_path / "r.xlsx", [("NOT RECEIVED", [*head, "STATUS"], [["Flipkart", "OD100000000000000100", "FSH-A-M", "NOT RECEIVED"],
                                                                                   ["Flipkart", "OD100000000000000500", "FSH-F-M", "SHORT"]]),
                                              ("BOOK IN ERP", head, [["Flipkart", "OD100000000000000200", "fsh-b-m"], ["AJIO", "FN1", "C"]]),
                                              ("TO CHECK", head, [["Flipkart", "OD100000000000000300", "FSH-D-M"]]),
                                              ("NO ORDER ID IN ERP", head, [["Flipkart", "OD100000000000000400", "FSH-E-M"]])])
    assert sources.looked("FLIPKART", path) == {
        ("OD1000000000000001", "FSH-A-M"): {"": "NOT RECEIVED"}, ("OD1000000000000002", "FSH-B-M"): {"": "RECEIVED"},
        ("OD1000000000000003", "FSH-D-M"): {"": "NOT KNOWN"}, ("OD1000000000000004", "FSH-E-M"): {"": "RECEIVED"}}


def test_the_word_on_a_replacement_is_not_the_word_on_the_piece_it_replaced():
    said = {("O1", "S"): {"AWB2": True}, ("O2", "S"): {"": False}, ("O3", "S"): {"OTHER": True}}
    lines = [("O1", "S", "AWB1"), ("O1", "S", "AWB2"), ("O2", "S", "AWB3"), ("O3", "S", "AWB4"), ("O4", "S", "")]
    assert rows.words(said, lines) == [None, True, False, True, None]


def test_the_warehouse_has_three_days_from_the_day_the_portal_delivered_a_piece_back():
    raw = myntra([{"STORE ORDER ID": k, **RETURNED, "RETURN CREATED DATE": made, "RETURN PORTAL STATUS": "DELIVERED_TO_SELLER"} for k, made in (
        ("just", at(1, 9)), ("late", at(14, 12)), ("no-day", at(14, 12)), ("since-grn", at(20, 7)))])
    came = {"just": date(2026, 12, 21), "late": date(2026, 12, 20), "no-day": None, "since-grn": date(2026, 8, 5)}
    m = masters(*((k, "", "", "", None, None, day) for k, day in came.items()))
    assert {k: r["OUR STATUS"] for k, r in build(raw, masters=m).items()} == {
        "just": "RETURN ON THE WAY", "late": "RETURN NOT RECEIVED", "no-day": "RETURN ON THE WAY", "since-grn": "RETURN NOT RECEIVED"}
    s = pipeline.figures(rows.summary("MYNTRA", rows.build("MYNTRA", raw, TODAY, masters=m, register=booked(), first_grn=FIRST_GRN, costs=COSTS)))
    assert s[rows.MISSING_HERE] == s["RETURN NOT RECEIVED"] == 2 and rows.MISSING_AWAY not in s


def test_an_order_on_its_way_whose_piece_is_booked_in_is_an_rto_only_by_todays_word_of_the_portal():
    raw = myntra([{"STORE ORDER ID": "x", **UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "SH", "DELIVERED DATE": None}])
    seen = lambda **more: tuple(build(raw, register=booked("x"), **more)["x"][c] for c in ("SCENARIO", "OUR STATUS"))  # noqa: E731
    assert seen() == ("RTO", "RTO RECEIVED")
    assert seen(stale=True) == seen(behind=["MAIN"]) == ("IN TRANSIT", "PIECE BACK WITH US")


def test_an_order_of_the_payout_the_owner_said_to_leave_has_a_payment_not_known(monkeypatch):
    day = at(7, 9)
    monkeypatch.setattr(rows.recon, "LEFT_BY_OWNER", {("MYNTRA", "MAIN"): (day.date(), day.date())})
    d = build(myntra([{"STORE ORDER ID": "paid", "FWD PAYMENT DATE": at(20, 12)}, {"STORE ORDER ID": "left", **UNPAID},
                      {"STORE ORDER ID": "next day", **UNPAID, "DELIVERED DATE": at(8, 9)}]))
    assert {o: r["PAYMENT STATUS"] for o, r in d.items()} == {"paid": "PAID", "left": rows.UNKNOWN, "next day": "UNPAID"}
    assert d["left"]["SCENARIO"] == "DELIVERED" and d["left"]["PROFIT / LOSS"] is None
    d = rows.build("MYNTRA", myntra([{"STORE ORDER ID": "left", **UNPAID}, {"STORE ORDER ID": "paid"}]), TODAY, first_grn=FIRST_GRN, costs=COSTS, register=booked())
    said = rows.unread("MYNTRA", d)                                            # NOTES names them
    assert said.startswith("1 pieces ordered") and "MAIN's payout for the orders delivered 07 Sep to 07 Sep 2026 is missing" in said
    assert rows.unread("MYNTRA", d.filter(pl.col("ORDER") == "paid")) == ""


def test_an_old_order_on_its_way_is_lost_with_the_courier_once_its_sale_would_have_been_paid():
    way = {**UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "SH", "DELIVERED DATE": None}
    last = {"STORE ORDER ID": "read", "FWD PAYMENT DATE": at(20, 12)}                                        # payments read to 20 Dec
    raw = myntra([last, {"STORE ORDER ID": "lost", **way}, {"STORE ORDER ID": "asked", **way},
                  {"STORE ORDER ID": "claim", **way, "SPF / NOD AMT": 125.0, "NET SETTLEMENT": 125.0},
                  {"STORE ORDER ID": "new", **way, "PICKED UP DATE": at(6), "ORDER DATE": at(5), "ORDER MONTH": at(1)},     # 44 days
                  {"STORE ORDER ID": "never", **way, "PORTAL ORDER STATUS": "Packed", "PICKED UP DATE": None},
                  {"STORE ORDER ID": "rto", **way, "PORTAL ORDER STATUS": "RTO"}])
    tickets = pl.DataFrame([("asked", "77", "ACCEPT", None)], schema=sources.TICKET_SCHEMA, orient="row")
    d = build(raw, tickets=tickets)
    seen = lambda k: tuple(d[k][c] for c in ("SCENARIO", "OUR STATUS", "PAYMENT STATUS", "CLAIM FOR", "CLAIM STATUS", "PROFIT / LOSS", "RESULT"))  # noqa: E731
    assert seen("lost") == ("IN TRANSIT", "LOST WITH COURIER", "NOTHING DUE", "LOST WITH COURIER", "NOT RAISED", -300.0, "LOSS")
    assert d["lost"]["CLAIM WINDOW"] == rows.NO_DATE and d["lost"]["CLAIM AMOUNT"] is None
    assert (d["asked"]["TICKET ID"], d["asked"]["CLAIM STATUS"]) == ("77", rows.ACCEPTED)
    assert seen("claim")[4:] == ("PAID", -175.0, "LOSS") and seen("new")[1:3] == ("WITH COURIER", "NOT DUE YET") and seen("new")[-1] == "PENDING"
    assert seen("never")[:3] == ("CANCELLED BEFORE DISPATCH", "NOT DISPATCHED", "NOTHING DUE") and seen("rto")[:2] == ("RTO", "RTO NOT KNOWN")
    # payments read to September only: nobody can say yet
    assert build(raw.filter(pl.col("STORE ORDER ID") != "read").vstack(myntra([{**last, "FWD PAYMENT DATE": at(20, 9)}]).select(raw.columns).cast(raw.schema)))[
        "lost"]["OUR STATUS"] == "WITH COURIER"
    s = {r[1]: r[-1] for r in rows.summary("MYNTRA", rows.build("MYNTRA", raw, TODAY, register=booked(), first_grn=FIRST_GRN, costs=COSTS)).rows()}
    assert s["LOST WITH COURIER"] == 3 and s["NOT RAISED: LAST DATE NOT KNOWN (PIECES)"] == 2 and s["TO CLAIM NOW: PAYMENT (PIECES)"] == 0


def test_the_couriers_word_on_an_old_order_comes_before_the_portals_status(monkeypatch):
    """27 Dec 2026: five parcels Flipkart had paid were on their way back by Ekart's scans, and one Myntra called shipped was never given to Delhivery."""
    from edots.workings.order_recon import couriers as c
    seen = {"DONE": c.Word(c.DELIVERED, last=date(2026, 9, 12)), "BACK": c.Word(c.TURNED, last=date(2026, 9, 25), turned=date(2026, 9, 20)),
            "CALLED": c.Word(c.WAITING, last=date(2026, 9, 25), called=True), "NEVER": c.Word(c.WAITING, last=date(2026, 9, 9)),
            "MOVES": c.Word(c.MOVING, last=date(2026, 12, 23)), "QUIET": c.Word(c.MOVING, last=date(2026, 9, 8)), "SILENT": c.Word(),
            "RTO": c.Word(c.MOVING, last=date(2026, 12, 14)), "GONE": c.Word(c.LOST, last=date(2026, 12, 1))}
    asked = []

    def ask(rows_, returns, registry, notes):
        asked.extend(rows_["AWB"].to_list())
        return {i: [seen[a]] for i, a in rows_.select("ID", "AWB").iter_rows()}
    monkeypatch.setattr(c, "ask", ask)
    way = {**UNPAID, "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "SH", "DELIVERED DATE": None, "COURIER": "X"}
    raw = myntra([{"STORE ORDER ID": k.lower(), **way, "FWD AWB": k, **{"NEVER": {"PICKED UP DATE": None}, "RTO": {"PORTAL ORDER STATUS": "RTO"}, "GONE": {"PICKED UP DATE": at(25, 11)}}.get(k, {})} for k in seen]
                 + [{"STORE ORDER ID": "read", "FWD PAYMENT DATE": at(20, 12), "COURIER": "X", "FWD AWB": "PAID"},
                    {"STORE ORDER ID": "new", **way, "FWD AWB": "NEW", "PICKED UP DATE": at(10, 12), "ORDER DATE": at(9, 12), "ORDER MONTH": at(1, 12)}])
    notes: list[str] = []
    told = sources.by_couriers("MYNTRA", raw, TODAY, notes, registry=object())
    assert sorted(asked) == sorted(seen) and notes == [] and told.columns[:raw.width] == raw.columns and told["STORE ORDER ID"].equals(raw["STORE ORDER ID"])
    d = build(told)
    assert {k: (r["SCENARIO"], r["OUR STATUS"]) for k, r in d.items()} == {
        "done": ("DELIVERED", "DELIVERED"), "back": ("RTO", "RTO NOT RECEIVED"), "called": ("RTO", "RTO NOT RECEIVED"),
        "never": ("CANCELLED BEFORE DISPATCH", "NOT DISPATCHED"), "moves": ("IN TRANSIT", "WITH COURIER"), "quiet": ("IN TRANSIT", "LOST WITH COURIER"),
        "silent": ("IN TRANSIT", "LOST WITH COURIER"), "rto": ("RTO", "RTO NOT KNOWN"), "gone": ("IN TRANSIT", "LOST WITH COURIER"), "read": ("DELIVERED", "DELIVERED"), "new": ("IN TRANSIT", "WITH COURIER")}
    assert (d["back"]["EVENT DATE"], d["called"]["EVENT DATE"], d["done"]["DELIVERED DATE"]) == (date(2026, 9, 20), date(2026, 9, 25), date(2026, 9, 12))
    assert rows.unseen(rows.build("MYNTRA", told, TODAY, first_grn=FIRST_GRN, costs=COSTS, register=booked())) == ["silent"]
    monkeypatch.setattr(c, "ask", lambda *a: 1 / 0)                         # no courier can be asked: named, the portal's files still tell
    told = sources.by_couriers("MYNTRA", raw, TODAY, notes, registry=object())
    assert "the couriers could not be asked about 9 orders" in notes[0] and build(told)["done"]["OUR STATUS"] == "LOST WITH COURIER"


def test_the_couriers_word_on_an_ajio_order_goes_by_its_pickup_not_its_label(monkeypatch):
    """AJIO's report has no delivery day, and its shipment date is only the day the label was made."""
    from edots.workings.order_recon import couriers as c
    seen = {"BACK": c.Word(c.BACK, last=date(2026, 9, 25)), "LABEL": c.Word(c.WAITING, last=date(2026, 9, 5)), "DONE": c.Word(c.DELIVERED, last=date(2026, 9, 9))}
    monkeypatch.setattr(c, "ask", lambda rows_, *_: {i: [seen[a]] for i, a in rows_.select("ID", "AWB").iter_rows()})
    way = {"SOURCE": "Orders report", "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "PO created", "INVOICE PAID": None, "NET SETTLEMENT": None, "PAYMENT DATE": None, "PAYMENT STATUS": "Unpaid"}
    raw = ajio([{"CUST ORDER NO": k, **way, "COURIER": "X", "FWD AWB": k, "PICKUP DATE": None if k == "LABEL" else at(5, 9)} for k in seen])
    told = sources.by_couriers("AJIO", raw, TODAY, [], registry=object())
    assert dict(told.select("CUST ORDER NO", "NOT SENT").iter_rows()) == {"BACK": False, "LABEL": True, "DONE": False}
    assert dict(told.select("CUST ORDER NO", "RETURN CREATED DATE").iter_rows()) == {"BACK": at(25, 9), "LABEL": None, "DONE": None}
    d = build(told, "AJIO")
    assert {k: r["OUR STATUS"] for k, r in d.items()} == {"BACK": "RTO NOT RECEIVED", "LABEL": "NOT DISPATCHED", "DONE": "DELIVERED"}


def test_a_lost_parcel_flipkart_paid_all_the_same_is_no_claim():
    line = {"ORDER DATE": at(3, 7), "ORDER MONTH": at(1, 7), "SKU": "B-KS-1-M", "FINAL SKU": "KS-1-M", "FINAL MY SKU": "KS-1", "BRAND": "B", "QTY": 1,
            "SALE VALUE": 900.0, "FULFILMENT TYPE": "NON_FBF", "PORTAL ORDER STATUS": "READY_TO_SHIP", "FINAL STATUS": "In Transit", "RETURN STATUS": None,
            "RETURN DATE": None, "DELIVERED DATE": None, "DISPATCHED DATE": at(4, 7), "CANCELLED DATE": None, "PAYMENT DATE": at(20, 12), "NEFT ID": "N",
            "MARKETPLACE FEE": -60.0, "REFUND": 0.0, "SETTLED SALE": 900.0, "PROTECTION FUND": None, "NET SETTLEMENT": 700.0, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**line, "ORDER ID": "PAID"}, {**line, "ORDER ID": "NOT", "NET SETTLEMENT": None, "SETTLED SALE": None, "PAYMENT DATE": None,
                                                      "PAYMENT STATUS": "Not Applicable"}], infer_schema_length=None)
    d = build(raw, "FLIPKART")
    seen = {k: tuple(r[c] for c in ("OUR STATUS", "PAYMENT STATUS", "CLAIM FOR", "CLAIM STATUS", "PROFIT / LOSS")) for k, r in d.items()}
    assert seen == {"PAID": ("LOST WITH COURIER", "PAID", "", "", 400.0), "NOT": ("LOST WITH COURIER", "NOTHING DUE", "LOST WITH COURIER", "NOT RAISED", -300.0)}


def test_paid_unpaid_and_the_profit_against_the_cost():
    d = build(myntra([
        {"STORE ORDER ID": "paid", "FWD PAYMENT DATE": at(20, 12)},         # what is due is counted to the latest payment
        {"STORE ORDER ID": "short", "FWD SETTLED AMT": 200.0, "NET SETTLEMENT": 200.0},
        {"STORE ORDER ID": "unpaid", **UNPAID},
        {"STORE ORDER ID": "new", **UNPAID, "ORDER DATE": at(20, 12), "ORDER MONTH": at(1, 12), "DELIVERED DATE": at(23, 12)},
        {"STORE ORDER ID": "back", **RETURNED}, {"STORE ORDER ID": "lost", **RETURNED},
        {"STORE ORDER ID": "cancelled", **CANCELLED},
        {"STORE ORDER ID": "no-cost", "FINAL MY SKU": "KS-9"}]), register=booked("back"))
    assert {k: (r["PAYMENT STATUS"], r["PRODUCT COST"], r["PROFIT / LOSS"], r["RESULT"]) for k, r in d.items()} == {
        "paid": ("PAID", 300.0, 500.0, "PROFIT"), "short": ("SHORT PAID", 300.0, -100.0, "LOSS"),
        "unpaid": ("UNPAID", None, None, "PENDING"), "new": ("NOT DUE YET", None, None, "PENDING"),     # a money not final is never a loss
        "back": ("NOTHING DUE", 0.0, -60.0, "LOSS"),            # the piece is back: only the return's fee
        "lost": ("NOTHING DUE", 300.0, -360.0, "LOSS"),         # the piece is gone too
        "cancelled": ("NOTHING DUE", 0.0, 0.0, "NO PROFIT NO LOSS"),
        "no-cost": ("PAID", None, None, "COST NOT KNOWN")}


def test_a_claim_has_its_window_its_ticket_and_what_became_of_it():
    # the last settlement of "open" is 4 days old, of "late" 3 months
    short = {"FWD SETTLED AMT": 500.0, "NET SETTLEMENT": 500.0}
    raw = myntra([{"STORE ORDER ID": "open", **short, "FWD PAYMENT DATE": at(20, 12)}, {"STORE ORDER ID": "late", **short},
                  {"STORE ORDER ID": "asked", **short}, {"STORE ORDER ID": "fine"},
                  *({"STORE ORDER ID": k, **RETURNED} for k in ("won", "lost", "soon", "refused")),
                  {"STORE ORDER ID": "paid", **RETURNED, "SPF / NOD AMT": 500.0, "NET SETTLEMENT": 440.0},
                  {"STORE ORDER ID": "here", **CANCELLED, "FINAL STATUS": "RTO", "NEVER LEFT": True}])
    m = masters(("won", "", "7", "ACCEPT"), ("lost", "", "", "", date(2026, 11, 11), date(2027, 1, 10)), ("paid", "", "8", "PAYMENT_COMPLETED"),
                ("soon", "", "", "", date(2026, 12, 30), date(2027, 2, 10)), ("refused", "", "", rows.NO_TICKET, date(2026, 11, 11), date(2027, 1, 10)))
    t = pl.DataFrame([("asked", "55", "IN_PROGRESS", date(2026, 9, 28)), ("fine", "56", "RESOLVED", date(2026, 9, 28)), ("won", "99", "CLOSED", None),
                      ("here", "57", "REJECT", None),
                      ("x", "7", "ACCEPT", date(2026, 10, 1))], schema=sources.TICKET_SCHEMA, orient="row")
    d = build(raw, masters=m, tickets=t)
    seen = {k: (r["CLAIM FOR"], r["CLAIM WINDOW"], r["TICKET ID"], r["CLAIM STATUS"]) for k, r in d.items()}
    assert seen == {
        "open": ("SHORT PAID", "OPEN", "", "NOT RAISED"), "late": ("SHORT PAID", "OVER", "", "NOT RAISED, TOO LATE"),
        "asked": ("SHORT PAID", "OVER", "55", "WAITING FOR PORTAL"),
        "here": ("", "", "57", "REJECTED"),                             # never left, but the portal called it an RTO: its ticket stays seen
        "fine": ("", "", "", ""),                                       # an order's ticket is no word on a line with no problem
        "won": ("RETURN NOT RECEIVED", "LAST DATE NOT KNOWN", "7", "ACCEPTED, NOT PAID YET"),
        "lost": ("RETURN NOT RECEIVED", "OPEN", "", "NOT RAISED"), "soon": ("RETURN NOT RECEIVED", "WINDOW NOT OPEN YET", "", "NOT RAISED"),
        "refused": ("RETURN NOT RECEIVED", "OPEN", "", "COULD NOT BE RAISED"), "paid": ("RETURN NOT RECEIVED", "LAST DATE NOT KNOWN", "8", "PAID")}
    assert d["open"]["CLAIM LAST DATE"] == date(2026, 12, 27) and d["open"]["CLAIM AMOUNT"] == 300.0
    assert d["won"]["TICKET DATE"] == date(2026, 10, 1) and d["lost"]["CLAIM AMOUNT"] == 860.0 and d["paid"]["CLAIM PAID"] == 500.0
    s = pipeline.figures(rows.summary("MYNTRA", rows.build("MYNTRA", raw, TODAY, masters=m, tickets=t, register=booked(), first_grn=FIRST_GRN, costs=COSTS)))
    # only what can be claimed today; the rest has its own rows
    assert (s["TO CLAIM NOW: PAYMENT (PIECES)"], s["TO CLAIM NOW: PAYMENT (KNOWN AMOUNT)"]) == (1, 300.0)
    assert (s["TO CLAIM NOW: NOT RECEIVED (PIECES)"], s["TO CLAIM NOW: NOT RECEIVED (KNOWN AMOUNT)"]) == (1, 860.0)
    assert (s["NOT RAISED: WINDOW NOT OPEN YET (PIECES)"], s["TOO LATE TO CLAIM (PIECES)"], s["COULD NOT BE RAISED (PIECES)"]) == (1, 1, 1)
    assert (s["TICKETS RAISED"], s["CLAIM MONEY RECEIVED"]) == (4, 500.0)
    assert s[rows.MISSING_AWAY] == s["RETURN NOT RECEIVED"] + s["RTO NOT RECEIVED"] == 5 and rows.MISSING_HERE not in s     # no day it was delivered back


def ajio(lines: list[dict]) -> pl.DataFrame:
    base = {"ORDER DATE": at(3, 9), "ORDER MONTH": at(1, 9), "CUST ORDER NO": "", "SELLER ORDER NO": "", "SELLER SKU": "B-KS-1-M", "FINAL SKU": "KS-1-M",
            "FINAL MY SKU": "KS-1", "BRAND": "B", "QTY": 1, "SALE VALUE": 600.0, "INVOICE VALUE": 500.0, "INVOICE PAID": 499.5, "CREDIT NOTE DEBIT": None,
            "NET SETTLEMENT": 499.5, "FINAL STATUS": "Delivered", "PORTAL ORDER STATUS": "Delivered", "OMS STATUS": "Delivered", "SHIPMENT DATE": at(4, 9),
            "RETURN CREATED DATE": None, "PAYMENT DATE": at(20, 10), "PAYMENT STATUS": "Paid", "FULFILLMENT TYPE": "DS", "SELLER INVOICE NO": "INV"}
    return pl.DataFrame([{**base, "SELLER ORDER NO": f"S{r['CUST ORDER NO']}", **r} for r in lines], infer_schema_length=None)


def test_ajio_the_return_reconciliations_not_received_is_more_than_omsgurus_word():
    raw = ajio([{"CUST ORDER NO": k, "FINAL STATUS": "Customer Return", "RETURN CREATED DATE": at(12, 9), "OMS STATUS": "Return Received"} for k in ("A", "B", "C")])
    missing = {(k, "B-KS-1-M"): {"": rows.NOT_RECEIVED} for k in ("A", "C")}
    d = build(raw, "AJIO", looked=missing, register=booked("sc"))
    assert {k: r["OUR STATUS"] for k, r in d.items()} == {"A": "RETURN NOT RECEIVED", "B": "RETURN RECEIVED", "C": "RETURN RECEIVED"}      # C came since


def test_myntra_the_return_reconciliations_word_is_found_by_either_order_id():
    raw = myntra([{"STORE ORDER ID": k, "SELLER ORDER ID": f"{k}-sell-er", **RETURNED} for k in ("main", "exim", "none")])
    # EXIM's rows carry the seller's order id, the other accounts' the store's
    said = {(order_key("main"), "BRAND-KS-1-M"): {"": rows.RECEIVED}, (order_key("exim-sell-er"), "BRAND-KS-1-M"): {"": rows.RECEIVED}}
    assert {k: r["OUR STATUS"] for k, r in build(raw, looked=said).items()} == {
        "main": "RETURN RECEIVED", "exim": "RETURN RECEIVED", "none": "RETURN NOT RECEIVED"}


def test_ajio_a_shipment_date_is_no_pickup_and_a_return_never_picked_up_stays_sold():
    ret = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": at(20, 9)}
    d = build(ajio([{"CUST ORDER NO": "C", "FINAL STATUS": "Cancelled", "INVOICE PAID": None, "NET SETTLEMENT": None},
                    {"CUST ORDER NO": "K", **ret}, {"CUST ORDER NO": "M", **ret},
                    {"CUST ORDER NO": "R", **ret, "FINAL STATUS": "RTO", "INVOICE PAID": None, "NET SETTLEMENT": -0.4},      # called back before any pickup: it never left us
                    {"CUST ORDER NO": "P", **ret, "FINAL STATUS": "RTO"},        # paid and kept: the piece may be with the customer
                    {"CUST ORDER NO": "O", "OMS STATUS": "Return Received"}]),        # OMSGuru alone does not undo a sale AJIO paid
              "AJIO", masters=masters(*((f"{k}|B-KS-1-M", word, "", "") for k, word in (("K", "Not Picked Up"), ("M", "Return Received"), ("R", "Not Picked Up"), ("P", "Not Picked Up")))))
    assert {k: (r["SCENARIO"], r["OUR STATUS"], r["PAYMENT STATUS"], r["RESULT"]) for k, r in d.items()} == {
        "C": ("CANCELLED BEFORE DISPATCH", "NOT DISPATCHED", "NOTHING DUE", "NO PROFIT NO LOSS"),
        "K": ("CUSTOMER RETURN", "RETURN NOT PICKED UP", "PAID", "PROFIT"),
        "R": ("CANCELLED BEFORE DISPATCH", "NOT DISPATCHED", "NOTHING DUE", "NO PROFIT NO LOSS"), "P": ("RTO", "RTO NOT PICKED UP", "PAID", "PROFIT"),
        "M": ("CUSTOMER RETURN", "RETURN RECEIVED", "PAID, NOT TAKEN BACK YET", "PENDING"),
        "O": ("DELIVERED", "DELIVERED", "PAID", "PROFIT")}
    assert d["K"]["CLAIM FOR"] == "" and d["K"]["PROFIT / LOSS"] == 199.5


def test_a_lost_return_also_charged_twice_has_its_payment_claim_once_the_ticket_is_closed():
    twice = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": at(20, 9), "CREDIT NOTE DEBIT": -1000.0, "NET SETTLEMENT": -500.5,
             "PAYMENT DATE": at(20)}
    m = masters(("SHUT|B-KS-1-M", "Claim Raised", "1", "RESOLVED"), ("OPEN|B-KS-1-M", "Claim Raised", "2", "IN_PROGRESS"))
    raw = ajio([{"CUST ORDER NO": k, **twice} for k in ("SHUT", "OPEN")])
    d = build(raw, "AJIO", masters=m)
    seen = {k: tuple(r[c] for c in ("OUR STATUS", "PAYMENT STATUS", "CLAIM FOR", "CLAIM AMOUNT", "CLAIM STATUS", "TICKET ID")) for k, r in d.items()}
    assert seen["SHUT"] == ("RETURN NOT RECEIVED", "CHARGED EXTRA", "CHARGED MORE THAN RETURN FEE", 500.0, "NOT RAISED", "1")
    assert seen["OPEN"] == ("RETURN NOT RECEIVED", "CHARGED EXTRA", "RETURN NOT RECEIVED", 500.0, "WAITING FOR PORTAL", "2")
    s = {r[1]: r[-1] for r in rows.summary("AJIO", rows.build("AJIO", raw, TODAY, masters=m, register=booked(), first_grn=FIRST_GRN, costs=COSTS)).rows()}
    assert (s["TO CLAIM NOW: PAYMENT (PIECES)"], s["TICKETS RAISED"], s["TICKETS: CLOSED"], s["TICKETS: WAITING FOR PORTAL"]) == (1, 2, 1, 1)


def test_an_ajio_order_no_courier_picked_up_is_still_to_dispatch(monkeypatch, tmp_path):
    new = {"FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "PO created", "SOURCE": "Order report", "INVOICE PAID": None, "NET SETTLEMENT": None}
    raw = ajio([{"CUST ORDER NO": "HERE", **new, "FWD AWB": "1", "PICKUP DATE": None},
                {"CUST ORDER NO": "PICKED", **new, "FWD AWB": "2", "PICKUP DATE": at(5, 12)},       # AJIO's status lags behind the courier
                {"CUST ORDER NO": "SCANNED", **new, "FWD AWB": "3", "PICKUP DATE": None},           # only the courier's own scan has it
                {"CUST ORDER NO": "SHIPPED", **new, "FWD AWB": "4", "PICKUP DATE": None, "PORTAL ORDER STATUS": "Shipped"}])
    monkeypatch.setattr("edots.workings.order_recon.sources.ajio_pickups", lambda dest: {"3": date(2026, 12, 6)})
    d = rows.build("AJIO", sources.picked_up(raw, tmp_path, []), TODAY, register=booked(), first_grn=FIRST_GRN, costs=COSTS)
    assert dict(d.select("ORDER", "OUR STATUS").iter_rows()) == {
        "HERE": "TO DISPATCH", "PICKED": "WITH COURIER", "SCANNED": "WITH COURIER", "SHIPPED": "WITH COURIER"}
    s = {r[1]: r[-1] for r in rows.summary("AJIO", d).rows()}
    assert (s["IN TRANSIT"], s["TO DISPATCH"], s["WITH COURIER"]) == (4, 1, 3)
    notes: list[str] = []
    monkeypatch.setattr("edots.workings.order_recon.sources.ajio_pickups", lambda dest: 1 / 0)
    assert sources.picked_up(raw, tmp_path, notes) is raw and "AJIO TAT master not read" in notes[0]


def test_ajios_returns_of_the_batch_are_read_for_the_saved_months_too(monkeypatch, tmp_path):
    """A month saved early misses returns and credit notes AJIO gave later: the newer copy must reach the builder, after the month's."""
    asked = {}

    def read(portal, kind, first, last, dest):
        asked[kind] = first
        dest.mkdir(parents=True)
        saved = []
        for a, b in ((date(2026, 11, 24), date(2026, 12, 23)), (date(2026, 9, 25), date(2026, 11, 23))):      # newest first
            path = dest / f"{a}.xlsx"
            path.write_text("x")
            saved.append(sources.live.daily_reports.Saved(path, a, b))
        return sources.live.daily_reports.Read(saved, [date(2026, 9, 24), date(2026, 12, 2)])
    monkeypatch.setattr(sources.live.daily_reports, "read", read)
    monkeypatch.setattr(sources.live, "open_periods", lambda *a: [])
    files = [{"month": date(2026, 11, 1), "kind": k, "account": "", "partial": False} for k in ("ORDER", "RETURN")]
    notes: list[str] = []
    got = sources.by_place(files + sources.ajio_live(files, TODAY, tmp_path, notes))
    assert asked == {"orders": date(2026, 9, 25), "returns": date(2026, 9, 25)}
    assert [f["name"] for f in got if f["kind"] == "RETURN" and "name" in f] == ["2026-09-25.xlsx", "2026-11-24.xlsx"]
    assert "name" not in next(f for f in got if f["kind"] == "RETURN")                  # the saved month comes first, the newest copy last
    assert len(notes) == 2 and all("02 Dec" in n and "24 Sep" not in n for n in notes)  # a day the saved month holds is not missing


def test_ajio_an_invoice_it_has_not_paid_is_no_money_received():
    open_ = {"INVOICE PAID": None, "NET SETTLEMENT": None, "PAYMENT DATE": None, "INVOICE TO COME": 499.5, "PAYMENT STATUS": "Invoiced, Not Paid Yet"}
    raw = ajio([{"CUST ORDER NO": "P", "PAYMENT DATE": at(20, 10)}, {"CUST ORDER NO": "N", "ORDER DATE": at(20, 9), **open_}])
    d = rows.build("AJIO", raw, TODAY, register=booked(), first_grn=FIRST_GRN, costs=COSTS)
    s = {r[1]: r[-1] for r in rows.summary("AJIO", d).rows()}
    assert (s["NET RECEIVED FROM PORTAL"], s["INVOICED BY AJIO, NOT PAID YET"], s["PIECES: PENDING"], s["DELIVERED: NOT DUE YET"]) == (499.5, 499.5, 1, 1)


def test_a_piece_booked_in_once_answers_one_line_and_the_returned_one_first():
    d = build(myntra([{"STORE ORDER ID": "1", "SELLER ORDER ID": "SAME"}, {"STORE ORDER ID": "2", "SELLER ORDER ID": "SAME", **RETURNED},
                      {"STORE ORDER ID": "3", "SELLER ORDER ID": "TWICE"}]), register=booked("same", "twice"))
    assert [d[k]["OUR STATUS"] for k in "123"] == ["DELIVERED", "RETURN RECEIVED", "PIECE BACK WITH US"]
    assert d["3"]["RESULT"] == "PENDING"            # paid as sold and yet with us: AJIO, Myntra or Flipkart takes the money back


def test_a_flipkart_return_is_found_by_the_awb_it_came_back_on():
    """The warehouse books many Flipkart returns by the parcel's AWB alone, or by an order id that is not Flipkart's."""
    line = {"ORDER DATE": at(3, 9), "ORDER MONTH": at(1, 9), "ORDER ID": "OD1", "SKU": "B-KS-1-M", "FINAL SKU": "KS-1-M", "FINAL MY SKU": "KS-1", "BRAND": "B",
            "QTY": 1, "SALE VALUE": 900.0, "FULFILMENT TYPE": "NON_FBF", "PORTAL ORDER STATUS": "RETURNED", "FINAL STATUS": "Customer Return",
            "RETURN STATUS": "completed", "RETURN DATE": at(12, 9), "DELIVERED DATE": at(7, 9), "DISPATCHED DATE": at(4, 9), "CANCELLED DATE": None,
            "PAYMENT DATE": at(25, 9), "NEFT ID": "N", "MARKETPLACE FEE": -60.0, "REFUND": -900.0, "PROTECTION FUND": None, "NET SETTLEMENT": -60.0,
            "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**line, "ORDER ITEM ID": "11", "RETURN AWB": "RTr:FMPR1", "RETURN BACK ON": date(2026, 9, 24)},
                        {**line, "ORDER ITEM ID": "12", "RETURN AWB": "RTr:FMPR2", "RETURN BACK ON": date(2026, 9, 24)},
                        {**line, "ORDER ITEM ID": "13", "RETURN AWB": "RTr:FMPR3", "RETURN BACK ON": date(2026, 12, 22)}])      # back 2 days ago
    reg = Register()
    reg.add(("fmpr1",), "", "KS-1-M", 1, date(2026, 9, 25))
    d = rows.build("FLIPKART", raw, TODAY, register=reg, first_grn=FIRST_GRN, costs=COSTS)
    assert dict(d.select("LINE ID", "OUR STATUS").iter_rows()) == {
        "11": "RETURN RECEIVED", "12": "RETURN NOT RECEIVED", "13": "RETURN ON THE WAY"}
    assert not {"TICKET ID", "TICKET STATUS"} & set(rows.orders("FLIPKART", d).columns)        # no source of ours has them
    # a replacement is a second line of the same order and SKU: the piece booked on its AWB is not the first line's, still on its way
    reg = Register()
    reg.add(("FMPR2",), "OD1", "KS-1-M", 1, date(2026, 9, 25))
    first = {"RETURN STATUS": "init", "RETURN BACK ON": None, "RETURN DATE": at(20, 12)}
    d = rows.build("FLIPKART", raw.head(2).with_columns(pl.when(pl.col("ORDER ITEM ID") == "11").then(pl.lit(v)).otherwise(c).alias(c) for c, v in first.items()),
                   TODAY, register=reg, first_grn=FIRST_GRN, costs=COSTS)
    assert dict(d.select("LINE ID", "OUR STATUS").iter_rows()) == {"11": "RETURN ON THE WAY", "12": "RETURN RECEIVED"}


def test_a_flipkart_return_never_completed_leaves_the_piece_and_the_money_where_they_are():
    """29 Dec 2026: 38 orders of Feb to Sep, still DELIVERED at Flipkart, their return never completed, were PAID, NOT TAKEN BACK YET for ever."""
    line = {"ORDER DATE": at(3, 9), "ORDER MONTH": at(1, 9), "SKU": "B-KS-1-M", "FINAL SKU": "KS-1-M", "FINAL MY SKU": "KS-1", "BRAND": "B", "QTY": 1,
            "SALE VALUE": 900.0, "FULFILMENT TYPE": "NON_FBF", "PORTAL ORDER STATUS": "DELIVERED", "FINAL STATUS": "Customer Return", "RETURN STATUS": "init",
            "RETURN DATE": at(12, 9), "DELIVERED DATE": at(7, 9), "DISPATCHED DATE": at(4, 9), "CANCELLED DATE": None, "PAYMENT DATE": at(20, 12),
            "NEFT ID": "N", "MARKETPLACE FEE": -60.0, "REFUND": 0.0, "SETTLED SALE": 900.0, "PROTECTION FUND": None, "NET SETTLEMENT": 700.0,
            "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**line, "ORDER ID": "KEPT"}, {**line, "ORDER ID": "ASKED", "RETURN DATE": at(10, 12)}, {**line, "ORDER ID": "DONE", "RETURN STATUS": "completed"}],
                       infer_schema_length=None)
    d = build(raw, "FLIPKART")
    assert {k: (r["OUR STATUS"], r["PAYMENT STATUS"], r["PROFIT / LOSS"]) for k, r in d.items() if k != "DONE"} == {
        "KEPT": ("RETURN NOT PICKED UP", "PAID", 400.0), "ASKED": ("RETURN ON THE WAY", "PAID, NOT TAKEN BACK YET", None)}
    assert d["DONE"]["PAYMENT STATUS"] == "PAID, NOT TAKEN BACK YET"


def test_the_summary_is_the_sum_of_the_orders_by_month_and_the_workbook_has_both(tmp_path):
    raw = myntra([{"STORE ORDER ID": "a", "FWD PAYMENT DATE": at(20, 12)}, {"STORE ORDER ID": "b", "QTY": 2}, {"STORE ORDER ID": "c", **CANCELLED},
                  {"STORE ORDER ID": "d", **RETURNED, "ORDER DATE": at(2, 8), "ORDER MONTH": at(1, 8)}, {"STORE ORDER ID": "e", **UNPAID}])
    d = rows.build("MYNTRA", raw, TODAY, register=booked("d"), first_grn=FIRST_GRN, costs=COSTS)
    s, o = rows.summary("MYNTRA", d), rows.orders("MYNTRA", d)
    assert s.columns == ["SECTION", "PARTICULAR", "AUG-26", "SEP-26", "TOTAL"]
    by = {r[1]: r[2:] for r in s.iter_rows()}
    assert by["TOTAL ORDERS"] == (1, 5, 6) and by["DELIVERED"] == (0, 4, 4) and by["CANCELLED BEFORE DISPATCH"] == (0, 1, 1)
    assert by["RETURN RECEIVED"] == (1, 0, 1) and by["DELIVERED: UNPAID"] == (0, 1, 1)
    for name in rows.SCENARIOS:
        assert by[name][2] == o.filter(pl.col("SCENARIO") == name)["QTY"].sum()
    assert by["NET PROFIT / LOSS"][2] == o["PROFIT / LOSS"].sum() == by["TOTAL PROFIT"][2] + by["TOTAL LOSS"][2]
    assert by["NET RECEIVED, FINAL ORDERS"][2] - by["PRODUCT COST, FINAL ORDERS"][2] == by["NET PROFIT / LOSS"][2]
    path = pipeline.workbook.write(tmp_path / "x.xlsx", s, o, [("MADE ON", "today"), *pipeline.rules("MYNTRA")])
    book = pl.read_excel(path, sheet_id=0, infer_schema_length=None)
    assert list(book) == ["SUMMARY", "ORDERS", "NOTES"]
    assert book["ORDERS"].height == 5 and book["ORDERS"].columns == o.columns and book["SUMMARY"].columns == s.columns
    assert book["ORDERS"]["ORDER DATE"].to_list() == o["ORDER DATE"].to_list() and "ORDER MONTH" not in o.columns


def test_the_orders_sheet_has_only_what_an_order_is_read_by():
    """Owner, 25 Dec 2026: no column that is of no use."""
    status = ["SCENARIO", "OUR STATUS", "PAYMENT STATUS", "PAID ON"]
    money = ["SALE VALUE", "NET RECEIVED", "PRODUCT COST", "PROFIT / LOSS"]
    short = {"FWD SETTLED AMT": 500.0, "NET SETTLEMENT": 500.0}
    d = rows.build("MYNTRA", myntra([
        {"STORE ORDER ID": "a-paid", "FWD PAYMENT DATE": at(20, 12)}, {"STORE ORDER ID": "b-new", **UNPAID, "ORDER DATE": at(20, 12), "DELIVERED DATE": at(23, 12)},
        {"STORE ORDER ID": "c-open", **short, "FWD PAYMENT DATE": at(20, 12)}, {"STORE ORDER ID": "d-late", **short}, {"STORE ORDER ID": "e-soon", **RETURNED},
        {"STORE ORDER ID": "f-won", **RETURNED, "SPF / NOD AMT": 500.0, "NET SETTLEMENT": 440.0}]), TODAY, register=booked(), first_grn=FIRST_GRN, costs=COSTS,
        masters=masters(("e-soon", "", "", "", date(2026, 12, 30), date(2027, 2, 10)), ("f-won", "", "8", "PAYMENT_COMPLETED")))
    o = rows.orders("MYNTRA", d)
    assert o.columns == ["ORDER DATE", "ACCOUNT", "ORDER ID", "SKU", "QTY", *status, *money, "CLAIM FOR", "CLAIM AMOUNT", "CLAIM LAST DATE",
                         "TICKET ID", "TICKET STATUS", "CLAIM STATUS", "CLAIM RECEIVED"]
    by = {r["ORDER ID"]: r for r in o.iter_rows(named=True)}
    paid = by["a-paid"]
    assert paid["NET RECEIVED"] - paid["PRODUCT COST"] == paid["PROFIT / LOSS"] == 500.0
    assert {k: r["CLAIM STATUS"] for k, r in by.items()} == {"a-paid": None, "b-new": None, "c-open": "TO CLAIM NOW", "d-late": "NOT RAISED, TOO LATE",
                                                             "e-soon": "NOT RAISED, WINDOW NOT OPEN YET", "f-won": "PAID"}
    assert (o["CLAIM STATUS"] == rows.CLAIM_NOW).sum() == d.select(rows.to_claim().sum()).item()
    a = rows.orders("AJIO", rows.build("AJIO", ajio([{"CUST ORDER NO": "C", "INVOICE PAID": 300.0, "NET SETTLEMENT": 300.0},
                                                             {"CUST ORDER NO": "D", "PAYMENT DATE": at(20, 12)}]), TODAY, costs=COSTS))
    assert a.columns == ["ORDER DATE", "ORDER ID", "SKU", "QTY", *status, *money, "CLAIM FOR", "CLAIM AMOUNT", "TICKET ID", "TICKET STATUS", "CLAIM STATUS"]
    assert a["CLAIM STATUS"].to_list() == [rows.CLAIM_NOW, None]


def test_the_masters_and_the_ticket_sheet(monkeypatch, tmp_path):
    head = ["order_line_id", "return_created_date", "deliver_to_seller_date", "TICKET ID", "STATUS"]
    made = "2026-09-10"
    rowsets = [["1", made, "2026-09-20", "1234", "accept"], ["2", made, None, "Unable To Raise Ticket", None], ["3", made, None, "#N/A", None]]
    monkeypatch.setattr(sources, "myntra_master_rows", lambda path: iter([(r[0], dict(zip(head, r))) for r in rowsets]))
    seen = {r["KEY"]: r for r in sources.myntra_masters([tmp_path / "m.xlsx"]).iter_rows(named=True)}
    assert (seen["1"]["TICKET"], seen["1"]["TICKET STATUS"], seen["1"]["OPENS"], seen["1"]["LAST"]) == ("1234", "ACCEPT", date(2026, 9, 20), date(2026, 9, 27))
    assert seen["1"]["CAME"] == date(2026, 9, 20) and seen["2"]["CAME"] is None
    assert (seen["2"]["TICKET"], seen["2"]["TICKET STATUS"], seen["2"]["OPENS"], seen["2"]["LAST"]) == ("", rows.NO_TICKET, date(2026, 11, 9), date(2027, 1, 8))
    assert (seen["3"]["TICKET"], seen["3"]["TICKET STATUS"]) == ("", "")
    path = write_sheets(tmp_path / "t.xlsx", [("ALL", ["PORTAL", "ORDER ID", "TICKET ID", "STATUS", "RAISED ON", "TYPE"], [
        ["MYNTRA", "A", "1", "Closed", "2026-10-01", "OTHER"], ["MYNTRA", "A", "2", "open", "2026-09-01", "SPF"], ["AJIO", "A", "3", "open", "2026-10-01", "SPF"]])])
    assert sources.ticket_master(path, "MYNTRA").rows() == [("A", "2", "OPEN", date(2026, 9, 1))]


def test_an_ajio_return_in_transit_is_not_back_though_it_has_a_challan_date(monkeypatch, tmp_path):
    row = {"Return Delivered Date": None, "Delivery Challan Date": "2026-12-10", "OMSGURU STATUS": "Return Init"}
    monkeypatch.setattr(sources, "ajio_master_rows", lambda path: iter([("back|S", {**row, "SHEET": "RETURN DELIVERED"}), ("moving|S", {**row, "SHEET": "RETURN IN TRANSIT"})]))
    m = sources.ajio_masters([tmp_path / "a.xlsx"], TODAY)
    assert dict(m.select("KEY", "CAME").iter_rows()) == {"back|S": date(2026, 12, 10), "moving|S": None}
    lines = [{"CUST ORDER NO": k, "SELLER SKU": "S", "FINAL STATUS": "Customer Return", "RETURN CREATED DATE": at(1, 12), "RETURN STATUS": "Return Processed"}
             for k in ("back", "moving")]
    d = build(ajio(lines), "AJIO", masters=m)           # AJIO's "processed" does not say the piece is with us
    assert {k: r["OUR STATUS"] for k, r in d.items()} == {"back": "RETURN NOT RECEIVED", "moving": "RETURN ON THE WAY"}


def test_an_ajio_return_is_claimed_in_the_bots_days_and_one_never_handed_over_is_no_claim_after_them(monkeypatch, tmp_path):
    """AJIO paid the sale, took nothing back, and has neither a status nor a challan for the return: claimed from day 60 to 90, then left."""
    never = {"SHEET": "RETURN IN TRANSIT", "Return Created Date": "2026-09-10", "G4 PAYMENT": 300.0}
    booked_in = {**never, "Return Status": "RETURN_CREATED", "Delivery Challan No": "C1", "IC REVERSE": 300.0}
    rowsets = {"never": {**never, "TICKET ID": "Unable To Raise Ticket"}, "asked": {**never, "TICKET ID": "789"}, "late": booked_in,
               "now": {**never, "Return Created Date": "2026-10-15"}, "soon": {**never, "Return Created Date": "2026-11-05"},
               "back": {**booked_in, "SHEET": "RETURN DELIVERED", "Return Delivered Date": "2026-12-01"}}
    monkeypatch.setattr(sources, "ajio_master_rows", lambda path: iter([(f"{k}|S", r) for k, r in rowsets.items()]))
    m = sources.ajio_masters([tmp_path / "a.xlsx"], TODAY)
    assert {k.split("|")[0] for k, word in m.select("KEY", "BACK").iter_rows() if word == "Not Picked Up"} == {"never"}
    monkeypatch.setattr(sources, "agent_folder", lambda *a, **k: None)
    monkeypatch.setattr(sources, "spf_master", lambda name: type("F", (), {"download": staticmethod(lambda path: path)}))
    assert sources.ours("AJIO", TODAY, tmp_path, []).masters.equals(m)           # as the run reads them
    lines = [{"CUST ORDER NO": k, "SELLER SKU": "S", "FINAL STATUS": "Customer Return", "RETURN CREATED DATE": datetime.fromisoformat(r["Return Created Date"]),
              "INVOICE PAID": 300.0, "NET SETTLEMENT": 300.0} for k, r in rowsets.items()]
    d = build(ajio(lines), "AJIO", masters=m)
    assert (d["never"]["OUR STATUS"], d["never"]["PAYMENT STATUS"], d["never"]["CLAIM FOR"]) == ("RETURN NOT PICKED UP", rows.PAID, "")
    assert {k: (r["CLAIM STATUS"], r["CLAIM WINDOW"]) for k, r in d.items() if k != "never"} == {
        "asked": (rows.IN_REVIEW, rows.OVER), "late": (rows.TOO_LATE, rows.OVER), "now": (rows.NOT_RAISED, rows.OPEN),
        "soon": (rows.NOT_RAISED, rows.SOON), "back": (rows.NOT_RAISED, rows.OPEN)}


def test_the_years_to_make():
    thursday, monday = date(2026, 12, 24), date(2026, 12, 28)
    assert pipeline.years_of("", thursday) == [2026] and pipeline.years_of("", monday) == [2025, 2026]
    assert pipeline.years_of("all", thursday) == [2025, 2026] and pipeline.years_of("2025-26", thursday) == [2025]
    assert rows.year_of(date(2027, 3, 31)) == 2026 and rows.year_of(date(2027, 4, 1)) == 2027
    for wrong in ("2026", "2026-28", "2024-25", "2027-28"):
        with pytest.raises(ValueError):
            pipeline.years_of(wrong, thursday)


class Folder:
    def __init__(self):
        self.files = {}

    def put(self, path, mime):
        self.files[path.name] = {"id": f"id{len(self.files)}"}
        return self.files[path.name]["id"]

    def children(self):
        return self.files


def test_a_portal_that_fails_is_named_and_the_others_are_made(monkeypatch, tmp_path):
    folder, pushed = Folder(), {}
    monkeypatch.setenv("EDOTS_OUTPUT", str(tmp_path))
    monkeypatch.setattr(pipeline.report, "master_sheet", lambda: None)
    monkeypatch.setattr(pipeline.pnl, "costs", lambda work: (COSTS, "Costs: test"))
    monkeypatch.setattr(pipeline, "agent_folder", lambda *names, create=False: folder)
    monkeypatch.setattr(pipeline.dashboard, "publish", lambda key, data: pushed.update({key: data}))
    monkeypatch.setattr(pipeline.sources, "ours", lambda portal, today, dest, notes: sources.Ours())
    today = date.today()
    month = datetime(today.year, today.month, 1)

    def lines(first, day, dest, notes, master):
        notes.append("Myntra DBCC: only the saved months")
        return sources.Lines(myntra([{"STORE ORDER ID": "a", "ORDER DATE": month, "ORDER MONTH": month}]))

    def broken(*_):
        raise RuntimeError("no fresh order report of the 9 AM batch")
    monkeypatch.setattr(pipeline.sources, "LINES", {"MYNTRA": lines, "FLIPKART": broken, "AJIO": broken})
    sent = []
    monkeypatch.setattr(pipeline.telegram, "send", sent.append)
    args = SimpleNamespace(year=rows.year_name(rows.year_of(today)), portal="myntra, flipkart", quiet=True, no_telegram=False, no_upload=False)
    with pytest.raises(RuntimeError, match="FLIPKART"):
        pipeline.run(args)
    name = pipeline.file_name("MYNTRA", rows.year_of(today))
    assert list(folder.files) == [name] and list(pushed) == ["orders_master_myntra"]
    data = pushed["orders_master_myntra"]
    assert data["files"] == [{"year": args.year, "file": "https://drive.google.com/file/d/id0/view"}] and data["notes"] == ["Myntra DBCC: only the saved months"]
    assert next(r for r in data["rows"] if r["name"] == "TOTAL ORDERS")["total"] == 1
    assert "Flipkart not read, its last file stays: no fresh order report" in sent[0] and "Myntra DBCC: only the saved months" in sent[0]


def test_a_file_that_has_more_stays_when_an_account_cannot_be_read(tmp_path):
    from edots.workings.orders_master import workbook
    gone, name = "Myntra MAIN: only the saved months, orders to Nov 2026 (no fresh order report)", "MYNTRA ORDERS MASTER 2026-27.xlsx"
    couriers = "MYNTRA: the couriers could not be asked about 4 orders long on their way (no answer)"

    def drive(made, *left_out):
        one = pl.DataFrame({"SECTION": ["ORDERS"], "PARTICULAR": ["TOTAL ORDERS"], "TOTAL": [1]})
        path = workbook.write(tmp_path / "drive" / name, one, pl.DataFrame({"ORDER ID": ["a"]}), [("MADE ON", made), *(("LEFT OUT", x) for x in left_out)])
        return SimpleNamespace(children=lambda: {name: {}}, download=lambda n, dest: path)

    def kept(folder, *notes):
        return pipeline.kept(folder, name, list(notes), TODAY, tmp_path)
    assert kept(drive("23 Dec 2026"), gone, couriers) == [gone]
    assert kept(drive("23 Dec 2026"), couriers) == [] == kept(drive("23 Dec 2026"))                # nothing of the orders is missing
    assert kept(drive("23 Dec 2026", gone.replace("fresh order", "fresh return")), gone) == []     # that file misses it too
    assert kept(drive("21 Dec 2026"), gone) == []                                                  # too old: the other accounts go on
    assert kept(SimpleNamespace(children=dict), gone) == []                                        # no file yet


def test_live_days_that_cannot_be_read_leave_the_saved_months_and_are_named(monkeypatch, tmp_path):
    monkeypatch.setattr(sources.report, "portal_files", lambda *a, **k: [{"month": date(2026, 11, 1), "kind": "ORDER", "account": "", "partial": False}])
    monkeypatch.setattr(sources, "orders_before", lambda *_: [])
    used = {}
    monkeypatch.setattr(sources.report, "build_flipkart", lambda files, *a, **k: used.update(files=files, **k) or SimpleNamespace(raw=pl.DataFrame({"x": [1]})))

    def broken(*_):
        raise RuntimeError("no fresh return report of the 9 AM batch")
    monkeypatch.setattr(sources.live, "batch", broken)
    notes: list[str] = []
    out = sources.flipkart(date(2026, 4, 1), TODAY, tmp_path, notes, None)
    assert out.stale and used["all_returns"] is True and len(used["files"]) == 1
    assert notes == ["Flipkart: only the saved months, orders to Nov 2026 (no fresh return report of the 9 AM batch)"]


def test_an_order_of_march_invoiced_again_in_april_is_no_order_of_april(monkeypatch, tmp_path):
    """29 Dec 2026: Flipkart's Sales Report of April has 38 orders of March by their new invoice day; the daily run did not read March's Orders report."""
    asked, used = [], {}

    def files(_portal, first, last, kinds=None):
        asked.append((first, last, kinds))
        return [{"month": first, "kind": "ORDER", "account": "", "partial": False}]
    monkeypatch.setattr(sources.report, "portal_files", files)
    monkeypatch.setattr(sources.report, "build_flipkart", lambda files, _m, _c, first, **k: used.update(files=files, first=first) or SimpleNamespace(raw=pl.DataFrame({"x": [1]})))
    monkeypatch.setattr(sources.live, "batch", lambda *a: [])
    monkeypatch.setattr(sources.live, "flipkart_settled", lambda *a: [])
    sources.flipkart(date(2026, 4, 1), TODAY, tmp_path, [], None)
    assert (date(2026, 3, 1), date(2026, 3, 1), {"ORDER"}) in asked and used["first"] == date(2026, 4, 1)
    assert [f["month"] for f in used["files"]] == [date(2026, 3, 1), date(2026, 4, 1)]
    assert sources.orders_before("FLIPKART", sources.report.START["FLIPKART"]) == []        # no Orders report is that old


def test_flipkarts_new_orders_are_there_though_its_settlements_cannot_be_read(monkeypatch, tmp_path):
    """26 Dec 2026: the report centre failed for December's settlements, and December's orders were left out with them."""
    saved = [{"month": date(2026, 11, 1), "kind": k, "account": "", "partial": False} for k in ("ORDER", "RETURN", "PAYMENT")]
    monkeypatch.setattr(sources.report, "portal_files", lambda *a, **k: list(saved))
    monkeypatch.setattr(sources, "orders_before", lambda *_: [])
    used = {}
    monkeypatch.setattr(sources.report, "build_flipkart", lambda files, *a, **k: used.update(files=files) or SimpleNamespace(raw=pl.DataFrame({"x": [1]})))
    new = {"month": date(2026, 12, 1), "kind": "ORDER", "account": "", "partial": False}
    monkeypatch.setattr(sources.live, "batch", lambda *a: [new])

    class Portal:
        def report(self, *a, **k):
            raise RuntimeError("HTTP 500")
    monkeypatch.setattr("edots.workings.return_analysis.sources.flipkart_client", Portal)
    notes: list[str] = []
    out = sources.flipkart(date(2026, 4, 1), TODAY, tmp_path, notes, None)
    assert not out.stale and new in used["files"] and len(used["files"]) == 4
    assert notes == ["Flipkart: no settlements of Dec 2026 (HTTP 500): not known for the orders waiting for them"]
    with pytest.raises(RuntimeError, match="HTTP 500"):                     # the claims list judges no line without them
        sources.live.flipkart_live(saved, TODAY, tmp_path, [])
