"""Fee check (workings/fee_check): what a portal charged against the calculators' saved rates, and the MIS net made from it."""
from datetime import date, datetime
from types import SimpleNamespace

import polars as pl
import pytest
from python_calamine import CalamineWorkbook

from edots.workings.business_report.myntra import ACCOUNT_OF, payments_pl
from edots.workings.core import rate_history
from edots.workings.fee_check import cards, dash, report, rules
from edots.workings.flipkart_price import rates
from edots.workings.mis import fees
from edots.workings.mis.pipeline import message, mis

SELLER = next(k for k, v in ACCOUNT_OF.items() if v == "MAIN")
DAY = "2026-11-05"


def by_order(c: rules.Check) -> dict:
    return {r["ORDER ID"]: r for r in c.lines.to_dicts()}


def myntra_cards(first="2026-11-01", last="2026-11-30"):
    seen = {"From Date": first, "Till Date": last}
    row = {"Seller ID": SELLER, "Brand": "Brand A", "Article Type": "Dresses"}
    com = [{**row, "Lower Limit": lo, "Upper Limit": hi, "Commission Percentage": r, **seen}
           for lo, hi, r in (("0", "500", "10"), ("501", "1000", "20"))]
    fix = [{**row, "Lower Limit": "0", "Upper Limit": "1000", "Fixed Fee": "15", **seen}]
    return cards.myntra_cards({"COMMISSION": pl.DataFrame(com), "FIXED FEE": pl.DataFrame(fix)})


def myntra(lines: list[dict], card=None) -> rules.Check:
    """lines: order, price, base, commission (the file's column), and any payment column."""
    orders, pay = [], []
    for i, x in enumerate(lines, 1):
        orders.append({"ACCOUNT": "MAIN", "created on": f"{x.get('day', DAY)} 10:00:00", "store order id": x["order"], "order line id": str(i),
                       "seller sku code": "SKU1", "brand": "BRAND A", "article type": "Dresses", "seller price": str(x["price"]),
                       "final amount": str(x["price"]), "seller order id": f"S{i}", "order release id": f"R{i}", "order tracking number": f"T{i}"})
        line = {"order_line_id": str(i), "Payment_Date": "2026-12-01", "utrNumber": "U", "return_id": None, "Seller_Id": SELLER, "Settled_Amount": "1",
                "Order_Type": "Forward", "customer_paid_amt": str(x["base"]), "Commission": str(x["commission"]), "commission_discount": str(x.get("flat", 0)),
                "fixed_fee": str(x.get("fixed", 15)), "Logistics_Commission": str(x.get("fixed", 15) * 1.18), "IGST_TCS": str(x.get("tcs", 1)),
                "CGST_TCS": "0", "SGST_TCS": "0", "TDS": "0", "fwdAdditionalCharges": str(x.get("royalty", 0))}
        pay.append(line)
        if x.get("returned"):
            pay.append({**line, "Order_Type": "Reverse", "return_id": "9"})
    return rules.myntra(pl.DataFrame(orders), payments_pl(pl.DataFrame(pay)), *(card or myntra_cards()))


def test_myntra_slab_is_the_seller_price_and_the_rate_is_on_what_the_customer_paid():
    c = by_order(myntra([
        {"order": "ok", "price": 502, "base": 499, "commission": 99.80},           # 20 % slab by 502, not 10 % by 499
        {"order": "less", "price": 502, "base": 499, "commission": 60},            # an incentive lowers it: fine
        {"order": "over", "price": 502, "base": 499, "commission": 124.75, "fixed": 25},
        {"order": "fee", "price": 400, "base": 400, "commission": 40, "fixed": 25},
        {"order": "sale", "price": 502, "base": 499, "commission": 110, "fixed": 2},          # more commission, less fixed fee: less in all
    ]))
    assert {k: v["RESULT"] for k, v in c.items()} == {"ok": rules.OK, "less": rules.OK, "over": rules.MORE, "fee": rules.MORE, "sale": rules.OK}
    assert c["sale"]["WHY"] is None
    assert c["over"]["WHY"] == "Commission + Fixed fee" and c["fee"]["WHY"] == "Fixed fee"
    assert c["over"]["CHARGED MORE"] == pytest.approx(24.95 + 11.8, abs=0.02)
    assert c["ok"]["CHARGED MORE"] is None


def test_myntra_tax_and_extra_amount_inside_the_commission_column_are_not_commission():
    c = myntra([{"order": "tax", "price": 1000, "base": 1000, "commission": 200 + 1000 * rules.TCS, "tcs": 0},
                {"order": "flat", "price": 1000, "base": 1000, "commission": 206, "flat": 6},
                {"order": "flat back", "price": 1000, "base": 1000, "commission": 206, "flat": 6, "returned": True}])
    assert set(c.lines["RESULT"]) == {rules.OK} and c.lines["COMMISSION"].to_list() == [200.0, 200.0, 200.0]
    x = c.extras.to_dicts()
    assert [(r["FEE"], r["ORDERS"], r["AMOUNT"]) for r in x] == [(rules.MYNTRA_EXTRAS["_FLAT"], 1, 6.0)]     # a return gives it back


def test_a_day_without_a_saved_rate_is_named_never_judged():
    c = myntra([{"order": "old", "price": 1000, "base": 1000, "commission": 900, "day": "2026-10-05"}])
    assert c.lines["RESULT"].item() == rules.UNKNOWN and c.lines["CHARGED MORE"].item() is None
    data = dash.summary(c, date(2026, 12, 25))
    assert (data["checked"], data["no_rate"], data["over"]["count"]) == (0, 1, 0)
    assert "1 orders not checked" in report.message(data)
    assert myntra([{"order": "none", "price": 1000, "base": 1000, "commission": 900}],
                  cards.myntra_cards({})).lines["RESULT"].item() == rules.UNKNOWN


def flipkart_card(rows):
    """rows: (rate %, from day, till day)."""
    return cards.flipkart_card({rates.SHEET: pl.DataFrame([
        {"Tier": "gold", "Brand": "Brand A", "Category": "dress", "Fulfilment": "NON_FBF", "Seller price from": "300", "Seller price to": "900",
         "Commission %": str(r), "Fixed fee": "0", "Collection fee": "0", "Shipping fee": "0", "From Date": a, "Till Date": b} for r, a, b in rows])})


def flipkart(lines: list[dict], card) -> rules.Check:
    out = []
    for i, x in enumerate(lines, 1):
        com = x["base"] * x.get("charged", x["rate"]) / 100
        out.append({"Order Date": x["day"], "Order ID": x["order"], "Order item ID": f"'{i}", "Seller SKU": "sku1", "Product Sub Category": "dress",
                    "Sale Amount (Rs.)": x["base"] + 50, "Total Offer Amount (Rs.)": -50, "My share (Rs.)": 0, "Commission Rate (%)": x["rate"],
                    "Commission (Rs.)": -com, "Fixed Fee (Rs.)": 0, "Marketplace Fee (Rs.)": -com - x.get("franchise", 0), "Franchise Fee (Rs.)": -x.get("franchise", 0),
                    "Quantity": 1, "Fulfilment Type": "NON_FBF", "Refund (Rs.)": 0})
    return rules.flipkart(pl.DataFrame(out).cast(pl.Utf8), pl.DataFrame({"SKU": ["SKU1"], "BRAND": ["Brand A"]}), card)


def test_flipkart_takes_the_rate_of_the_day_or_the_day_beside_it():
    card = flipkart_card([(12, "2026-12-25", "2026-12-27"), (17, "2026-12-28", "2026-12-31")])
    c = by_order(flipkart([
        {"order": "ok", "base": 500, "rate": 12, "day": "2026-12-26"},
        {"order": "changed that day", "base": 500, "rate": 17, "day": "2026-12-27"},
        {"order": "over", "base": 500, "rate": 17, "day": "2026-12-25"},
        {"order": "before", "base": 500, "rate": 40, "day": "2026-12-24", "franchise": 20},
        {"order": "bill", "base": 500, "rate": 12, "charged": 14, "day": "2026-12-20"},
    ], card))
    assert {k: v["RESULT"] for k, v in c.items()} == {"ok": rules.OK, "changed that day": rules.OK, "over": rules.MORE,
                                                      "before": rules.UNKNOWN, "bill": rules.MORE}
    assert c["over"]["CHARGED MORE"] == pytest.approx(500 * 0.05 * 1.18)
    assert c["bill"]["CHARGED MORE"] == pytest.approx(500 * 0.02 * 1.18)            # above the rate the bill itself states
    assert c["before"]["PAYOUT"] == pytest.approx(500 - (200 + 20) * 1.18)


def test_flipkart_rates_of_a_day_become_slabs_and_one_row_per_rate():
    q = lambda rate, clf: {"rate": rate, "fixed": 0, "collection": 0, "shipping": 0, "clf": clf}  # noqa: E731
    out = rates.slabs({500: q(.14, 68), 525: q(.14, 68), 550: q(.17, 68), 575: q(.17, 90)})
    assert [(r["Seller price from"], r["Seller price to"], r["Commission %"]) for r in out] == [(432, 457, 14.0), (482, 482, 17.0), (485, 485, 17.0)]
    rows = [{"Tier": "gold", "Brand": "Brand A", "Category": "dress", "Fulfilment": "FBF", **r} for r in out]
    a, b = (rate_history.frame(rows, rates.COLS, date(2026, 12, d)) for d in (25, 26))
    merged = rate_history.merge(a, b, ("Brand", "Category", "Fulfilment"))
    assert merged.height == 3 and set(merged["From Date"]) == {"2026-12-25"} and set(merged["Till Date"]) == {"2026-12-26"}


def test_saved_flipkart_rates_read_back(tmp_path):
    rows = [{"Tier": "gold", "Brand": "Brand A", "Category": "dress", "Fulfilment": "NON_FBF", "Seller price from": 300, "Seller price to": 900,
             "Commission %": 12.5, "Fixed fee": 0, "Collection fee": 0, "Shipping fee": 0}]
    path = rate_history.write(tmp_path / rates.file_name(date(2026, 12, 25)), {rates.SHEET: rate_history.frame(rows, rates.COLS, date(2026, 12, 25))},
                              [rates.SHEET], {"Seller price from", "Seller price to", *rates.FEES})
    card = cards.flipkart_card(rate_history.read(path)).to_dicts()
    assert [(r["RATE"], r["FEE"], r["LO"], r["HI"], r["FROM"]) for r in card] == [(12.5, 0.0, 275.0, 925.0, date(2026, 12, 25))]


def ajio_raw():
    return pl.DataFrame({"ORDER DATE": [datetime(2026, 11, 3)] * 2, "ORDER MONTH": [datetime(2026, 11, 1)] * 2, "CUST ORDER NO": ["C1", "C2"],
                         "SELLER ORDER NO": ["S1", "S2"], "SELLER SKU": ["K1", "K2"], "BRAND": ["B", "B"], "CATEGORY": ["Dress", "Dress"],
                         "SELLING PRICE": [1000.0, 1000.0], "SALE VALUE": [1000.0, 1000.0], "INVOICE VALUE": [700.0, None], "QTY": [1.0, 1.0],
                         "FINAL STATUS": ["Delivered", "Delivered"]})


def test_ajio_is_shown_and_never_judged(tmp_path, monkeypatch):
    monkeypatch.setenv("EDOTS_OUTPUT", str(tmp_path))
    rep, args = SimpleNamespace(portal="AJIO", raw=ajio_raw()), SimpleNamespace(no_upload=True)
    text = report.make(rep, [], tmp_path, args, today=date(2026, 12, 25))
    assert "no calculator has this portal's rate" in text and "30.0%" in text                  # the line without an invoice is left out
    wb = CalamineWorkbook.from_path(tmp_path / "AJIO FEE CHECK NOV-26 TO NOV-26.xlsx")
    assert wb.sheet_names == ["SUMMARY"]
    kept = pl.read_parquet(tmp_path / report.fees_name("AJIO")).to_dicts()
    assert kept[0]["PAYOUT"] == 700.0 and kept[0]["COMMISSION"] == 0.0 and set(kept[0]["KEYS"]) == {"S1", "C1"}


def test_workbook_is_heading_and_data_only(tmp_path):
    c = myntra([{"order": "over", "price": 502, "base": 502, "commission": 150, "flat": 6}])
    wb = CalamineWorkbook.from_path(report.write(c, tmp_path / report.file_name(c)))
    assert wb.sheet_names == ["SUMMARY", "CHARGED MORE", "NOT ON RATE CARD"]
    for name in wb.sheet_names:
        rows = wb.get_sheet_by_name(name).to_python()
        assert len(rows) == 2 and all(isinstance(h, str) and h for h in rows[0])
    assert "1 charged more" in report.message(dash.summary(c, date(2026, 12, 25)))


def oms(n: int, channel="Flipkart", **over):
    return [{"channel": channel, "order": f"O{i}", "awb": "", "value": 550.0, "qty": 1, "status": "Shipped", "day": date(2026, 11, 5), **over} for i in range(n)]


def paid(n: int):
    return pl.DataFrame({"PORTAL": ["FLIPKART"] * n, "KEYS": [[f"O{i}"] for i in range(n)], "ORDER DATE": [date(2026, 11, 5)] * n,
                         "QTY": [1.0] * n, "PAYOUT": [420.0] * n, "COMMISSION": [55.0] * n})


def test_mis_net_from_what_the_portal_really_charged():
    lines, name = oms(fees.MIN_ORDERS + 10) + oms(1, order="twice") + oms(1, order="twice"), lambda x: x["channel"]
    r = fees.rates(lines, name, pl.concat([paid(fees.MIN_ORDERS), paid(1).with_columns(KEYS=pl.lit(["twice"], pl.List(pl.Utf8)))]))
    assert r["Flipkart"]["orders"] == fees.MIN_ORDERS                                         # an order of two lines is not matched
    assert r["Flipkart"]["commission"] == pytest.approx(10) and r["Flipkart"]["shipping"] == pytest.approx(75)
    assert fees.rates(lines, name, paid(fees.MIN_ORDERS - 1)) == {} and fees.rates(lines, name, None) == {}
    now, prev = [date(2026, 11, 5)], [date(2026, 10, 5)]
    rows = mis(lines[:10] + oms(2, "Meesho") + oms(1, "Nykaa"), {}, now, prev, {"Meesho": {"commission": 0, "shipping": 50}}, r)
    net = {x["channel"]: x.get("net") for x in rows}
    assert net["Flipkart"] == pytest.approx(10 * (550 - 55 - 75)) and net["Meesho"] == pytest.approx(1000) and net["Nykaa"] is None
    text = message(rows, now, prev, {})
    assert f"{fees.MIN_ORDERS:,} paid orders" in text and "Rates from MIS_RATES: Meesho" in text and "rate for: Nykaa" in text
